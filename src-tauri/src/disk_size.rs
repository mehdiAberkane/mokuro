use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::models::{InstalledItem, SizeSource};

/// Profondeur maximale de parcours d'un répertoire d'installation.
const MAX_SCAN_DEPTH: usize = 32;
/// Plafond d'entrées parcourues par dossier pour garantir une terminaison rapide.
const MAX_ENTRIES_PER_DIR: usize = 250_000;
/// Nombre maximal de threads workers pour le calcul disque parallèle.
const WORKER_COUNT: usize = 4;

#[cfg(windows)]
const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
#[cfg(windows)]
const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
#[cfg(windows)]
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;

/// Vérifie qu'un dossier d'installation est suffisamment spécifique pour être mesuré sans danger
/// (bloque les racines de lecteurs, dossiers système Windows et racines de profils utilisateurs).
pub fn is_safe_scannable_dir(raw_path: &str) -> bool {
    let trimmed = raw_path.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return false;
    }

    let normalized = trimmed.replace('/', "\\");
    let lower = normalized.trim_end_matches('\\').to_ascii_lowercase();

    // Bloquer les racines de lecteur (ex: "C:", "D:")
    let bytes = lower.as_bytes();
    if bytes.len() <= 2 || (bytes.len() == 3 && bytes[1] == b':' && bytes[2] == b'\\') {
        return false;
    }

    // Bloquer les chemins UNC réseau (\\server\share) pour éviter des blocages I/O réseau
    if lower.starts_with("\\\\") {
        return false;
    }

    // Extraire les segments après la lettre de lecteur (ex: "c:\program files\foo" -> ["program files", "foo"])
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

    // Dossiers système ou racines partagées strictement interdits
    !matches!(
        segments.as_slice(),
        ["windows"]
            | ["windows", ..]
            | ["program files"]
            | ["program files (x86)"]
            | ["programdata"]
            | ["users"]
            | ["users", _]
            | ["users", _, "appdata"]
            | ["users", _, "appdata", "local"]
            | ["users", _, "appdata", "locallow"]
            | ["users", _, "appdata", "roaming"]
            | ["users", _, "appdata", "local", "programs"]
            | ["users", _, "desktop"]
            | ["users", _, "documents"]
            | ["users", _, "downloads"]
            | ["$recycle.bin"]
            | ["system volume information"]
    )
}

/// Vérifie si une entrée de métadonnées doit être ignorée (reparse point / symlink ou fichier Cloud).
#[cfg(windows)]
fn is_skippable_windows_attrs(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    let attrs = meta.file_attributes();
    (attrs
        & (FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS))
        != 0
}

#[cfg(not(windows))]
fn is_skippable_windows_attrs(_meta: &fs::Metadata) -> bool {
    false
}

/// Calcule la taille réelle (en octets) d'un répertoire de manière itérative et sécurisée :
/// - ne suit jamais les liens symboliques ni les jonctions NTFS (anti-boucle) ;
/// - ignore les placeholders Cloud OneDrive sans déclencher de téléchargement ;
/// - respecte une profondeur max et un plafond d'entrées, ainsi qu'un drapeau d'annulation.
pub fn compute_dir_size_bytes(root: &Path, cancel: &AtomicBool) -> Option<u64> {
    let root_str = root.to_str()?;
    if !is_safe_scannable_dir(root_str) {
        return None;
    }

    let root_meta = fs::symlink_metadata(root).ok()?;
    if !root_meta.is_dir()
        || root_meta.file_type().is_symlink()
        || is_skippable_windows_attrs(&root_meta)
    {
        return None;
    }

    let mut total: u64 = 0;
    let mut visited: usize = 0;
    let mut stack: Vec<(PathBuf, usize)> = Vec::with_capacity(64);
    stack.push((root.to_path_buf(), 0));

    while let Some((dir, depth)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if depth > MAX_SCAN_DEPTH {
            continue;
        }

        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };

        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            visited += 1;
            if visited > MAX_ENTRIES_PER_DIR {
                return Some(total);
            }

            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }

            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if is_skippable_windows_attrs(&meta) {
                continue;
            }

            if ft.is_file() {
                total = total.saturating_add(meta.len());
            } else if ft.is_dir() && depth < MAX_SCAN_DEPTH {
                stack.push((entry.path(), depth + 1));
            }
        }
    }

    Some(total)
}

