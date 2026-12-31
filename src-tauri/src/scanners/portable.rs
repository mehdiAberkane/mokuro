use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::fs_guard::is_safe_scannable_dir;
#[cfg(windows)]
use crate::models::clean_opt_string;
use crate::models::{
    InstalledItem, ItemKind, ItemSource, SizeSource, extract_drive, normalize_path,
};
use crate::scanners::steam::unix_secs_to_iso_date;

/// Plafond d'applications détectées par dossier personnalisé.
const MAX_ENTRIES_PER_PORTABLE_ROOT: usize = 200;

#[derive(Debug, Default, Clone)]
pub struct PeMetadata {
    pub product_name: Option<String>,
    pub company_name: Option<String>,
    pub version: Option<String>,
}

/// Lit les métadonnées PE (`FileVersionInfo`) d'un exécutable Windows (.exe) via Win32.
#[cfg(windows)]
pub fn read_pe_version_info(exe_path: &Path) -> PeMetadata {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };

    fn to_wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn query_string(data: &[u8], subblock: &str) -> Option<String> {
        let wide_sub = to_wide(OsStr::new(subblock));
        let mut ptr_val: *mut core::ffi::c_void = ptr::null_mut();
        let mut len: u32 = 0;

        // SAFETY: `data` est un tampon valide rempli par `GetFileVersionInfoW` et `wide_sub` est terminé par NUL.
        let ok = unsafe {
            VerQueryValueW(
                data.as_ptr().cast(),
                wide_sub.as_ptr(),
                &mut ptr_val,
                &mut len,
            )
        };
        if ok == 0 || ptr_val.is_null() || len == 0 {
            return None;
        }

        // SAFETY: `VerQueryValueW` retourne un pointeur vers une chaîne UTF-16 de longueur `len` dans `data`.
        let slice = unsafe { std::slice::from_raw_parts(ptr_val.cast::<u16>(), len as usize) };
        let trimmed_len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        let text = String::from_utf16_lossy(&slice[..trimmed_len]);
        clean_opt_string(Some(&text))
    }

    let wide_path = to_wide(exe_path.as_os_str());
    let mut handle: u32 = 0;
    // SAFETY: `wide_path` est une chaîne UTF-16 terminée par NUL.
    let size = unsafe { GetFileVersionInfoSizeW(wide_path.as_ptr(), &mut handle) };
    if size == 0 || size > 4 * 1024 * 1024 {
        return PeMetadata::default();
    }

    let mut buffer = vec![0u8; size as usize];
    // SAFETY: `buffer` a exactement `size` octets alloués pour `GetFileVersionInfoW`.
    let ok =
        unsafe { GetFileVersionInfoW(wide_path.as_ptr(), 0, size, buffer.as_mut_ptr().cast()) };
    if ok == 0 {
        return PeMetadata::default();
    }

    // Récupère la table de traduction (lang + codepage) si disponible, sinon fallback EN-US / neutre
    let mut lang_prefixes: Vec<String> = Vec::new();
    let trans_sub = to_wide(OsStr::new("\\VarFileInfo\\Translation"));
    let mut trans_ptr: *mut core::ffi::c_void = ptr::null_mut();
    let mut trans_len: u32 = 0;
    // SAFETY: `buffer` est valide et `trans_sub` est terminé par NUL.
    let trans_ok = unsafe {
        VerQueryValueW(
            buffer.as_ptr().cast(),
            trans_sub.as_ptr(),
            &mut trans_ptr,
            &mut trans_len,
        )
    };
    if trans_ok != 0 && !trans_ptr.is_null() && trans_len >= 4 {
        // SAFETY: `trans_ptr` contient au moins 2 `u16` (lang_id, codepage).
        let pair = unsafe { std::slice::from_raw_parts(trans_ptr.cast::<u16>(), 2) };
        lang_prefixes.push(format!("{:04x}{:04x}", pair[0], pair[1]));
    }
    lang_prefixes.push("040904b0".to_string());
    lang_prefixes.push("040904e4".to_string());
    lang_prefixes.push("000004b0".to_string());

    let query_any = |field: &str| -> Option<String> {
        for prefix in &lang_prefixes {
            let subblock = format!("\\StringFileInfo\\{prefix}\\{field}");
            if let Some(val) = query_string(&buffer, &subblock) {
                return Some(val);
            }
        }
        None
    };

    PeMetadata {
        product_name: query_any("ProductName").or_else(|| query_any("FileDescription")),
        company_name: query_any("CompanyName"),
        version: query_any("ProductVersion").or_else(|| query_any("FileVersion")),
    }
}

#[cfg(not(windows))]
pub fn read_pe_version_info(_exe_path: &Path) -> PeMetadata {
    PeMetadata::default()
}

fn is_ignored_helper_exe(stem_lower: &str) -> bool {
    stem_lower.starts_with("unins")
        || stem_lower.contains("uninstall")
        || stem_lower.starts_with("setup")
        || stem_lower.contains("updater")
        || stem_lower.contains("crashreport")
        || stem_lower.contains("crashhandler")
        || stem_lower == "vc_redist"
}

