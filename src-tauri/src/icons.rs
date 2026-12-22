//! Extraction et mise en cache locale des icônes des programmes et jeux (MOK-8).
//!
//! Respecte strictement les garanties de sécurité Mokuro :
//! - fichiers mis en cache uniquement dans `$APPLOCALDATA/icon-cache/` (aligné sur `assetProtocol.scope`) ;
//! - noms de fichiers par empreinte FNV-1a 64-bit (`<élément>-<source>.<ext>`) sans nom de programme ;
//! - grandes images (jaquettes Steam) réduites à la taille d'affichage avant écriture ;
//! - validation des magic bytes (PNG, JPEG, ICO, WEBP) et limite de taille (4 Mo) ;
//! - rejet des chemins UNC, traversées `..`, liens symboliques et placeholders Cloud (`fs_guard`) ;
//! - extraction native Win32 (`ExtractIconExW` + `GetDIBits`) encodée en PNG sans crate externe.

use std::env;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use image::{DynamicImage, ImageFormat, ImageReader, imageops::FilterType};

use crate::fs_guard::{is_safe_scannable_dir, should_skip_entry_metadata};
use crate::icon_cache::file_mtime_ms;
use crate::models::normalize_path;

const MAX_ICON_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_PARALLEL_ICON_WORKERS: usize = 4;
/// Côté des icônes écrites : la plus grande s'affiche en 48 px, soit 96 px sur un écran 2x.
const ICON_DISPLAY_PX: u32 = 96;
/// Garde-fous du décodage : une image compressée minuscule peut annoncer des dimensions énormes.
const MAX_DECODE_SIDE_PX: u32 = 8_192;
const MAX_DECODE_ALLOC_BYTES: u64 = 128 * 1024 * 1024;
const JPEG_QUALITY: u8 = 85;

/// Cible d'extraction d'icône pour un élément donné.
#[derive(Debug, Clone)]
pub struct IconTarget {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub steam_app_id: Option<u32>,
    pub display_icon: Option<String>,
    pub install_location: Option<String>,
    /// Chemin déjà transmis à l'interface pour cet élément.
    pub known_path: Option<String>,
}

/// Icône extraite et écrite dans le cache.
#[derive(Debug, Clone)]
pub struct ExtractedIcon {
    pub icon_cache_path: String,
    pub file_name: String,
    pub bytes: u64,
    pub source: PathBuf,
    pub source_mtime_ms: Option<u64>,
}

/// Empreinte FNV-1a 64-bit hexadécimale déterministe pour nommer les fichiers du cache d'icônes.
pub fn icon_cache_stem(item_id: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in item_id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Détecte l'extension d'une image d'après ses magic bytes (PNG, JPEG, ICO, WEBP).
pub fn detect_image_extension_from_bytes(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some("png");
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some("jpg");
    }
    if bytes.len() >= 4 && bytes[..4] == [0x00, 0x00, 0x01, 0x00] {
        return Some("ico");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    None
}

/// Développe les variables d'environnement Windows courantes en préfixe d'un chemin `DisplayIcon`.
fn expand_common_env_vars(raw: &str) -> String {
    let vars = [
        ("%SystemRoot%", "SystemRoot"),
        ("%WINDIR%", "WINDIR"),
        ("%ProgramFiles%", "ProgramFiles"),
        ("%ProgramFiles(x86)%", "ProgramFiles(x86)"),
        ("%LOCALAPPDATA%", "LOCALAPPDATA"),
        ("%APPDATA%", "APPDATA"),
        ("%USERPROFILE%", "USERPROFILE"),
    ];

    let mut out = raw.to_string();
    let lower = out.to_ascii_lowercase();
    for (token, env_key) in vars {
        let token_lower = token.to_ascii_lowercase();
        if let Some(pos) = lower.find(&token_lower)
            && let Ok(val) = env::var(env_key)
        {
            let mut replaced = String::with_capacity(out.len() + val.len());
            replaced.push_str(&out[..pos]);
            replaced.push_str(val.trim_end_matches('\\'));
            replaced.push_str(&out[pos + token.len()..]);
            out = replaced;
            break;
        }
    }
    out
}

/// Parse une valeur `DisplayIcon` Windows (ex. `"C:\App\app.exe",0` ou `C:\App\app.exe,-101`)
/// en `(chemin_normalisé, icon_index)`.
pub fn parse_display_icon_spec(raw: &str) -> Option<(String, i32)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains("://") {
        return None;
    }

    let (raw_path, icon_index) = if let Some(rest) = trimmed.strip_prefix('"') {
        let end_quote = rest.find('"')?;
        let path_part = &rest[..end_quote];
        let tail = rest[end_quote + 1..].trim();
        let idx = tail
            .strip_prefix(',')
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(0);
        (path_part, idx)
    } else if let Some((left, right)) = trimmed.rsplit_once(',') {
        if let Ok(idx) = right.trim().parse::<i32>() {
            (left.trim(), idx)
        } else {
            (trimmed, 0)
        }
    } else {
        (trimmed, 0)
    };

    let expanded = expand_common_env_vars(raw_path);
    let normalized = normalize_path(&expanded)?;

    if normalized.starts_with("\\\\") || normalized.split('\\').any(|seg| seg == "..") {
        return None;
    }

    let bytes = normalized.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return None;
    }

    Some((normalized, icon_index))
}