/// Indique si un `InstalledItem` nécessite une mesure réelle sur disque.
pub fn needs_disk_measurement(item: &InstalledItem) -> bool {
    if matches!(
        item.size_source,
        SizeSource::DiskExact | SizeSource::SteamManifest
    ) {
        return false;
    }
    item.install_location
        .as_deref()
        .is_some_and(is_safe_scannable_dir)
}

#[derive(Debug, Clone)]
pub struct SizeTarget {
    pub id: String,
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct MeasuredSize {
    pub id: String,
    pub path: String,
    pub size_bytes: u64,
}

/// Mesure en parallèle (pool borné de 4 threads) une liste de cibles et invoque `on_progress`
/// au fur et à mesure de l'avancement.
pub fn measure_targets_parallel<F>(
    targets: Vec<SizeTarget>,
    cancel: Arc<AtomicBool>,
    on_progress: F,
) where
    F: Fn(Option<MeasuredSize>, usize, usize) + Send + Sync,
{
    let total = targets.len();
    if total == 0 {
        return;
    }

    let queue = Mutex::new(VecDeque::from(targets));
    let completed = AtomicUsize::new(0);
    let worker_count = WORKER_COUNT.min(total);

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let queue_ref = &queue;
            let completed_ref = &completed;
            let cancel_ref = &cancel;
            let on_progress_ref = &on_progress;

            scope.spawn(move || {
                loop {
                    if cancel_ref.load(Ordering::Relaxed) {
                        break;
                    }

                    let next = {
                        let Ok(mut guard) = queue_ref.lock() else {
                            break;
                        };
                        guard.pop_front()
                    };

                    let Some(target) = next else {
                        break;
                    };

                    let measured = compute_dir_size_bytes(Path::new(&target.path), cancel_ref)
                        .filter(|&bytes| bytes > 0)
                        .map(|size_bytes| MeasuredSize {
                            id: target.id,
                            path: target.path,
                            size_bytes,
                        });

                    if cancel_ref.load(Ordering::Relaxed) {
                        break;
                    }

                    let done_now = completed_ref.fetch_add(1, Ordering::Relaxed) + 1;
                    on_progress_ref(measured, done_now, total);
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn rejects_dangerous_or_generic_directories() {
        assert!(!is_safe_scannable_dir("C:\\"));
        assert!(!is_safe_scannable_dir("D:"));
        assert!(!is_safe_scannable_dir("C:\\Windows"));
        assert!(!is_safe_scannable_dir("C:\\Windows\\System32"));
        assert!(!is_safe_scannable_dir("C:\\Program Files"));
        assert!(!is_safe_scannable_dir("C:\\Program Files (x86)"));
        assert!(!is_safe_scannable_dir("C:\\ProgramData"));
        assert!(!is_safe_scannable_dir("C:\\Users\\Alice"));
        assert!(!is_safe_scannable_dir("C:\\Users\\Alice\\AppData\\Local"));
        assert!(!is_safe_scannable_dir(
            "C:\\Users\\Alice\\AppData\\Local\\Programs"
        ));
        assert!(!is_safe_scannable_dir("\\\\fileserver\\share\\app"));

        assert!(is_safe_scannable_dir("C:\\Program Files\\7-Zip"));
        assert!(is_safe_scannable_dir("D:\\Games\\Cyberpunk 2077"));
        assert!(is_safe_scannable_dir(
            "C:\\Users\\Alice\\AppData\\Local\\Programs\\VS Code"
        ));
    }

    #[test]
    fn computes_real_directory_size_recursively() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("mokuro_size_test_{nanos}"));
        let nested = root.join("sub").join("deep");
        fs::create_dir_all(&nested).unwrap();

        fs::write(root.join("a.bin"), vec![0u8; 1024]).unwrap();
        fs::write(nested.join("b.bin"), vec![1u8; 2048]).unwrap();

        let cancel = AtomicBool::new(false);
        let size = compute_dir_size_bytes(&root, &cancel);
        assert_eq!(size, Some(3072));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn aborts_measurement_when_cancelled() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("mokuro_cancel_test_{nanos}"));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.bin"), vec![0u8; 512]).unwrap();

        let cancel = AtomicBool::new(true);
        assert_eq!(compute_dir_size_bytes(&root, &cancel), None);

        let _ = fs::remove_dir_all(&root);
    }
}
