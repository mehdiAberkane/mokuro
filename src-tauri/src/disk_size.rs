use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::fs_guard::{
    allocated_file_size_bytes, is_safe_scannable_dir, should_skip_entry_metadata,
};
use crate::models::{DriveVolumeInfo, InstalledItem, SizeSource};

/// Profondeur maximale de parcours d'un répertoire d'installation.
const MAX_SCAN_DEPTH: usize = 32;
/// Plafond d'entrées parcourues par dossier pour garantir une terminaison rapide.
const MAX_ENTRIES_PER_DIR: usize = 250_000;
/// Temps maximal accordé à la mesure d'un seul répertoire.
const MAX_DURATION_PER_DIR: Duration = Duration::from_secs(15);
/// Nombre maximal de threads workers pour le calcul disque parallèle (concurrence I/O bornée).
const WORKER_COUNT: usize = 4;

/// Calcule la taille réelle allouée sur disque (en octets) d'un répertoire :
/// - vérifié par `fs_guard::is_safe_scannable_dir` (rejet racines / dossiers système) ;
/// - ne suit jamais les liens symboliques ni les Reparse Points NTFS (anti-boucle) ;
/// - lit uniquement les métadonnées sans ouvrir les fichiers (zéro rappel OneDrive/iCloud) ;
/// - utilise `GetCompressedFileSizeW` pour les fichiers compressés NTFS / sparse ;
/// - borné en profondeur, nombre d'entrées, durée et annulable proprement.
pub fn compute_dir_size_bytes(root: &Path, cancel: &AtomicBool) -> Option<u64> {
    let root_str = root.to_str()?;
    if !is_safe_scannable_dir(root_str) {
        return None;
    }

    let root_meta = fs::symlink_metadata(root).ok()?;
    if !root_meta.is_dir() || should_skip_entry_metadata(&root_meta) {
        return None;
    }

    let started = Instant::now();
    let mut total: u64 = 0;
    let mut visited: usize = 0;
    let mut stack: Vec<(PathBuf, usize)> = Vec::with_capacity(64);
    stack.push((root.to_path_buf(), 0));

    while let Some((dir, depth)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if depth > MAX_SCAN_DEPTH || started.elapsed() > MAX_DURATION_PER_DIR {
            break;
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
            if should_skip_entry_metadata(&meta) {
                continue;
            }

            let entry_path = entry.path();
            if ft.is_file() {
                total = total.saturating_add(allocated_file_size_bytes(&entry_path, &meta));
            } else if ft.is_dir() && depth < MAX_SCAN_DEPTH {
                stack.push((entry_path, depth + 1));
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

/// Interroge l'API Win32 (`GetLogicalDrives` + `GetDriveTypeW` + `GetDiskFreeSpaceExW`)
/// pour retourner la capacité totale et l'espace libre exacts des lecteurs locaux (fixes et amovibles).
#[cfg(windows)]
pub fn collect_local_drive_volumes() -> Vec<DriveVolumeInfo> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
    };

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;

    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();

    for bit in 0..26u8 {
        if (mask & (1u32 << bit)) == 0 {
            continue;
        }
        let letter = (b'A' + bit) as char;
        let root_utf16: Vec<u16> = format!("{letter}:\\\0").encode_utf16().collect();
        let drive_type = unsafe { GetDriveTypeW(root_utf16.as_ptr()) };
        if drive_type != DRIVE_FIXED && drive_type != DRIVE_REMOVABLE {
            continue;
        }

        let mut free_available: u64 = 0;
        let mut total_bytes: u64 = 0;
        let mut total_free: u64 = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                root_utf16.as_ptr(),
                &mut free_available,
                &mut total_bytes,
                &mut total_free,
            )
        };
        if ok == 0 || total_bytes == 0 {
            continue;
        }

        let free_bytes = free_available.min(total_bytes);
        let used_bytes = total_bytes.saturating_sub(free_bytes);

        drives.push(DriveVolumeInfo {
            drive: format!("{letter}:"),
            total_bytes,
            free_bytes,
            used_bytes,
        });
    }

    drives
}

#[cfg(not(windows))]
pub fn collect_local_drive_volumes() -> Vec<DriveVolumeInfo> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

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

    #[cfg(windows)]
    #[test]
    fn collects_real_local_drive_volumes_including_system_drive() {
        let volumes = collect_local_drive_volumes();
        assert!(!volumes.is_empty());
        for vol in &volumes {
            assert!(vol.total_bytes > 0);
            assert_eq!(vol.used_bytes + vol.free_bytes, vol.total_bytes);
            assert!(vol.drive.ends_with(':'));
        }
    }
}
