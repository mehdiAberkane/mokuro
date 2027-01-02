//! Garde-fous système de fichiers Windows pour le scanner disque Mokuro (Audit SEC-03) :
//! - rejet strict des racines de disques, dossiers système/partagés, profils utilisateurs et bibliothèques racines ;
//! - détection sans ouverture de fichier des Reparse Points (anti-boucles jonctions NTFS) et des fichiers Cloud OneDrive/iCloud ;
//! - calcul de la taille réellement allouée sur disque (`GetCompressedFileSizeW`) pour les fichiers compressés NTFS / sparse.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Plafond par défaut (2 Mo) pour la lecture de manifestes / fichiers de configuration tiers (MOK-29).
pub const MAX_MANIFEST_READ_BYTES: u64 = 2 * 1024 * 1024;

pub const FILE_ATTRIBUTE_SPARSE_FILE: u32 = 0x0000_0200;
pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
pub const FILE_ATTRIBUTE_COMPRESSED: u32 = 0x0000_0800;
pub const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
pub const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
pub const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;

/// Indique si le masque d'attributs Win32 désigne un Reparse Point (symlink / jonction / mount point).
pub const fn is_reparse_point_attr(attrs: u32) -> bool {
    (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

/// Indique si le masque d'attributs Win32 désigne un fichier Cloud non matérialisé (OneDrive / iCloud)
/// qui déclencherait un téléchargement réseau en cas d'ouverture.
pub const fn is_cloud_placeholder_attr(attrs: u32) -> bool {
    (attrs
        & (FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS))
        != 0
}

/// Indique si le fichier est compressé NTFS (CompactOS/XPRESS/LZX) ou sparse,
/// nécessitant `GetCompressedFileSizeW` pour connaître son empreinte réelle sur disque.
pub const fn is_compressed_or_sparse_attr(attrs: u32) -> bool {
    (attrs & (FILE_ATTRIBUTE_COMPRESSED | FILE_ATTRIBUTE_SPARSE_FILE)) != 0
}

/// Extensions de dossiers que macOS présente comme un seul fichier (paquets/bundles).
/// Liste de repli partagée entre l'analyseur de disque et le détecteur de doublons (MOK-134),
/// complétée sur macOS par l'interrogation système `NSURLIsPackageKey`.
pub const PACKAGE_EXTENSIONS: &[&str] = &[
    "app",
    "appex",
    "band",
    "bundle",
    "fcpbundle",
    "framework",
    "imovielibrary",
    "kext",
    "key",
    "logicx",
    "musiclibrary",
    "numbers",
    "pages",
    "photoslibrary",
    "plugin",
    "pvm",
    "rtfd",
    "sparsebundle",
    "tvlibrary",
    "utm",
    "vmwarevm",
    "xcodeproj",
];

/// Vrai si le nom du dossier porte une extension connue de paquet macOS.
pub fn has_package_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            let lower = ext.to_ascii_lowercase();
            PACKAGE_EXTENSIONS.contains(&lower.as_str())
        })
}

#[cfg(target_os = "macos")]
fn is_system_declared_package(path: &Path) -> bool {
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2_foundation::{NSNumber, NSString, NSURL, NSURLIsPackageKey};

    let Some(raw) = path.to_str() else {
        return false;
    };
    autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath(&NSString::from_str(raw));
        let mut value: Option<Retained<AnyObject>> = None;
        // SAFETY : clé constante du framework Foundation ; `value` reçoit un objet retenu ou `nil`.
        let ok = unsafe { url.getResourceValue_forKey_error(&mut value, NSURLIsPackageKey) };
        ok.is_ok()
            && value
                .and_then(|obj| obj.downcast::<NSNumber>().ok())
                .is_some_and(|num| num.boolValue())
    })
}

/// Vrai si `path` est un paquet macOS (application, photothèque, VM, etc.), reconnu soit par la
/// liste d'extensions connues, soit par macOS (`NSURLIsPackageKey`).
#[cfg(target_os = "macos")]
pub fn is_macos_package_dir(path: &Path) -> bool {
    has_package_extension(path) || is_system_declared_package(path)
}

#[cfg(not(target_os = "macos"))]
pub fn is_macos_package_dir(path: &Path) -> bool {
    has_package_extension(path)
}