fn collect_exe_candidates(search_dir: &Path, candidates: &mut Vec<(PathBuf, String, u64)>) {
    let Ok(entries) = fs::read_dir(search_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() || ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        let is_exe = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        if !is_exe {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let stem_lower = stem.to_ascii_lowercase();
        if is_ignored_helper_exe(&stem_lower) {
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        candidates.push((path, stem_lower, size));
    }
}

fn pick_primary_exe(dir: &Path, folder_name: &str) -> Option<PathBuf> {
    let mut candidates: Vec<(PathBuf, String, u64)> = Vec::new();
    let folder_lower = folder_name.to_ascii_lowercase();

    collect_exe_candidates(dir, &mut candidates);
    if candidates.is_empty() {
        let bin_sub = dir.join("bin");
        if bin_sub.is_dir() {
            collect_exe_candidates(&bin_sub, &mut candidates);
        }
    }

    // Priorité : nom proche du dossier, sinon le binaire principal le plus volumineux
    candidates.sort_by(|a, b| {
        let a_match =
            a.1 == folder_lower || folder_lower.contains(&a.1) || a.1.contains(&folder_lower);
        let b_match =
            b.1 == folder_lower || folder_lower.contains(&b.1) || b.1.contains(&folder_lower);
        b_match.cmp(&a_match).then_with(|| b.2.cmp(&a.2))
    });

    candidates.into_iter().next().map(|(path, _, _)| path)
}

fn path_mtime_iso(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    let secs = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs();
    unix_secs_to_iso_date(secs)
}

/// Identifiant opaque pour une application portable (hash FNV-1a 64 bits du chemin normalisé),
/// afin que le chemin local et le nom d'utilisateur ne fuitent jamais dans `InstalledItem.id` (MOK-33).
fn opaque_portable_id(key: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.to_ascii_lowercase().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("portable:{hash:016x}")
}

/// Scanne un dossier personnalisé d'applications portables (sous-dossiers + `.exe` autonomes).
pub fn scan_portable_root(root: &Path) -> Vec<InstalledItem> {
    let Some(root_str) = root.to_str() else {
        return Vec::new();
    };
    if !is_safe_scannable_dir(root_str) {
        return Vec::new();
    }

    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };

    let mut items = Vec::new();
    const MAX_RAW_DIR_ENTRIES: usize = 5_000;

    // Le plafond `MAX_ENTRIES_PER_PORTABLE_ROOT` s'applique aux applications retenues (MOK-36),
    // pas aux fichiers annexes du dossier ; un garde-fou large évite tout parcours infini.
    for entry in entries.flatten().take(MAX_RAW_DIR_ENTRIES) {
        if items.len() >= MAX_ENTRIES_PER_PORTABLE_ROOT {
            break;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }

        let path = entry.path();
        if ft.is_dir() {
            let Some(folder_name) = entry.file_name().to_str().map(ToString::to_string) else {
                continue;
            };
            let Some(primary_exe) = pick_primary_exe(&path, &folder_name) else {
                continue;
            };

            let pe = read_pe_version_info(&primary_exe);
            let name = pe.product_name.unwrap_or_else(|| folder_name.clone());
            let install_location = path.to_str().and_then(normalize_path);
            let drive = install_location.as_deref().and_then(extract_drive);
            let display_icon = primary_exe.to_str().and_then(normalize_path);

            let id_key = install_location.as_deref().unwrap_or(&folder_name);

            items.push(InstalledItem {
                id: opaque_portable_id(id_key),
                name,
                kind: ItemKind::Program,
                source: ItemSource::Portable,
                publisher: pe
                    .company_name
                    .or_else(|| Some("Application portable".to_string())),
                version: pe.version,
                install_location,
                drive,
                size_bytes: None,
                size_source: SizeSource::Unknown,
                install_date: path_mtime_iso(&primary_exe).or_else(|| path_mtime_iso(&path)),
                version_date: None,
                last_used_at: None,
                uninstall_string: None,
                display_icon,
                icon_cache_path: None,
                steam_app_id: None,
                startup_impact: Default::default(),
                startup_entries: Vec::new(),
            });
        } else if ft.is_file() {
            let is_exe = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
            if !is_exe {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if is_ignored_helper_exe(&stem.to_ascii_lowercase()) {
                continue;
            }

            let pe = read_pe_version_info(&path);
            let name = pe.product_name.unwrap_or_else(|| stem.to_string());
            let size_bytes = entry.metadata().ok().map(|m| m.len()).filter(|&s| s > 0);
            let install_location = root.to_str().and_then(normalize_path);
            let drive = install_location.as_deref().and_then(extract_drive);
            let display_icon = path.to_str().and_then(normalize_path);
            let id_key = display_icon.as_deref().unwrap_or(stem);

            items.push(InstalledItem {
                id: opaque_portable_id(id_key),
                name,
                kind: ItemKind::Program,
                source: ItemSource::Portable,
                publisher: pe
                    .company_name
                    .or_else(|| Some("Application portable".to_string())),
                version: pe.version,
                install_location,
                drive,
                size_bytes,
                size_source: if size_bytes.is_some() {
                    SizeSource::DiskExact
                } else {
                    SizeSource::Unknown
                },
                install_date: path_mtime_iso(&path),
                version_date: None,
                last_used_at: None,
                uninstall_string: None,
                display_icon,
                icon_cache_path: None,
                steam_app_id: None,
                startup_impact: Default::default(),
                startup_entries: Vec::new(),
            });
        }
    }

    items
}

/// Scanne l'ensemble des dossiers personnalisés configurés.
pub fn scan_portable_dirs(dirs: &[String]) -> Vec<InstalledItem> {
    let mut items = Vec::new();
    for dir in dirs {
        items.extend(scan_portable_root(Path::new(dir)));
    }
    items
}