fn is_safe_local_file(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    meta.is_file() && meta.len() > 0 && !should_skip_entry_metadata(&meta)
}

fn write_cache_file_atomic(target: &Path, bytes: &[u8]) -> Option<String> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).ok()?;
    }

    let tmp_name = format!(
        "{}.{}.tmp",
        target.file_name()?.to_string_lossy(),
        std::process::id()
    );
    let tmp_path = target.with_file_name(tmp_name);
    fs::write(&tmp_path, bytes).ok()?;

    if fs::rename(&tmp_path, target).is_err() {
        let copied = fs::copy(&tmp_path, target).is_ok();
        let _ = fs::remove_file(&tmp_path);
        if !copied {
            return None;
        }
    }

    target.to_str().map(ToString::to_string)
}

/// Réduit une image PNG ou JPEG plus grande que l'affichage. Une jaquette JPEG est recadrée au
/// centre, comme le fait l'interface. Rend `None` si l'image est déjà petite ou indécodable :
/// l'original est alors gardé tel quel.
fn shrink_image(bytes: &[u8], ext: &str) -> Option<Vec<u8>> {
    let format = match ext {
        "jpg" => ImageFormat::Jpeg,
        "png" => ImageFormat::Png,
        _ => return None,
    };
    let (width, height) = ImageReader::with_format(Cursor::new(bytes), format)
        .into_dimensions()
        .ok()?;
    if width.max(height) <= ICON_DISPLAY_PX {
        return None;
    }

    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE_PX);
    limits.max_image_height = Some(MAX_DECODE_SIDE_PX);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;

    let mut out = Vec::new();
    if format == ImageFormat::Jpeg {
        let side = width.min(height).min(ICON_DISPLAY_PX);
        let small = decoded.resize_to_fill(side, side, FilterType::Triangle);
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY);
        DynamicImage::ImageRgb8(small.to_rgb8())
            .write_with_encoder(encoder)
            .ok()?;
    } else {
        decoded
            .resize(ICON_DISPLAY_PX, ICON_DISPLAY_PX, FilterType::Triangle)
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .ok()?;
    }
    (out.len() < bytes.len()).then_some(out)
}

/// Lit une image existante (PNG/JPEG/ICO/WEBP) après vérification des magic bytes et de la taille.
fn load_image_for_cache(src: &Path) -> Option<(Vec<u8>, &'static str)> {
    let meta = fs::symlink_metadata(src).ok()?;
    if !meta.is_file()
        || meta.len() == 0
        || meta.len() > MAX_ICON_FILE_BYTES
        || should_skip_entry_metadata(&meta)
    {
        return None;
    }

    let bytes = fs::read(src).ok()?;
    let ext = detect_image_extension_from_bytes(&bytes)?;
    let bytes = shrink_image(&bytes, ext).unwrap_or(bytes);
    Some((bytes, ext))
}