/// Vrai si `path` se trouve à l'intérieur d'un paquet macOS (un de ses dossiers parents est un paquet).
pub fn is_inside_macos_package(path: &Path) -> bool {
    path.ancestors()
        .skip(1)
        .any(|ancestor| ancestor.file_name().is_some() && is_macos_package_dir(ancestor))
}

/// Dossiers personnels dont la première lecture fait apparaître une demande de macOS.
#[cfg(target_os = "macos")]
const PROMPTING_FOLDERS: [&str; 10] = [
    "Desktop",
    "Documents",
    "Downloads",
    "Movies",
    "Music",
    "Pictures",
    "Library/CloudStorage",
    "Library/Containers",
    "Library/Group Containers",
    "Library/Mobile Documents",
];

#[cfg(target_os = "macos")]
fn is_prompting_folder(path: &Path, home: &Path) -> bool {
    path.strip_prefix(home).is_ok_and(|relative| {
        PROMPTING_FOLDERS
            .iter()
            .any(|folder| relative == Path::new(folder))
    })
}

#[cfg(target_os = "macos")]
fn is_inside_prompting_folder(path: &Path, home: &Path) -> bool {
    path.strip_prefix(home).is_ok_and(|relative| {
        PROMPTING_FOLDERS
            .iter()
            .any(|folder| relative.starts_with(Path::new(folder)))
    })
}

/// Vrai si `path` est un dossier protégé de macOS ou un de ses sous-dossiers (MOK-143).
/// À utiliser avant toute lecture directe d'un emplacement par défaut (ex. UTM dans
/// `~/Library/Containers/...`, VMware dans `~/Documents/...`, disque Docker).
#[cfg(target_os = "macos")]
pub fn is_protected_macos_path(path: &Path) -> bool {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .is_some_and(|home| home.is_absolute() && is_inside_prompting_folder(path, &home))
}

#[cfg(not(target_os = "macos"))]
pub fn is_protected_macos_path(_path: &Path) -> bool {
    false
}

/// Vrai si descendre dans ce sous-dossier ferait surgir une demande d'autorisation de macOS
/// (MOK-55). Un dossier choisi par l'utilisateur, lui, est lu directement : seul un parcours
/// qui tombe dessus par hasard passe par ici.
#[cfg(target_os = "macos")]
pub fn prompts_for_access(path: &Path) -> bool {
    std::env::var_os("HOME").is_some_and(|home| is_prompting_folder(path, Path::new(&home)))
        && !crate::full_disk_access::detect().can_read_protected()
}

#[cfg(not(target_os = "macos"))]
pub fn prompts_for_access(_path: &Path) -> bool {
    false
}

/// Vérifie qu'un chemin de dossier d'installation est suffisamment spécifique et sûr
/// pour être parcouru récursivement ou configuré comme dossier portable.
pub fn is_safe_scannable_dir(raw_path: &str) -> bool {
    let trimmed = raw_path.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return false;
    }

    #[cfg(not(windows))]
    if trimmed.starts_with('/') || trimmed.starts_with('~') {
        let home = std::env::var("HOME").unwrap_or_default();
        return is_safe_posix_dir(trimmed, &home) || is_strictly_inside_temp_dir(trimmed);
    }

    let normalized = trimmed.replace('/', "\\");

    // Rejeter toute traversée de chemin explicite
    if normalized.split('\\').any(|seg| seg == "..") {
        return false;
    }

    // Retirer un éventuel préfixe de chemin long Windows `\\?\` tout en rejetant les UNC `\\server\share`
    let stripped = if let Some(rest) = normalized.strip_prefix("\\\\?\\") {
        if rest.to_ascii_lowercase().starts_with("unc\\") {
            return false;
        }
        rest
    } else if normalized.starts_with("\\\\") {
        return false;
    } else {
        normalized.as_str()
    };

    let lower = stripped.trim_end_matches('\\').to_ascii_lowercase();
    let bytes = lower.as_bytes();

    // Bloquer les racines de lecteur (ex: "C:", "D:")
    if bytes.len() <= 2 || (bytes.len() == 3 && bytes[1] == b':' && bytes[2] == b'\\') {
        return false;
    }

    let without_drive = if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        lower[2..].trim_start_matches('\\')
    } else {
        lower.trim_start_matches('\\')
    };

    let segments: Vec<&str> = without_drive
        .split('\\')
        .filter(|s| !s.is_empty())
        .collect();

    if segments.is_empty() {
        return false;
    }

    // Rejeter la racine OneDrive utilisateur (ex: Users\<user>\OneDrive ou OneDrive - Entreprise)
    if let ["users", _, folder] = segments.as_slice()
        && (*folder == "onedrive" || folder.starts_with("onedrive -"))
    {
        return false;
    }

    // Rejeter les dossiers système, racines partagées et racines de bibliothèques Steam
    !matches!(
        segments.as_slice(),
        ["windows"]
            | ["windows", ..]
            | ["program files"]
            | ["program files", "common files"]
            | ["program files (x86)"]
            | ["program files (x86)", "common files"]
            | ["program files (x86)", "steam"]
            | ["program files (x86)", "steam", "steamapps"]
            | ["program files (x86)", "steam", "steamapps", "common"]
            | ["programdata"]
            | ["users"]
            | ["users", _]
            | ["users", _, "appdata"]
            | ["users", _, "appdata", "local"]
            | ["users", _, "appdata", "local", "temp"]
            | ["users", _, "appdata", "local", "programs"]
            | ["users", _, "appdata", "locallow"]
            | ["users", _, "appdata", "roaming"]
            | ["users", _, "desktop"]
            | ["users", _, "documents"]
            | ["users", _, "downloads"]
            | ["steam"]
            | ["steamlibrary"]
            | ["steamlibrary", "steamapps"]
            | ["steamlibrary", "steamapps", "common"]
            | ["$recycle.bin"]
            | ["$recycle.bin", ..]
            | ["system volume information"]
            | ["system volume information", ..]
            | ["perflogs"]
            | ["recovery"]
            | ["recovery", ..]
            | ["temp"]
            | ["tmp"]
    )
}

