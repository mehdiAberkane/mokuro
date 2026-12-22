use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::fs_guard::{
    allocated_file_size_bytes, hard_link_id, is_safe_scannable_dir, prompts_for_access,
    should_skip_entry_metadata,
};
use crate::models::{DriveVolumeInfo, InstalledItem, SizeSource};

/// Profondeur maximale de parcours d'un répertoire d'installation.
const MAX_SCAN_DEPTH: usize = 32;
/// Plafond d'entrées parcourues par dossier pour garantir une terminaison rapide.
const MAX_ENTRIES_PER_DIR: usize = 250_000;
/// Temps maximal accordé à la mesure d'un seul répertoire.
const MAX_DURATION_PER_DIR: Duration = Duration::from_secs(15);
/// Nombre de threads workers par défaut pour le calcul disque parallèle (concurrence I/O bornée).
const DEFAULT_WORKER_COUNT: usize = 4;
/// Bornes du réglage `MOKURO_SIZE_WORKERS`.
const MAX_WORKER_COUNT: usize = 16;
/// Variable d'environnement permettant d'ajuster le nombre de workers (ex. 1-2 sur disque dur,
/// 8 sur SSD NVMe) le temps de mesurer, avant de choisir une valeur par type de disque.
pub const WORKER_COUNT_ENV: &str = "MOKURO_SIZE_WORKERS";

/// Lit le nombre de workers demandé ; valeur absente, invalide ou nulle → défaut, bornée à 16.
pub fn worker_count_from(raw: Option<&str>) -> usize {
    raw.and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
        .map_or(DEFAULT_WORKER_COUNT, |n| n.min(MAX_WORKER_COUNT))
}

fn configured_worker_count() -> usize {
    worker_count_from(std::env::var(WORKER_COUNT_ENV).ok().as_deref())
}

/// Plafonds appliqués à une mesure. `None` = pas de plafond (mesure complète demandée
/// explicitement par l'utilisateur ; la profondeur reste toujours bornée).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeasureLimits {
    pub max_entries: Option<usize>,
    pub max_duration: Option<Duration>,
}

impl MeasureLimits {
    /// Plafonds du scan d'inventaire : terminaison rapide garantie.
    pub const SCAN: Self = Self {
        max_entries: Some(MAX_ENTRIES_PER_DIR),
        max_duration: Some(MAX_DURATION_PER_DIR),
    };
    /// Mesure complète d'un seul élément, à la demande (seule la profondeur reste bornée).
    pub const UNBOUNDED: Self = Self {
        max_entries: None,
        max_duration: None,
    };
}

/// Résultat d'une mesure de dossier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirSizeOutcome {
    /// Tout le dossier a été parcouru.
    Exact(u64),
    /// Parcours interrompu par un plafond (délai, entrées ou profondeur) ou, sur macOS, dossier
    /// illisible : la valeur est un minimum.
    Partial(u64),
    /// Dossier refusé, introuvable, illisible, ou mesure annulée.
    Failed,
}

impl DirSizeOutcome {
    /// Taille et provenance à afficher, `None` si la mesure a échoué.
    pub fn as_size(self) -> Option<(u64, SizeSource)> {
        match self {
            Self::Exact(bytes) => Some((bytes, SizeSource::DiskExact)),
            Self::Partial(bytes) => Some((bytes, SizeSource::DiskPartial)),
            Self::Failed => None,
        }
    }
}