/// Recherche une icône ou jaquette locale Steam dans `<steam_root>/appcache/librarycache`.
pub fn find_steam_librarycache_image(steam_roots: &[PathBuf], app_id: u32) -> Option<PathBuf> {
    let exact_names = [
        format!("{app_id}_icon.jpg"),
        format!("{app_id}_icon.png"),
        format!("{app_id}_icon.ico"),
        format!("{app_id}_header.jpg"),
        format!("{app_id}_library_600x900.jpg"),
    ];

    let subdir_names = [
        "icon.jpg",
        "icon.png",
        "icon.ico",
        "header.jpg",
        "library_capsule.jpg",
        "library_600x900.jpg",
    ];

    for root in steam_roots {
        let libcache = root.join("appcache").join("librarycache");
        if !libcache.is_dir() {
            continue;
        }

        // 1. Schéma classique : `<librarycache>/<appid>_icon.jpg`, `<appid>_header.jpg`
        for name in &exact_names {
            let candidate = libcache.join(name);
            if is_safe_local_file(&candidate) {
                return Some(candidate);
            }
        }

        // 2. Schéma moderne Steam : `<librarycache>/<appid>/...`
        let app_dir = libcache.join(app_id.to_string());
        if app_dir.is_dir() {
            for name in subdir_names {
                let candidate = app_dir.join(name);
                if is_safe_local_file(&candidate) {
                    return Some(candidate);
                }
            }

            // Fallback : fichiers nommés par hash SHA1 dans `<librarycache>/<appid>/`
            if let Ok(entries) = fs::read_dir(&app_dir) {
                let mut fallback_candidates: Vec<(u8, PathBuf)> = Vec::new();
                for entry in entries.flatten() {
                    let path = entry.path();
                    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                        continue;
                    };
                    if !matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "jpg" | "jpeg" | "png" | "ico" | "webp"
                    ) {
                        continue;
                    }
                    if !is_safe_local_file(&path) {
                        continue;
                    }
                    let fname = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    // Éviter les bannières hero/blur ultra-larges si une meilleure image existe
                    let priority = if fname.contains("icon") {
                        0
                    } else if fname.contains("header") || fname.contains("capsule") {
                        1
                    } else if fname.contains("hero") || fname.contains("blur") {
                        4
                    } else {
                        2
                    };
                    fallback_candidates.push((priority, path));
                }

                fallback_candidates.sort_by_key(|(prio, _)| *prio);
                if let Some((_, best)) = fallback_candidates.into_iter().next() {
                    return Some(best);
                }
            }
        }
    }

    None
}

fn is_ignored_helper_exe_name(stem_lower: &str) -> bool {
    stem_lower.starts_with("unins")
        || stem_lower.contains("uninstall")
        || stem_lower.starts_with("setup")
        || stem_lower.starts_with("crash")
        || stem_lower.starts_with("update")
        || stem_lower.starts_with("vc_redist")
        || stem_lower.starts_with("dxsetup")
}