/// Garde-fou POSIX (macOS, MOK-58) : refuse la racine, les dossiers système et les racines
/// partagées (applications, bibliothèques, dossier personnel, volumes). Comparaison insensible
/// à la casse (APFS l'est par défaut). `~` désigne le dossier personnel `home`.
pub fn is_safe_posix_dir(raw_path: &str, home: &str) -> bool {
    let trimmed = raw_path.trim();
    let expanded = if trimmed == "~" {
        home.to_string()
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        format!("{}/{rest}", home.trim_end_matches('/'))
    } else {
        trimmed.to_string()
    };
    if !expanded.starts_with('/') || expanded.contains('\0') {
        return false;
    }
    let lower = expanded.to_lowercase();
    let segments: Vec<&str> = lower
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if segments.is_empty() || segments.contains(&"..") {
        return false;
    }

    // Le dossier personnel, quel que soit son emplacement, et ses racines usuelles.
    let home_lower = home.trim_end_matches('/').to_lowercase();
    let home_segments: Vec<&str> = home_lower.split('/').filter(|s| !s.is_empty()).collect();
    if !home_segments.is_empty() && segments.starts_with(&home_segments) {
        let rest = &segments[home_segments.len()..];
        if is_forbidden_home_subpath(rest) {
            return false;
        }
    }
    if let ["users", _, rest @ ..] = segments.as_slice()
        && is_forbidden_home_subpath(rest)
    {
        return false;
    }

    !matches!(
        segments.as_slice(),
        ["system", ..]
            | ["bin", ..]
            | ["sbin", ..]
            | ["private", ..]
            | ["etc", ..]
            | ["var", ..]
            | ["tmp", ..]
            | ["dev", ..]
            | ["cores", ..]
            | ["usr"]
            | ["usr", "local"]
            | ["usr", "local", _]
            | ["opt"]
            | ["opt", "homebrew"]
            | ["opt", "homebrew", _]
            | ["library"]
            | ["library", "application support"]
            | ["library", "caches"]
            | ["library", "preferences"]
            | ["library", "launchagents"]
            | ["library", "launchdaemons"]
            | ["library", "frameworks"]
            | ["applications"]
            | ["applications", "utilities"]
            | ["users"]
            | ["users", "shared"]
            | ["volumes"]
            | ["volumes", _]
            | [".vol", ..]
    ) && !matches!(segments.as_slice(), ["usr", second, ..] if *second != "local")
}

