//! Garde-fous système de fichiers Windows pour le scanner disque Mokuro (Audit SEC-03) :
//! - rejet strict des racines de disques, dossiers système/partagés, profils utilisateurs et bibliothèques racines ;
//! - détection sans ouverture de fichier des Reparse Points (anti-boucles jonctions NTFS) et des fichiers Cloud OneDrive/iCloud ;
//! - calcul de la taille réellement allouée sur disque (`GetCompressedFileSizeW`) pour les fichiers compressés NTFS / sparse.

use std::fs;
use std::path::Path;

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

/// Vérifie qu'un chemin de dossier d'installation est suffisamment spécifique et sûr
/// pour être parcouru récursivement ou configuré comme dossier portable.
pub fn is_safe_scannable_dir(raw_path: &str) -> bool {
    let trimmed = raw_path.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return false;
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

#[cfg(not(windows))]
pub fn should_skip_entry_metadata(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// Retourne la taille réellement allouée sur disque pour un fichier :
/// - pour un fichier standard non compressé, retourne `meta.len()` sans appel système additionnel ;
/// - pour un fichier compressé NTFS ou sparse sous Windows, interroge `GetCompressedFileSizeW`
///   (qui lit les métadonnées NTFS sans déclencher de rappel Cloud ni lire le contenu).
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
    meta.len()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