/// Cherche un `.ico` ou `.exe` principal au premier niveau du dossier d'installation si `DisplayIcon` échoue.
fn find_fallback_icon_in_install_dir(install_location: &str, item_name: &str) -> Option<PathBuf> {
    if !is_safe_scannable_dir(install_location) {
        return None;
    }

    let dir = Path::new(install_location);
    let entries = fs::read_dir(dir).ok()?;
    let target_name_lower = item_name.to_ascii_lowercase();

    let mut ico_candidate: Option<PathBuf> = None;
    let mut best_exe: Option<(u8, u64, PathBuf)> = None;

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 || should_skip_entry_metadata(&meta) {
            continue;
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);

        match ext.as_deref() {
            Some("ico") if ico_candidate.is_none() => {
                ico_candidate = Some(path);
            }
            Some("exe") => {
                let stem_lower = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if is_ignored_helper_exe_name(&stem_lower) {
                    continue;
                }
                let name_matches = !stem_lower.is_empty()
                    && (target_name_lower.contains(&stem_lower)
                        || stem_lower.contains(&target_name_lower));
                let priority = if name_matches { 0 } else { 1 };
                let size = meta.len();

                let replace = match &best_exe {
                    None => true,
                    Some((cur_prio, cur_size, _)) => {
                        priority < *cur_prio || (priority == *cur_prio && size > *cur_size)
                    }
                };
                if replace {
                    best_exe = Some((priority, size, path));
                }
            }
            _ => {}
        }
    }

    ico_candidate.or_else(|| best_exe.map(|(_, _, p)| p))
}

/// Encode des pixels RGBA 8-bit (`width * height * 4` octets) en fichier PNG valide (zlib stored).
/// Zéro dépendance externe, idéal pour des icônes 32×32 (~4 Ko) ou 48×48 (~9 Ko).
pub fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || width > 512 || height > 512 {
        return None;
    }
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if rgba.len() != expected {
        return None;
    }

    let row_bytes = (width as usize) * 4;
    let mut raw_scanlines = Vec::with_capacity((row_bytes + 1) * (height as usize));
    for y in 0..(height as usize) {
        raw_scanlines.push(0u8); // Filter type 0 (None)
        let start = y * row_bytes;
        raw_scanlines.extend_from_slice(&rgba[start..start + row_bytes]);
    }

    // Construction du flux zlib (header 0x78 0x01 + blocs DEFLATE stored + Adler-32)
    let mut zlib = Vec::with_capacity(raw_scanlines.len() + 32);
    zlib.push(0x78);
    zlib.push(0x01);

    let mut offset = 0usize;
    while offset < raw_scanlines.len() {
        let remaining = raw_scanlines.len() - offset;
        let chunk_len = remaining.min(65_535);
        let is_final = offset + chunk_len >= raw_scanlines.len();
        zlib.push(if is_final { 0x01 } else { 0x00 });
        let len_u16 = chunk_len as u16;
        zlib.extend_from_slice(&len_u16.to_le_bytes());
        zlib.extend_from_slice(&(!len_u16).to_le_bytes());
        zlib.extend_from_slice(&raw_scanlines[offset..offset + chunk_len]);
        offset += chunk_len;
    }

    let adler = adler32(&raw_scanlines);
    zlib.extend_from_slice(&adler.to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // color type: RGBA
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    write_png_chunk(&mut png, b"IHDR", &ihdr);
    write_png_chunk(&mut png, b"IDAT", &zlib);
    write_png_chunk(&mut png, b"IEND", &[]);

    Some(png)
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    let len = data.len() as u32;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    let crc = crc32_png(chunk_type, data);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65_521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + u32::from(byte)) % MOD_ADLER;
        b = (b + a) % MOD_ADLER;
    }
    (b << 16) | a
}