/// Sous-dossier strict du dossier temporaire du processus (`/var/folders/…/T/<x>` sous
/// macOS, aussi vu comme `/private/var/…`) : sans risque, et nécessaire aux dossiers de travail.
#[cfg(not(windows))]
fn is_strictly_inside_temp_dir(path: &str) -> bool {
    if path.split('/').any(|seg| seg == "..") {
        return false;
    }
    let temp = std::env::temp_dir();
    let Some(temp) = temp.to_str().map(|t| t.trim_end_matches('/').to_string()) else {
        return false;
    };
    if temp.len() < 5 {
        return false;
    }
    let mut candidates = vec![temp.clone()];
    if let Some(rest) = temp.strip_prefix("/private") {
        candidates.push(rest.to_string());
    } else {
        candidates.push(format!("/private{temp}"));
    }
    let path = path.trim_end_matches('/');
    candidates.iter().any(|base| {
        path.strip_prefix(base.as_str())
            .is_some_and(|rest| rest.len() > 1 && rest.starts_with('/'))
    })
}

/// Racines du dossier personnel à ne jamais parcourir en entier (`rest` est le chemin
/// relatif au dossier personnel, déjà en minuscules).
fn is_forbidden_home_subpath(rest: &[&str]) -> bool {
    matches!(
        rest,
        [] | ["library"]
            | ["library", "application support"]
            | ["library", "caches"]
            | ["library", "containers"]
            | ["library", "group containers"]
            | ["library", "preferences"]
            | ["library", "mobile documents"]
            | ["library", "cloudstorage"]
            | ["applications"]
            | ["desktop"]
            | ["documents"]
            | ["downloads"]
            | [".trash"]
            | [".trash", ..]
    )
}

/// Fichier ou dossier dont le contenu est resté dans le nuage (`SF_DATALESS`, `<sys/stat.h>`) :
/// le lire, ou lister un tel dossier, déclencherait son téléchargement.
#[cfg(target_os = "macos")]
const SF_DATALESS: u32 = 0x4000_0000;

/// Indique si les drapeaux BSD (`st_flags`) désignent un élément iCloud non téléchargé.
#[cfg(target_os = "macos")]
const fn is_dataless_flags(flags: u32) -> bool {
    (flags & SF_DATALESS) != 0
}

/// Vérifie via `Metadata` (sans jamais ouvrir le fichier) si une entrée doit être ignorée
/// (Reparse Point / symlink ou placeholder Cloud OneDrive/iCloud).
#[cfg(windows)]
pub fn should_skip_entry_metadata(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    let attrs = meta.file_attributes();
    meta.file_type().is_symlink()
        || is_reparse_point_attr(attrs)
        || is_cloud_placeholder_attr(attrs)
}