/// Calcule la taille réelle allouée sur disque (en octets) d'un répertoire :
/// - vérifié par `fs_guard::is_safe_scannable_dir` (rejet racines / dossiers système) ;
/// - ne suit jamais les liens symboliques ni les Reparse Points NTFS (anti-boucle) ;
/// - lit uniquement les métadonnées sans ouvrir les fichiers (zéro rappel OneDrive/iCloud) ;
/// - utilise `GetCompressedFileSizeW` pour les fichiers compressés NTFS / sparse, et les blocs
///   alloués hors Windows (un fichier à plusieurs liens durs n'y est compté qu'une fois) ;
/// - borné en profondeur (toujours), en nombre d'entrées et en durée (selon `limits`), annulable.
///
/// Un parcours interrompu par un plafond rend `Partial` : le total n'est qu'un minimum.
pub fn measure_dir_size(root: &Path, cancel: &AtomicBool, limits: MeasureLimits) -> DirSizeOutcome {
    let Some(root_str) = root.to_str() else {
        return DirSizeOutcome::Failed;
    };
    if !is_safe_scannable_dir(root_str) {
        return DirSizeOutcome::Failed;
    }

    let Ok(root_meta) = fs::symlink_metadata(root) else {
        return DirSizeOutcome::Failed;
    };
    if !root_meta.is_dir() || should_skip_entry_metadata(&root_meta) {
        return DirSizeOutcome::Failed;
    }
    if fs::read_dir(root).is_err() {
        return DirSizeOutcome::Failed;
    }

    let started = Instant::now();
    let mut total: u64 = 0;
    let mut visited: usize = 0;
    let mut truncated = false;
    let mut seen_hard_links: HashSet<(u64, u64)> = HashSet::new();
    let mut stack: Vec<(PathBuf, usize)> = Vec::with_capacity(64);
    stack.push((root.to_path_buf(), 0));

    'walk: while let Some((dir, depth)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return DirSizeOutcome::Failed;
        }
        if limits
            .max_duration
            .is_some_and(|max| started.elapsed() > max)
        {
            truncated = true;
            break;
        }

        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                // macOS : un dossier refusé manque au total, qui n'est plus qu'un minimum (MOK-55).
                truncated |= cfg!(target_os = "macos") && e.kind() == ErrorKind::PermissionDenied;
                continue;
            }
        };

        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return DirSizeOutcome::Failed;
            }
            visited += 1;
            if limits.max_entries.is_some_and(|max| visited > max) {
                truncated = true;
                break 'walk;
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
                if hard_link_id(&meta).is_some_and(|id| !seen_hard_links.insert(id)) {
                    continue;
                }
                total = total.saturating_add(allocated_file_size_bytes(&entry_path, &meta));
            } else if ft.is_dir() {
                if prompts_for_access(&entry_path) {
                    truncated = true;
                } else if depth < MAX_SCAN_DEPTH {
                    stack.push((entry_path, depth + 1));
                } else {
                    // Sous-dossier au-delà de la profondeur maximale : non compté.
                    truncated = true;
                }
            }
        }
    }

    if truncated {
        DirSizeOutcome::Partial(total)
    } else {
        DirSizeOutcome::Exact(total)
    }
}

/// Variante historique utilisée par l'empreinte disque : total exact ou partiel, `None` en cas d'échec.
pub fn compute_dir_size_bytes(root: &Path, cancel: &AtomicBool) -> Option<u64> {
    match measure_dir_size(root, cancel, MeasureLimits::SCAN) {
        DirSizeOutcome::Exact(bytes) | DirSizeOutcome::Partial(bytes) => Some(bytes),
        DirSizeOutcome::Failed => None,
    }
}