fn crc32_png(chunk_type: &[u8; 4], data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in chunk_type.iter().chain(data.iter()) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

/// Extrait l'icône Win32 d'un fichier PE (`.exe`, `.dll`, `.cpl`, `.ocx`) et retourne un PNG encodé.
#[cfg(windows)]
fn extract_pe_icon_png(path: &Path, icon_index: i32) -> Option<Vec<u8>> {
    use std::ffi::OsStr;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;

    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC,
        GetDIBits, GetObjectW, ReleaseDC,
    };
    use windows_sys::Win32::UI::Shell::ExtractIconExW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

    if !is_safe_local_file(path) {
        return None;
    }

    let wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut hicon: HICON = null_mut();
    // SAFETY: `wide` est terminée par NUL et `&mut hicon` est un pointeur de sortie valide.
    let extracted = unsafe { ExtractIconExW(wide.as_ptr(), icon_index, &mut hicon, null_mut(), 1) };
    if (extracted == 0 || hicon.is_null()) && icon_index != 0 {
        hicon = null_mut();
        // SAFETY: nouvelle tentative sur l'icône par défaut (index 0).
        let _ = unsafe { ExtractIconExW(wide.as_ptr(), 0, &mut hicon, null_mut(), 1) };
    }
    if hicon.is_null() {
        return None;
    }

    let mut icon_info: ICONINFO = unsafe { zeroed() };
    // SAFETY: `hicon` est un handle HICON valide obtenu via `ExtractIconExW`.
    let got_info = unsafe { GetIconInfo(hicon, &mut icon_info) };
    if got_info == 0 {
        unsafe {
            DestroyIcon(hicon);
        }
        return None;
    }

    let result = (|| -> Option<Vec<u8>> {
        let color_bmp = icon_info.hbmColor;
        if color_bmp.is_null() {
            return None;
        }

        let mut bmp: BITMAP = unsafe { zeroed() };
        // SAFETY: `color_bmp` est un handle HBITMAP valide issu de `GetIconInfo`.
        let obj_bytes = unsafe {
            GetObjectW(
                color_bmp,
                i32::try_from(size_of::<BITMAP>()).ok()?,
                (&mut bmp as *mut BITMAP).cast(),
            )
        };
        if obj_bytes == 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
            return None;
        }

        let width = u32::try_from(bmp.bmWidth).ok()?;
        let height = u32::try_from(bmp.bmHeight).ok()?;
        if width > 512 || height > 512 {
            return None;
        }

        let pixel_count = (width as usize).checked_mul(height as usize)?;
        let byte_len = pixel_count.checked_mul(4)?;
        let mut bgra = vec![0u8; byte_len];

        let mut bmi: BITMAPINFO = unsafe { zeroed() };
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: u32::try_from(size_of::<BITMAPINFOHEADER>()).ok()?,
            biWidth: bmp.bmWidth,
            biHeight: -bmp.bmHeight, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };

        // SAFETY: `GetDC(null())` retourne un DC écran à libérer via `ReleaseDC`.
        let hdc = unsafe { GetDC(null_mut()) };
        if hdc.is_null() {
            return None;
        }

        // SAFETY: `bgra` est alloué pour `width * height * 4` octets correspondant à `bmi`.
        let lines = unsafe {
            GetDIBits(
                hdc,
                color_bmp,
                0,
                height,
                bgra.as_mut_ptr().cast(),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };

        // Certaines vieilles icônes Windows n'ont pas de canal alpha dans `hbmColor` (tous les A=0)
        // et utilisent `hbmMask` pour la transparence.
        let has_any_alpha = bgra.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
        if lines > 0 && !has_any_alpha && !icon_info.hbmMask.is_null() {
            let mut mask_bgra = vec![0u8; byte_len];
            let mut mask_bmi = bmi;
            // SAFETY: lecture du masque dans un tampon de même taille.
            let mask_lines = unsafe {
                GetDIBits(
                    hdc,
                    icon_info.hbmMask,
                    0,
                    height,
                    mask_bgra.as_mut_ptr().cast(),
                    &mut mask_bmi,
                    DIB_RGB_COLORS,
                )
            };
            if mask_lines > 0 {
                for (px, mpx) in bgra
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(mask_bgra.as_chunks::<4>().0.iter())
                {
                    // Dans le masque AND Win32, blanc (0xFF) = transparent, noir (0x00) = opaque
                    px[3] = if mpx[0] > 127 { 0 } else { 255 };
                }
            } else {
                for px in bgra.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
            }
        }

        // SAFETY: libération du DC écran.
        unsafe {
            ReleaseDC(null_mut(), hdc);
        }

        if lines == 0 {
            return None;
        }

        // Conversion BGRA -> RGBA
        for px in bgra.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }

        encode_rgba_png(width, height, &bgra)
    })();

    // SAFETY: libération systématique des objets GDI et du HICON.
    unsafe {
        if !icon_info.hbmColor.is_null() {
            DeleteObject(icon_info.hbmColor);
        }
        if !icon_info.hbmMask.is_null() {
            DeleteObject(icon_info.hbmMask);
        }
        DestroyIcon(hicon);
    }

    result
}