#[cfg(target_os = "macos")]
pub fn should_skip_entry_metadata(meta: &fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    meta.file_type().is_symlink() || is_dataless_flags(meta.st_flags())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn should_skip_entry_metadata(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// Retourne la taille réellement allouée sur disque pour un fichier :
/// - pour un fichier standard non compressé, retourne `meta.len()` sans appel système additionnel ;
/// - pour un fichier compressé NTFS ou sparse sous Windows, interroge `GetCompressedFileSizeW`
///   (qui lit les métadonnées NTFS sans déclencher de rappel Cloud ni lire le contenu) ;
/// - hors Windows, additionne les blocs alloués, comme « sur le disque » dans le Finder.
///
/// APFS compte chaque clone (copie instantanée) comme un fichier complet : une somme de tailles
/// peut donc dépasser l'espace réellement occupé. Aucune API publique ne donne la part partagée.
#[cfg(windows)]
pub fn allocated_file_size_bytes(path: &Path, meta: &fs::Metadata) -> u64 {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Storage::FileSystem::{GetCompressedFileSizeW, INVALID_FILE_SIZE};

    let attrs = meta.file_attributes();
    if is_cloud_placeholder_attr(attrs) {
        return 0;
    }

    if !is_compressed_or_sparse_attr(attrs) {
        return meta.len();
    }

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut high: u32 = 0;

    // SAFETY: `wide` est terminé par NUL et `high` est un pointeur valide sur un `u32`.
    let low = unsafe { GetCompressedFileSizeW(wide.as_ptr(), &mut high) };
    if low == INVALID_FILE_SIZE {
        // SAFETY: `GetLastError` est sans effet de bord et sûr à appeler après un échec potentiel Win32.
        let err = unsafe { GetLastError() };
        if err != 0 {
            return meta.len();
        }
    }

    (u64::from(high) << 32) | u64::from(low)
}

#[cfg(not(windows))]
pub fn allocated_file_size_bytes(_path: &Path, meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    /// Unité de `st_blocks`, indépendante de la taille de bloc du volume.
    const STAT_BLOCK_BYTES: u64 = 512;
    meta.blocks().saturating_mul(STAT_BLOCK_BYTES)
}

/// Identité d'un fichier à plusieurs liens durs, pour ne compter son contenu qu'une fois.
#[cfg(not(windows))]
pub fn hard_link_id(meta: &fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    (meta.nlink() > 1).then(|| (meta.dev(), meta.ino()))
}

/// Windows ne donne pas cette information sans ouvrir le fichier.
#[cfg(windows)]
pub fn hard_link_id(_meta: &fs::Metadata) -> Option<(u64, u64)> {
    None
}

/// Lit un fichier local en plafonnant strictement sa taille à `max_bytes` et en refusant
/// les liens symboliques, jonctions NTFS et placeholders Cloud (MOK-29).
pub fn read_bounded(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || should_skip_entry_metadata(&meta) || meta.len() > max_bytes {
        return None;
    }

    let file = File::open(path).ok()?;
    let mut buf = Vec::with_capacity(meta.len().min(64 * 1024) as usize);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .ok()?;
    if (buf.len() as u64) > max_bytes {
        return None;
    }
    Some(buf)
}

/// Lit un fichier texte UTF-8 en plafonnant strictement sa taille à `max_bytes` (MOK-29).
pub fn read_bounded_string(path: &Path, max_bytes: u64) -> Option<String> {
    let bytes = read_bounded(path, max_bytes)?;
    String::from_utf8(bytes).ok()
}

/// Vérifie qu'un chemin issu d'un manifeste ou du Registre est un chemin local absolu
/// sans traversée `..` ni préfixe réseau UNC (`\\hôte\partage`) avant tout accès disque (MOK-29).
pub fn trusted_local_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }

    // Rejeter explicitement tout chemin réseau UNC (`\\...`, `//...`, `\\?\UNC\...`)
    if trimmed.starts_with("\\\\") || trimmed.starts_with("//") {
        let rest = trimmed.strip_prefix("\\\\?\\")?;
        if rest.to_ascii_lowercase().starts_with("unc\\") {
            return None;
        }
        return trusted_local_path(rest);
    }

    let normalized = trimmed.replace('/', "\\");
    if normalized.split('\\').any(|seg| seg == "..") {
        return None;
    }

    let bytes = normalized.as_bytes();
    let has_drive =
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';

    #[cfg(windows)]
    {
        if !has_drive {
            return None;
        }
        Some(PathBuf::from(normalized))
    }

    #[cfg(not(windows))]
    {
        if has_drive {
            return Some(PathBuf::from(normalized));
        }
        if !trimmed.starts_with('/') || trimmed.split('/').any(|seg| seg == "..") {
            return None;
        }
        Some(PathBuf::from(trimmed))
    }
}