/// Indique si un `InstalledItem` nécessite une mesure réelle sur disque.
///
/// Une mesure partielle venue du cache n'est pas refaite à chaque scan (elle coûterait de nouveau
/// le délai maximal) : l'utilisateur peut demander une mesure complète depuis la fiche.
pub fn needs_disk_measurement(item: &InstalledItem) -> bool {
    if matches!(
        item.size_source,
        SizeSource::DiskExact | SizeSource::DiskPartial | SizeSource::SteamManifest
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

/// Clé de déduplication d'un dossier : séparateurs finaux retirés, insensible à la casse
/// sous Windows seulement.
fn target_key(path: &str) -> String {
    let trimmed = path.trim().trim_end_matches(['\\', '/']);
    let trimmed = if trimmed.is_empty() {
        path.trim()
    } else {
        trimmed
    };
    if cfg!(windows) {
        trimmed.to_ascii_lowercase()
    } else {
        trimmed.to_string()
    }
}

/// Regroupe les cibles qui pointent vers le même dossier : chaque dossier n'est parcouru
/// qu'une fois. Rend les cibles uniques (dans l'ordre de première apparition) et, pour l'id
/// de chaque cible retenue, les autres éléments qui partagent son dossier.
pub fn dedupe_size_targets(
    targets: Vec<SizeTarget>,
) -> (Vec<SizeTarget>, HashMap<String, Vec<String>>) {
    let mut unique: Vec<SizeTarget> = Vec::with_capacity(targets.len());
    let mut first_id_by_key: HashMap<String, String> = HashMap::new();
    let mut sharing: HashMap<String, Vec<String>> = HashMap::new();
    for target in targets {
        let key = target_key(&target.path);
        if let Some(first_id) = first_id_by_key.get(&key) {
            if *first_id != target.id {
                sharing.entry(first_id.clone()).or_default().push(target.id);
            }
        } else {
            first_id_by_key.insert(key, target.id.clone());
            unique.push(target);
        }
    }
    (unique, sharing)
}

/// Reporte une mesure sur tous les éléments qui partagent le dossier mesuré.
pub fn fan_out_measurement(
    measured: MeasuredSize,
    sharing: &HashMap<String, Vec<String>>,
) -> Vec<MeasuredSize> {
    let mut all = Vec::with_capacity(1);
    if let Some(others) = sharing.get(&measured.id) {
        for id in others {
            all.push(MeasuredSize {
                id: id.clone(),
                ..measured.clone()
            });
        }
    }
    all.insert(0, measured);
    all
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasuredSize {
    pub id: String,
    pub path: String,
    pub size_bytes: u64,
    pub size_source: SizeSource,
}

/// Mesure en parallèle (pool borné de 4 threads) une liste de cibles et invoque `on_progress`
/// au fur et à mesure de l'avancement. Une taille nulle est une vraie mesure (dossier vide) ;
/// seule une mesure en échec donne `None`.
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
    let worker_count = configured_worker_count().min(total);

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

                    let measured =
                        measure_dir_size(Path::new(&target.path), cancel_ref, MeasureLimits::SCAN)
                            .as_size()
                            .map(|(size_bytes, size_source)| MeasuredSize {
                                id: target.id,
                                path: target.path,
                                size_bytes,
                                size_source,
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

/// Volumes locaux visibles dans le Finder. `sysinfo` écarte déjà les volumes cachés
/// (`nobrowse` : Preboot, VM, Data…) et réseau, et compte l'espace purgeable comme libre.
#[cfg(target_os = "macos")]
pub fn collect_local_drive_volumes() -> Vec<DriveVolumeInfo> {
    use sysinfo::{DiskRefreshKind, Disks};

    let Ok(disks) =
        Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_storage())
    else {
        return Vec::new();
    };
    let mut drives: Vec<DriveVolumeInfo> = disks
        .iter()
        .filter(|disk| disk.total_space() > 0)
        .filter_map(|disk| {
            let mount_point = disk.mount_point().to_str()?;
            let file_system = disk.file_system().to_str().unwrap_or_default();
            if !is_listed_mac_volume(mount_point, file_system, disk.is_read_only()) {
                return None;
            }
            let total_bytes = disk.total_space();
            let free_bytes = disk.available_space().min(total_bytes);
            Some(DriveVolumeInfo {
                drive: mount_point.to_string(),
                total_bytes,
                free_bytes,
                used_bytes: total_bytes - free_bytes,
            })
        })
        .collect();
    // « / » passe devant « /Volumes/… » : le disque de démarrage est toujours le premier.
    drives.sort_by(|a, b| a.drive.cmp(&b.drive));
    drives
}

/// Garde le disque de démarrage et les volumes montés dans `/Volumes`. Un volume Apple en
/// lecture seule est une image disque d'installation (`.dmg`), pas un disque ; un disque NTFS,
/// que macOS monte aussi en lecture seule, reste affiché.
#[cfg(target_os = "macos")]
fn is_listed_mac_volume(mount_point: &str, file_system: &str, read_only: bool) -> bool {
    if mount_point == "/" {
        return true;
    }
    mount_point.starts_with("/Volumes/") && !(read_only && matches!(file_system, "apfs" | "hfs"))
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn collect_local_drive_volumes() -> Vec<DriveVolumeInfo> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    /// Place occupée par un petit fichier de test : blocs entiers de 4 Kio hors Windows.
    fn on_disk(len: u64) -> u64 {
        if cfg!(windows) {
            len
        } else {
            len.next_multiple_of(4096)
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn lists_only_the_volumes_a_user_sees_as_disks() {
        assert!(is_listed_mac_volume("/", "apfs", true));
        assert!(is_listed_mac_volume("/Volumes/Externe", "apfs", false));
        assert!(is_listed_mac_volume("/Volumes/Cle", "exfat", false));
        assert!(is_listed_mac_volume("/Volumes/Windows", "ntfs", true));
        assert!(!is_listed_mac_volume("/Volumes/Installeur", "hfs", true));
        assert!(!is_listed_mac_volume("/System/Volumes/Data", "apfs", false));
        assert!(!is_listed_mac_volume(
            "/private/var/run/image",
            "apfs",
            true
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn startup_volume_comes_first_with_coherent_capacity() {
        let drives = collect_local_drive_volumes();
        let startup = drives.first().expect("volume de démarrage");
        assert_eq!(startup.drive, "/");
        assert!(startup.free_bytes > 0);
        assert_eq!(startup.used_bytes + startup.free_bytes, startup.total_bytes);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn unreadable_subfolder_makes_the_size_partial() {
        use std::os::unix::fs::PermissionsExt;
        let root = unique_root("unreadable");
        fs::write(root.join("a.bin"), vec![1u8; 8192]).unwrap();
        let locked = root.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let outcome = measure_dir_size(&root, &AtomicBool::new(false), MeasureLimits::SCAN);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(outcome, DirSizeOutcome::Partial(8192));
    }

    #[cfg(not(windows))]
    #[test]
    fn counts_hard_linked_content_once() {
        let root = unique_root("hard_links");
        fs::write(root.join("a.bin"), vec![1u8; 8192]).unwrap();
        fs::hard_link(root.join("a.bin"), root.join("b.bin")).unwrap();
        let outcome = measure_dir_size(&root, &AtomicBool::new(false), MeasureLimits::SCAN);
        let _ = fs::remove_dir_all(&root);
        assert_eq!(outcome, DirSizeOutcome::Exact(8192));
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
        assert_eq!(size, Some(on_disk(1024) + on_disk(2048)));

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

    fn unique_root(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("mokuro_{prefix}_{nanos}"));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn reports_exact_partial_and_failed_outcomes() {
        let root = unique_root("outcomes");
        fs::write(root.join("a.bin"), vec![0u8; 1024]).unwrap();
        fs::write(root.join("b.bin"), vec![0u8; 1024]).unwrap();
        let cancel = AtomicBool::new(false);

        // Parcours complet : exact.
        assert_eq!(
            measure_dir_size(&root, &cancel, MeasureLimits::SCAN),
            DirSizeOutcome::Exact(2 * on_disk(1024))
        );

        // Plafond d'entrées atteint : partiel, jamais exact.
        let capped = MeasureLimits {
            max_entries: Some(1),
            max_duration: None,
        };
        let outcome = measure_dir_size(&root, &cancel, capped);
        assert!(matches!(outcome, DirSizeOutcome::Partial(bytes) if bytes <= on_disk(1024)));
        assert_eq!(
            outcome.as_size().map(|(_, source)| source),
            Some(SizeSource::DiskPartial)
        );

        // Délai dépassé dès le départ : partiel.
        let no_time = MeasureLimits {
            max_entries: None,
            max_duration: Some(Duration::ZERO),
        };
        std::thread::sleep(Duration::from_millis(2));
        assert!(matches!(
            measure_dir_size(&root, &cancel, no_time),
            DirSizeOutcome::Partial(_)
        ));

        // Mesure complète à la demande : exacte.
        assert_eq!(
            measure_dir_size(&root, &cancel, MeasureLimits::UNBOUNDED),
            DirSizeOutcome::Exact(2 * on_disk(1024))
        );

        // Dossier introuvable : échec.
        assert_eq!(
            measure_dir_size(&root.join("absent"), &cancel, MeasureLimits::SCAN),
            DirSizeOutcome::Failed
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_directory_is_an_exact_zero_measurement() {
        let root = unique_root("empty");
        let results = Mutex::new(Vec::new());
        measure_targets_parallel(
            vec![SizeTarget {
                id: "empty".to_string(),
                path: root.to_str().unwrap().to_string(),
            }],
            Arc::new(AtomicBool::new(false)),
            |measured, _, _| results.lock().unwrap().push(measured),
        );
        let results = results.into_inner().unwrap();
        assert_eq!(results.len(), 1);
        let measured = results[0]
            .clone()
            .expect("un dossier vide est une mesure valide");
        assert_eq!(measured.size_bytes, 0);
        assert_eq!(measured.size_source, SizeSource::DiskExact);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deduplicates_targets_sharing_a_directory_and_fans_out_the_result() {
        let sep = std::path::MAIN_SEPARATOR;
        let shared = format!("{sep}Games{sep}Shared");
        let targets = vec![
            SizeTarget {
                id: "a".into(),
                path: shared.clone(),
            },
            SizeTarget {
                id: "b".into(),
                path: format!("{shared}{sep}"),
            },
            SizeTarget {
                id: "c".into(),
                path: format!("{sep}Games{sep}Other"),
            },
            SizeTarget {
                id: "a".into(),
                path: shared.clone(),
            },
        ];
        let (unique, sharing) = dedupe_size_targets(targets);
        let ids: Vec<&str> = unique.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["a", "c"]);
        assert_eq!(sharing.get("a"), Some(&vec!["b".to_string()]));

        let measured = MeasuredSize {
            id: "a".into(),
            path: shared.clone(),
            size_bytes: 10,
            size_source: SizeSource::DiskExact,
        };
        let fanned = fan_out_measurement(measured, &sharing);
        let fanned_ids: Vec<&str> = fanned.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(fanned_ids, ["a", "b"]);
        assert!(
            fanned
                .iter()
                .all(|m| m.size_bytes == 10 && m.path == shared)
        );
    }

    #[cfg(windows)]
    #[test]
    fn deduplicates_windows_paths_case_insensitively() {
        let (unique, sharing) = dedupe_size_targets(vec![
            SizeTarget {
                id: "a".into(),
                path: "C:\\Games\\X".into(),
            },
            SizeTarget {
                id: "b".into(),
                path: "c:\\games\\x\\".into(),
            },
        ]);
        assert_eq!(unique.len(), 1);
        assert_eq!(sharing.get("a"), Some(&vec!["b".to_string()]));
    }

    #[test]
    fn worker_count_is_configurable_and_bounded() {
        assert_eq!(worker_count_from(None), 4);
        assert_eq!(worker_count_from(Some("2")), 2);
        assert_eq!(worker_count_from(Some(" 8 ")), 8);
        assert_eq!(worker_count_from(Some("0")), 4);
        assert_eq!(worker_count_from(Some("abc")), 4);
        assert_eq!(worker_count_from(Some("999")), 16);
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