#[cfg(not(windows))]
fn extract_pe_icon_png(_path: &Path, _icon_index: i32) -> Option<Vec<u8>> {
    None
}

/// Extrait une icône d'un fichier source (`ico`/`png`/`jpg`/`exe`/`dll`) et l'écrit dans le cache.
fn extract_from_source_path(
    path: &Path,
    icon_index: i32,
    cache_dir: &Path,
    stem: &str,
) -> Option<ExtractedIcon> {
    if !is_safe_local_file(path) {
        return None;
    }
    // Date lue avant le contenu : si la source change entre-temps, le prochain scan le verra.
    let source_mtime_ms = file_mtime_ms(path);

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let (bytes, ext) = match ext.as_deref() {
        Some("ico" | "png" | "jpg" | "jpeg" | "webp") => load_image_for_cache(path)?,
        Some("exe" | "dll" | "cpl" | "ocx") => (extract_pe_icon_png(path, icon_index)?, "png"),
        _ => return None,
    };

    let tag = icon_cache_stem(&format!(
        "{}|{icon_index}|{source_mtime_ms:?}",
        path.display()
    ));
    let file_name = format!("{stem}-{}.{ext}", &tag[..8]);
    let icon_cache_path = write_cache_file_atomic(&cache_dir.join(&file_name), &bytes)?;
    Some(ExtractedIcon {
        icon_cache_path,
        file_name,
        bytes: bytes.len() as u64,
        source: path.to_path_buf(),
        source_mtime_ms,
    })
}

/// Met en cache l'icône d'un `.app`. Son `Info.plist`, réécrit à chaque mise à jour de
/// l'application, sert de source datée pour savoir quand la renouveler.
#[cfg(target_os = "macos")]
fn extract_from_app_bundle(bundle: &Path, cache_dir: &Path, stem: &str) -> Option<ExtractedIcon> {
    let source = bundle.join("Contents").join("Info.plist");
    let source_mtime_ms = file_mtime_ms(&source);
    let bytes = crate::mac_bundle::icon_png(bundle, ICON_DISPLAY_PX)?;

    let tag = icon_cache_stem(&format!("{}|{source_mtime_ms:?}", bundle.display()));
    let file_name = format!("{stem}-{}.png", &tag[..8]);
    let icon_cache_path = write_cache_file_atomic(&cache_dir.join(&file_name), &bytes)?;
    Some(ExtractedIcon {
        icon_cache_path,
        file_name,
        bytes: bytes.len() as u64,
        source,
        source_mtime_ms,
    })
}

/// Extrait et met en cache l'icône d'une cible (Steam librarycache → `DisplayIcon` → `.app` macOS → `.exe`/`.ico` fallback).
pub fn extract_icon_for_target(
    target: &IconTarget,
    cache_dir: &Path,
    steam_roots: &[PathBuf],
) -> Option<ExtractedIcon> {
    let stem = icon_cache_stem(&target.id);

    // 1. Jaquette / icône locale Steam (`appcache/librarycache`)
    if let Some(app_id) = target.steam_app_id
        && let Some(steam_img) = find_steam_librarycache_image(steam_roots, app_id)
        && let Some(icon) = extract_from_source_path(&steam_img, 0, cache_dir, &stem)
    {
        return Some(icon);
    }

    // 2. `DisplayIcon` (Registre Windows / Portable)
    if let Some(raw_icon) = target.display_icon.as_deref()
        && let Some((icon_path, icon_index)) = parse_display_icon_spec(raw_icon)
        && let Some(icon) =
            extract_from_source_path(Path::new(&icon_path), icon_index, cache_dir, &stem)
    {
        return Some(icon);
    }

    // 3. Icône d'une application macOS, telle que l'affiche le Finder
    #[cfg(target_os = "macos")]
    if let Some(location) = target.install_location.as_deref()
        && let Some(app) = crate::mac_bundle::app_of_item(&target.id, Path::new(location))
        && let Some(icon) = extract_from_app_bundle(&app, cache_dir, &stem)
    {
        return Some(icon);
    }

    // 4. Fallback `.ico` ou `.exe` principal dans `install_location`
    let fallback_path =
        find_fallback_icon_in_install_dir(target.install_location.as_deref()?, &target.name)?;
    extract_from_source_path(&fallback_path, 0, cache_dir, &stem)
}