/// Joint un sous-chemin strictement relatif `rel` à `base` en refusant tout préfixe absolu
/// (`C:\...`, `\...`, `/...`) ou segment parent (`..`) qui remplacerait `base` (MOK-29).
pub fn safe_join_relative(base: &Path, rel: &str) -> Option<PathBuf> {
    let trimmed = rel.trim().trim_matches('"').trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    if trimmed.starts_with('\\') || trimmed.starts_with('/') {
        return None;
    }
    if trimmed.split(['\\', '/']).any(|seg| seg == "..") {
        return None;
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return None;
    }

    let rel_path = Path::new(trimmed);
    let mut has_normal = false;
    for comp in rel_path.components() {
        match comp {
            Component::Normal(_) => has_normal = true,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if !has_normal {
        return None;
    }

    Some(base.join(rel_path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn personal_folders_are_flagged_only_at_their_root() {
        let home = Path::new("/Users/test");
        for name in ["Documents", "Desktop", "Library/Containers"] {
            assert!(is_prompting_folder(&home.join(name), home), "{name}");
        }
        for name in [
            "",
            "Applications",
            "Library",
            "Documents/Outils",
            "Library/Caches",
        ] {
            assert!(!is_prompting_folder(&home.join(name), home), "{name}");
        }
        assert!(!is_prompting_folder(Path::new("/Documents"), home));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn nested_paths_inside_prompting_folders_are_detected() {
        let home = Path::new("/Users/test");
        for name in [
            "Documents",
            "Documents/Virtual Machines.localized",
            "Library/Containers",
            "Library/Containers/com.utmapp.UTM/Data/Documents",
            "Library/Containers/com.docker.docker/Data/vms/0/data/Docker.raw",
        ] {
            assert!(is_inside_prompting_folder(&home.join(name), home), "{name}");
        }
        for name in [
            "",
            "VirtualBox VMs",
            "Parallels",
            "Library/Caches",
            "Virtual Machines.localized",
        ] {
            assert!(
                !is_inside_prompting_folder(&home.join(name), home),
                "{name}"
            );
        }
        assert!(!is_inside_prompting_folder(
            Path::new("/Users/Shared/Parallels"),
            home
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn detects_dataless_flag_among_others() {
        // UF_COMPRESSED (0x20) et UF_HIDDEN (0x8000) ne désignent pas un fichier resté dans iCloud.
        assert!(!is_dataless_flags(0));
        assert!(!is_dataless_flags(0x8020));
        assert!(is_dataless_flags(SF_DATALESS | 0x20));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn allocated_size_ignores_holes_of_sparse_files() {
        let path = std::env::temp_dir().join(format!("mokuro_sparse_{}", std::process::id()));
        let file = File::create(&path).unwrap();
        file.set_len(64 * 1024 * 1024).unwrap();
        let meta = fs::symlink_metadata(&path).unwrap();
        let allocated = allocated_file_size_bytes(&path, &meta);
        let _ = fs::remove_file(&path);
        assert_eq!(meta.len(), 64 * 1024 * 1024);
        assert!(allocated < 1024 * 1024, "{allocated} octets alloués");
    }

    #[test]
    fn rejects_macos_system_roots_and_shared_folders() {
        let home = "/Users/alice";
        let forbidden = [
            "/",
            "//",
            "/System",
            "/System/Volumes/Data/Applications/Foo.app",
            "/usr",
            "/usr/bin",
            "/usr/lib/foo",
            "/usr/local",
            "/usr/local/lib",
            "/bin",
            "/sbin/foo",
            "/private",
            "/private/var/folders/xy",
            "/tmp",
            "/var/log",
            "/etc",
            "/Library",
            "/library/application support",
            "/Library/Caches",
            "/Applications",
            "/Applications/",
            "/Applications/Utilities",
            "/Users",
            "/Users/Shared",
            "/Users/bob",
            "/Users/bob/Library",
            "/Users/bob/Library/Application Support",
            "/Users/bob/Downloads",
            "~",
            "~/",
            "~/Library",
            "~/Library/Caches",
            "~/Documents",
            "~/.Trash/Old.app",
            "/Volumes",
            "/Volumes/Data",
            "/opt/homebrew",
            "/opt/homebrew/Cellar",
            "/Applications/../System",
            "/Applications/Foo.app/../..",
            "relative/path",
            "",
        ];
        for path in forbidden {
            assert!(
                !is_safe_posix_dir(path, home),
                "aurait dû être refusé : {path}"
            );
        }

        let allowed = [
            "/Applications/Foo.app",
            "/Applications/Adobe Photoshop 2026/Adobe Photoshop 2026.app",
            "/Applications/Utilities/Tool.app",
            "~/Applications/Bar.app",
            "/Users/alice/Library/Application Support/Foo",
            "/Users/bob/Library/Caches/com.example.app",
            "/Library/Application Support/Vendor",
            "/usr/local/Cellar/wget",
            "/opt/homebrew/Cellar/wget",
            "/Volumes/Data/Games/Nebula",
        ];
        for path in allowed {
            assert!(
                is_safe_posix_dir(path, home),
                "aurait dû être accepté : {path}"
            );
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn scannable_dir_uses_posix_rules_outside_windows() {
        assert!(!is_safe_scannable_dir("/"));
        assert!(!is_safe_scannable_dir("/System/Library"));
        assert!(!is_safe_scannable_dir("~"));
        assert!(is_safe_scannable_dir("/Applications/Foo.app"));
        let temp = std::env::temp_dir();
        let temp = temp.to_str().unwrap().trim_end_matches('/');
        assert!(!is_safe_scannable_dir(temp));
        assert!(is_safe_scannable_dir(&format!("{temp}/mokuro-test")));
        assert!(!is_safe_scannable_dir(&format!("{temp}/x/../..")));
    }

    #[test]
    fn rejects_roots_system_dirs_unc_traversals_and_shared_libraries() {
        let forbidden = [
            "",
            "C:\\",
            "D:",
            "\\\\?\\C:\\",
            "\\\\?\\UNC\\server\\share\\app",
            "\\\\fileserver\\share\\app",
            "C:\\Program Files\\App\\..\\..\\Windows",
            "C:\\Windows",
            "C:\\Windows\\System32",
            "C:\\Program Files",
            "C:\\Program Files\\Common Files",
            "C:\\Program Files (x86)",
            "C:\\Program Files (x86)\\Common Files",
            "C:\\Program Files (x86)\\Steam\\steamapps\\common",
            "D:\\SteamLibrary\\steamapps\\common",
            "C:\\ProgramData",
            "C:\\Users\\Alice",
            "C:\\Users\\Alice\\AppData",
            "C:\\Users\\Alice\\AppData\\Local",
            "C:\\Users\\Alice\\AppData\\Local\\Temp",
            "C:\\Users\\Alice\\AppData\\Local\\Programs",
            "C:\\Users\\Alice\\OneDrive",
            "C:\\Users\\Alice\\OneDrive - Contoso",
            "C:\\$Recycle.Bin\\S-1-5-21",
            "C:\\System Volume Information",
        ];

        for path in forbidden {
            assert!(
                !is_safe_scannable_dir(path),
                "expected `{path}` to be rejected"
            );
        }
    }

    #[test]
    fn allows_specific_application_and_game_directories() {
        let allowed = [
            "C:\\Program Files\\7-Zip",
            "C:\\Program Files (x86)\\Steam\\steamapps\\common\\Half-Life",
            "D:\\SteamLibrary\\steamapps\\common\\Cyberpunk 2077",
            "C:\\Users\\Alice\\AppData\\Local\\Programs\\VS Code",
            "D:\\AppsPortables\\MiniTool",
            "\\\\?\\D:\\Games\\Starfield",
        ];

        for path in allowed {
            assert!(
                is_safe_scannable_dir(path),
                "expected `{path}` to be allowed"
            );
        }
    }

    #[test]
    fn classifies_win32_attribute_bitmasks_accurately() {
        assert!(is_reparse_point_attr(FILE_ATTRIBUTE_REPARSE_POINT));
        assert!(!is_reparse_point_attr(FILE_ATTRIBUTE_COMPRESSED));

        assert!(is_cloud_placeholder_attr(FILE_ATTRIBUTE_OFFLINE));
        assert!(is_cloud_placeholder_attr(FILE_ATTRIBUTE_RECALL_ON_OPEN));
        assert!(is_cloud_placeholder_attr(
            FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        ));
        assert!(!is_cloud_placeholder_attr(FILE_ATTRIBUTE_COMPRESSED));

        assert!(is_compressed_or_sparse_attr(FILE_ATTRIBUTE_COMPRESSED));
        assert!(is_compressed_or_sparse_attr(FILE_ATTRIBUTE_SPARSE_FILE));
        assert!(!is_compressed_or_sparse_attr(FILE_ATTRIBUTE_REPARSE_POINT));
    }

    #[test]
    fn read_bounded_rejects_oversized_files_and_reads_small_ones() {
        let dir = std::env::temp_dir().join(format!(
            "mokuro_bounded_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let small = dir.join("small.txt");
        fs::write(&small, "bonjour").unwrap();
        assert_eq!(read_bounded_string(&small, 64).as_deref(), Some("bonjour"));

        let big = dir.join("big.bin");
        fs::write(&big, vec![b'a'; 128]).unwrap();
        assert!(read_bounded(&big, 64).is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn trusted_local_path_and_safe_join_reject_unc_and_absolute_escapes() {
        assert!(trusted_local_path("\\\\attacker\\share\\game").is_none());
        assert!(trusted_local_path("//attacker/share/game").is_none());
        assert!(trusted_local_path("\\\\?\\UNC\\server\\share\\game").is_none());
        assert!(trusted_local_path("C:\\Games\\..\\Windows").is_none());
        assert!(trusted_local_path("relative\\path").is_none());
        #[cfg(windows)]
        assert!(trusted_local_path("C:\\Program Files\\Game").is_some());

        let base = Path::new("C:\\Steam\\steamapps\\common");
        assert!(safe_join_relative(base, "Cyberpunk 2077").is_some());
        assert!(safe_join_relative(base, "C:\\Windows\\System32").is_none());
        assert!(safe_join_relative(base, "\\Windows\\System32").is_none());
        assert!(safe_join_relative(base, "/etc/passwd").is_none());
        assert!(safe_join_relative(base, "..\\..\\Windows").is_none());
    }
}