/// Extrait les icônes d'une liste de cibles en parallèle, avec support d'annulation et callback de progression.
pub fn extract_icons_parallel<F>(
    targets: Vec<IconTarget>,
    cache_dir: PathBuf,
    steam_roots: Vec<PathBuf>,
    cancel: Arc<AtomicBool>,
    on_progress: F,
) where
    F: Fn(&IconTarget, Option<ExtractedIcon>, usize, usize) + Send + Sync,
{
    let total = targets.len();
    if total == 0 {
        return;
    }

    let _ = fs::create_dir_all(&cache_dir);

    let queue = Arc::new(Mutex::new(targets));
    let completed = Arc::new(AtomicUsize::new(0));
    let worker_count = total.min(MAX_PARALLEL_ICON_WORKERS);
    let callback = &on_progress;
    let cache_dir_ref = &cache_dir;
    let steam_roots_ref = &steam_roots;

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let queue = Arc::clone(&queue);
            let completed = Arc::clone(&completed);
            let cancel = Arc::clone(&cancel);

            scope.spawn(move || {
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }

                    let next_target = {
                        let Ok(mut guard) = queue.lock() else {
                            break;
                        };
                        guard.pop()
                    };

                    let Some(target) = next_target else {
                        break;
                    };

                    let extracted =
                        extract_icon_for_target(&target, cache_dir_ref, steam_roots_ref);

                    let done = completed.fetch_add(1, Ordering::SeqCst) + 1;
                    callback(&target, extracted, done, total);
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mokuro_{prefix}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_display_icon_specs_with_quotes_and_indices() {
        assert_eq!(
            parse_display_icon_spec("\"C:\\Program Files\\App\\app.exe\",0"),
            Some(("C:\\Program Files\\App\\app.exe".to_string(), 0))
        );
        assert_eq!(
            parse_display_icon_spec("C:\\Tools\\tool.exe,-101"),
            Some(("C:\\Tools\\tool.exe".to_string(), -101))
        );
        assert_eq!(
            parse_display_icon_spec("D:\\Games\\Game\\game.ico"),
            Some(("D:\\Games\\Game\\game.ico".to_string(), 0))
        );
        // Rejette UNC, traversée `..` et URI
        assert_eq!(parse_display_icon_spec("\\\\server\\share\\icon.ico"), None);
        assert_eq!(
            parse_display_icon_spec("C:\\Program Files\\..\\Windows\\icon.ico"),
            None
        );
        assert_eq!(
            parse_display_icon_spec("https://example.com/icon.png"),
            None
        );
    }

    #[test]
    fn encodes_valid_png_with_ihdr_idat_and_iend() {
        // 2x2 RGBA pixels
        let pixels = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 128,
        ];
        let png = encode_rgba_png(2, 2, &pixels).expect("valid PNG bytes");
        assert_eq!(detect_image_extension_from_bytes(&png), Some("png"));
        assert_eq!(&png[12..16], b"IHDR");
        assert!(png.windows(4).any(|w| w == b"IDAT"));
        assert!(png.ends_with(b"IEND\xAE\x42\x60\x82"));
    }

    #[test]
    fn extracts_steam_librarycache_icon() {
        let temp = unique_temp_dir("steam_icons");
        let steam_root = temp.join("Steam");
        let cache_dir = temp.join("icon-cache");
        let app_dir = steam_root.join("appcache").join("librarycache").join("730");
        fs::create_dir_all(&app_dir).unwrap();

        // Image PNG synthétique valide
        let png_bytes = encode_rgba_png(1, 1, &[10, 20, 30, 255]).unwrap();
        let src_icon = app_dir.join("icon.png");
        fs::write(&src_icon, &png_bytes).unwrap();

        let target = IconTarget {
            id: "steam:730".to_string(),
            name: "Counter-Strike 2".to_string(),
            version: None,
            steam_app_id: Some(730),
            display_icon: None,
            install_location: None,
            known_path: None,
        };

        let icon = extract_icon_for_target(&target, &cache_dir, &[steam_root])
            .expect("extract steam icon");
        assert!(icon.file_name.ends_with(".png"));
        assert_eq!(icon.source, src_icon);
        assert!(icon.source_mtime_ms.is_some());
        assert_eq!(fs::read(&icon.icon_cache_path).unwrap(), png_bytes);

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn shrinks_large_covers_and_leaves_small_images_untouched() {
        let encode = |width, height, format| {
            let mut out = Cursor::new(Vec::new());
            image::RgbImage::from_fn(width, height, |x, y| {
                image::Rgb([(x * 7) as u8, (y * 5) as u8, (x ^ y) as u8])
            })
            .write_to(&mut out, format)
            .unwrap();
            out.into_inner()
        };

        let header = encode(920, 430, ImageFormat::Jpeg);
        let small = shrink_image(&header, "jpg").expect("jaquette réduite");
        assert!(small.len() * 5 < header.len());
        assert_eq!(detect_image_extension_from_bytes(&small), Some("jpg"));
        let decoded = image::load_from_memory(&small).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (96, 96));

        let logo = encode(512, 256, ImageFormat::Png);
        let small_logo = shrink_image(&logo, "png").expect("logo réduit");
        let decoded = image::load_from_memory(&small_logo).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (96, 48));

        assert!(shrink_image(&encode(32, 32, ImageFormat::Jpeg), "jpg").is_none());
        assert!(shrink_image(&[0xFF, 0xD8, 0xFF, 0x00], "jpg").is_none());
    }

    #[test]
    #[cfg_attr(
        not(windows),
        ignore = "normalize_path suppose des chemins Windows (MOK-44)"
    )]
    fn copies_direct_ico_and_rejects_corrupt_files() {
        let temp = unique_temp_dir("direct_ico");
        let cache_dir = temp.join("icon-cache");

        // Fichier ICO minimal (en-tête valide)
        let good_ico = temp.join("app.ico");
        fs::write(&good_ico, [0x00, 0x00, 0x01, 0x00, 0x01, 0x00]).unwrap();

        let bad_ico = temp.join("corrupt.ico");
        fs::write(&bad_ico, b"not an icon").unwrap();

        let good_target = IconTarget {
            id: "reg:hklm64:GoodApp".to_string(),
            name: "GoodApp".to_string(),
            version: None,
            steam_app_id: None,
            display_icon: Some(good_ico.to_string_lossy().to_string()),
            install_location: None,
            known_path: None,
        };
        let cached =
            extract_icon_for_target(&good_target, &cache_dir, &[]).expect("should cache valid ico");
        assert!(cached.file_name.ends_with(".ico"));

        let bad_target = IconTarget {
            id: "reg:hklm64:BadApp".to_string(),
            name: "BadApp".to_string(),
            version: None,
            steam_app_id: None,
            display_icon: Some(bad_ico.to_string_lossy().to_string()),
            install_location: None,
            known_path: None,
        };
        assert!(extract_icon_for_target(&bad_target, &cache_dir, &[]).is_none());

        let _ = fs::remove_dir_all(&temp);
    }
}
