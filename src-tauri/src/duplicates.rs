//! Recherche de fichiers strictement identiques dans des dossiers choisis par l'utilisateur (MOK-77).
//!
//! Trois passes, de la moins coûteuse à la plus coûteuse : taille exacte, empreinte du début et de
//! la fin du fichier, puis SHA-256 du contenu entier.
//!
//! Garde-fous :
//! - dossiers système, applications, bibliothèques gérées et paquets macOS (photothèque, `.app`…)
//!   jamais parcourus : y retirer une copie abîmerait l'ensemble ;
//! - ni lien symbolique, ni fichier resté dans le nuage ;
//! - l'interface n'envoie que des identifiants opaques, et au moins un exemplaire intact de chaque
//!   groupe doit rester en place, vérifié ici ;
//! - envoi vers la Corbeille uniquement.
//!
//! Deux fichiers identiques peuvent partager les mêmes blocs (clone APFS, lien physique) : ils
//! portent alors le même `storage_id`, et n'en retirer qu'un ne libère rien.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::disk_analyzer::{format_modified_date, resolve_analysis_target, strip_win_verbatim};
use crate::fs_guard::should_skip_entry_metadata;

const MAX_ROOTS: usize = 20;
const MAX_EXTENSIONS: usize = 40;
const MAX_DEPTH: usize = 32;
const MAX_FILES: usize = 500_000;
const MAX_GROUPS: usize = 300;
const SAMPLE_BYTES: usize = 4096;
const READ_BUFFER_BYTES: usize = 1024 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

/// Dossiers de premier niveau du disque, jamais parcourus.
const PROTECTED_TOP_DIRS: &[&str] = if cfg!(windows) {
    &[
        "windows",
        "windows.old",
        "program files",
        "program files (x86)",
        "programdata",
        "recovery",
        "system volume information",
        "config.msi",
        "msocache",
        "perflogs",
    ]
} else {
    &[
        "applications",
        "library",
        "system",
        "private",
        "usr",
        "bin",
        "sbin",
        "etc",
        "opt",
        "dev",
        "cores",
        "nix",
    ]
};

/// Dossiers du profil réservés aux applications.
const PROTECTED_HOME_DIRS: &[&str] = if cfg!(windows) {
    &["appdata"]
} else {
    &["library", "applications"]
};

/// Dossiers gérés par un outil, à n'importe quelle profondeur.
const MANAGED_DIR_NAMES: &[&str] = &[
    "node_modules",
    ".git",
    "steamapps",
    "windowsapps",
    "xboxgames",
    "$recycle.bin",
    ".trash",
    ".trashes",
];

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DuplicateSearchOptions {
    pub min_size_bytes: u64,
    /// Vide : toutes les extensions.
    pub extensions: Vec<String>,
    pub include_hidden: bool,
}

impl DuplicateSearchOptions {
    /// Valide et normalise les filtres reçus de l'interface.
    pub fn normalized(self) -> Result<Self, String> {
        if self.extensions.len() > MAX_EXTENSIONS {
            return Err(format!("{MAX_EXTENSIONS} extensions au maximum."));
        }
        let extensions = self
            .extensions
            .iter()
            .map(|raw| {
                let ext = raw.trim().trim_start_matches('.').to_ascii_lowercase();
                let valid = (1..=16).contains(&ext.len())
                    && ext.bytes().all(|byte| byte.is_ascii_alphanumeric());
                valid
                    .then_some(ext)
                    .ok_or_else(|| "Extension de fichier invalide.".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            // Les fichiers vides sont tous identiques et n'occupent rien.
            min_size_bytes: self.min_size_bytes.max(1),
            extensions,
            include_hidden: self.include_hidden,
        })
    }

    fn accepts_extension(&self, path: &Path) -> bool {
        self.extensions.is_empty()
            || path.extension().is_some_and(|ext| {
                let ext = ext.to_string_lossy().to_ascii_lowercase();
                self.extensions.contains(&ext)
            })
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateFile {
    pub id: String,
    pub name: String,
    pub path: String,
    /// Au sein d'un groupe, deux fichiers de même valeur partagent leurs blocs sur le disque.
    pub storage_id: usize,
    pub modified_date: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub id: String,
    pub size_bytes: u64,
    /// Espace libéré si un seul exemplaire est gardé.
    pub reclaimable_bytes: u64,
    /// Du plus ancien au plus récent.
    pub files: Vec<DuplicateFile>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateReport {
    pub roots: Vec<String>,
    pub groups: Vec<DuplicateGroup>,
    /// Nombre total de groupes trouvés, y compris ceux au-delà de la limite d'affichage.
    pub total_groups: usize,
    pub scanned_files: usize,
    pub skipped_count: usize,
    pub truncated: bool,
    pub cancelled: bool,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchPhase {
    Listing,
    Comparing,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateProgress {
    pub phase: SearchPhase,
    pub scanned_files: usize,
    pub done_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashFailure {
    pub file_id: String,
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashDuplicatesReport {
    pub trashed_ids: Vec<String>,
    pub failures: Vec<TrashFailure>,
}

/// Composants d'un chemin en minuscules, sans lecteur ni racine.
fn lower_components(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect()
}

fn home_components() -> Vec<String> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .map(|home| lower_components(&fs::canonicalize(&home).unwrap_or(home)))
        .unwrap_or_default()
}

/// Vrai si ce dossier précis (et non un de ses parents) est exclu de la recherche.
fn is_protected_dir(dir: &[String], home: &[String]) -> bool {
    let Some(name) = dir.last().map(String::as_str) else {
        return false;
    };
    let extension = Path::new(name).extension().and_then(|ext| ext.to_str());
    (dir.len() == 1 && PROTECTED_TOP_DIRS.contains(&name))
        || (!home.is_empty()
            && dir.len() == home.len() + 1
            && dir.starts_with(home)
            && PROTECTED_HOME_DIRS.contains(&name))
        || MANAGED_DIR_NAMES.contains(&name)
        || extension.is_some_and(|ext| crate::fs_guard::PACKAGE_EXTENSIONS.contains(&ext))
}

/// iCloud Drive et les autres espaces synchronisés vivent dans `~/Library`, mais contiennent bien
/// des documents de l'utilisateur.
fn is_synced_documents(dir: &[String], home: &[String]) -> bool {
    cfg!(target_os = "macos")
        && dir.strip_prefix(home).is_some_and(|rest| {
            matches!(rest, [library, space, ..]
                if library == "library" && (space == "mobile documents" || space == "cloudstorage"))
        })
}

fn is_allowed_root(root: &[String], home: &[String]) -> bool {
    let first = if is_synced_documents(root, home) {
        home.len() + 2
    } else {
        1
    };
    (first..=root.len()).all(|len| !is_protected_dir(&root[..len], home))
}

fn is_network_path(path: &Path) -> bool {
    matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    )
}

/// Valide les dossiers demandés et retire ceux déjà contenus dans un autre.
pub fn resolve_roots(targets: &[String]) -> Result<Vec<PathBuf>, String> {
    if targets.is_empty() {
        return Err("Choisissez au moins un dossier.".to_string());
    }
    if targets.len() > MAX_ROOTS {
        return Err(format!("{MAX_ROOTS} dossiers au maximum."));
    }
    let home = home_components();
    let mut roots = Vec::with_capacity(targets.len());
    for target in targets {
        let root = resolve_analysis_target(target)?;
        if is_network_path(&root) {
            // Un partage réseau n'a pas de Corbeille.
            return Err("Les dossiers réseau ne sont pas pris en charge.".to_string());
        }
        if !is_allowed_root(&lower_components(&root), &home) {
            return Err(format!(
                "Dossier réservé au système ou aux applications, non analysé : {}",
                strip_win_verbatim(&root)
            ));
        }
        roots.push(root);
    }
    Ok(without_nested(roots))
}

fn without_nested(mut roots: Vec<PathBuf>) -> Vec<PathBuf> {
    // Un parent est toujours trié avant ses sous-dossiers.
    roots.sort();
    let mut kept: Vec<PathBuf> = Vec::new();
    for root in roots {
        if !kept.iter().any(|parent| root.starts_with(parent)) {
            kept.push(root);
        }
    }
    kept
}

#[cfg(windows)]
fn has_hidden_attribute(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
    meta.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0
}

#[cfg(target_os = "macos")]
fn has_hidden_attribute(meta: &fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const UF_HIDDEN: u32 = 0x8000;
    meta.st_flags() & UF_HIDDEN != 0
}

#[cfg(not(any(windows, target_os = "macos")))]
fn has_hidden_attribute(_meta: &fs::Metadata) -> bool {
    false
}

#[derive(Debug, Clone)]
struct Candidate {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
    modified_date: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum StorageKey {
    /// Volume et numéro du fichier : commun à tous ses liens physiques.
    File(u64, u64),
    /// Volume et famille de clones APFS ; elle change dès que le contenu diverge.
    #[cfg(target_os = "macos")]
    Clone(u64, u64),
}

#[cfg(target_os = "macos")]
fn clone_family(file: &File) -> Option<u64> {
    use std::ffi::{c_int, c_ulong, c_void};
    use std::os::fd::AsRawFd;

    // <sys/attr.h>
    const ATTR_BIT_MAP_COUNT: u16 = 5;
    const ATTR_CMNEXT_CLONEID: u32 = 0x0000_0100;
    const FSOPT_ATTR_CMN_EXTENDED: c_ulong = 0x0000_0020;

    #[repr(C)]
    struct AttrList {
        bitmap_count: u16,
        reserved: u16,
        common: u32,
        volume: u32,
        dir: u32,
        file: u32,
        fork: u32,
    }
    #[repr(C, packed(4))]
    struct Answer {
        length: u32,
        clone_id: u64,
    }
    unsafe extern "C" {
        fn fgetattrlist(
            fd: c_int,
            attributes: *mut c_void,
            buffer: *mut c_void,
            size: usize,
            options: c_ulong,
        ) -> c_int;
    }

    let mut request = AttrList {
        bitmap_count: ATTR_BIT_MAP_COUNT,
        reserved: 0,
        common: 0,
        volume: 0,
        dir: 0,
        file: 0,
        fork: ATTR_CMNEXT_CLONEID,
    };
    let mut answer = Answer {
        length: 0,
        clone_id: 0,
    };
    let expected = std::mem::size_of::<Answer>();
    // SAFETY : descripteur ouvert, structures conformes à <sys/attr.h>, taille du tampon exacte.
    let code = unsafe {
        fgetattrlist(
            file.as_raw_fd(),
            (&raw mut request).cast(),
            (&raw mut answer).cast(),
            expected,
            FSOPT_ATTR_CMN_EXTENDED,
        )
    };
    let clone_id = answer.clone_id;
    (code == 0 && answer.length as usize == expected && clone_id != 0).then_some(clone_id)
}

#[cfg(unix)]
fn storage_key(file: &File) -> Option<StorageKey> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata().ok()?;
    #[cfg(target_os = "macos")]
    if let Some(family) = clone_family(file) {
        return Some(StorageKey::Clone(meta.dev(), family));
    }
    Some(StorageKey::File(meta.dev(), meta.ino()))
}

#[cfg(windows)]
fn storage_key(file: &File) -> Option<StorageKey> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY : handle ouvert pour la durée de l'appel et structure de sortie valide.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    (ok != 0).then(|| {
        StorageKey::File(
            u64::from(info.dwVolumeSerialNumber),
            (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        )
    })
}

type Fingerprint = [u8; 32];

/// Empreinte des premiers et des derniers 4 Ko.
fn sample_fingerprint(file: &mut File, size: u64) -> std::io::Result<Fingerprint> {
    let mut hasher = Sha256::new();
    let mut buffer = Vec::with_capacity(SAMPLE_BYTES);
    file.by_ref()
        .take(SAMPLE_BYTES as u64)
        .read_to_end(&mut buffer)?;
    hasher.update(&buffer);
    if size > SAMPLE_BYTES as u64 {
        buffer.clear();
        file.seek(SeekFrom::Start(size - SAMPLE_BYTES as u64))?;
        file.by_ref()
            .take(SAMPLE_BYTES as u64)
            .read_to_end(&mut buffer)?;
        hasher.update(&buffer);
    }
    Ok(hasher.finalize().into())
}

struct Search<'a> {
    options: &'a DuplicateSearchOptions,
    cancel: &'a AtomicBool,
    on_progress: &'a dyn Fn(DuplicateProgress),
    last_progress: Instant,
    scanned_files: usize,
    skipped: usize,
    truncated: bool,
    done_bytes: u64,
    total_bytes: u64,
}

impl Search<'_> {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn report_progress(&mut self, phase: SearchPhase) {
        if self.last_progress.elapsed() >= PROGRESS_INTERVAL {
            self.last_progress = Instant::now();
            (self.on_progress)(DuplicateProgress {
                phase,
                scanned_files: self.scanned_files,
                done_bytes: self.done_bytes,
                total_bytes: self.total_bytes,
            });
        }
    }

    fn list_files(&mut self, roots: &[PathBuf], home: &[String]) -> Vec<Candidate> {
        let mut found = Vec::new();
        let mut pending: Vec<(PathBuf, usize)> =
            roots.iter().map(|root| (root.clone(), 0)).collect();
        while let Some((dir, depth)) = pending.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                self.skipped += 1;
                continue;
            };
            for entry in entries.flatten() {
                if self.cancelled() {
                    return found;
                }
                if self.scanned_files >= MAX_FILES {
                    self.truncated = true;
                    return found;
                }
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    self.skipped += 1;
                    continue;
                };
                if should_skip_entry_metadata(&meta) {
                    self.skipped += 1;
                    continue;
                }
                let hidden = entry.file_name().to_string_lossy().starts_with('.')
                    || has_hidden_attribute(&meta);
                if hidden && !self.options.include_hidden {
                    continue;
                }
                if meta.is_dir() {
                    let components = lower_components(&path);
                    let is_volumes = cfg!(target_os = "macos") && components == ["volumes"];
                    if depth >= MAX_DEPTH
                        || is_volumes
                        || is_protected_dir(&components, home)
                        || crate::fs_guard::is_macos_package_dir(&path)
                    {
                        self.skipped += 1;
                    } else {
                        pending.push((path, depth + 1));
                    }
                } else if meta.is_file() {
                    self.scanned_files += 1;
                    self.report_progress(SearchPhase::Listing);
                    if meta.len() >= self.options.min_size_bytes
                        && self.options.accepts_extension(&path)
                    {
                        found.push(Candidate {
                            size: meta.len(),
                            modified: meta.modified().ok(),
                            modified_date: format_modified_date(&meta),
                            path,
                        });
                    }
                }
            }
        }
        found
    }

    /// SHA-256 du fichier entier ; `None` s'il est illisible, a changé, ou si la recherche s'arrête.
    fn full_hash(&mut self, candidate: &Candidate, buffer: &mut [u8]) -> Option<Fingerprint> {
        let mut file = File::open(&candidate.path).ok()?;
        let mut hasher = Sha256::new();
        let mut read_total = 0u64;
        loop {
            if self.cancelled() {
                return None;
            }
            let read = match file.read(buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return None,
            };
            hasher.update(&buffer[..read]);
            read_total += read as u64;
            self.done_bytes += read as u64;
            self.report_progress(SearchPhase::Comparing);
        }
        (read_total == candidate.size && is_unchanged(&candidate.path, candidate))
            .then(|| hasher.finalize().into())
    }
}

/// Vrai si le chemin désigne toujours le même fichier ordinaire, sans modification depuis l'analyse.
fn is_unchanged(path: &Path, seen: &Candidate) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.is_file()
            && !should_skip_entry_metadata(&meta)
            && meta.len() == seen.size
            && meta.modified().ok() == seen.modified
    })
    // Un dossier parent remplacé par un lien mènerait ailleurs.
    && fs::canonicalize(path).is_ok_and(|real| real == path)
}

fn group_by<K: std::hash::Hash + Eq, V>(entries: impl Iterator<Item = (K, V)>) -> Vec<Vec<V>> {
    let mut groups: HashMap<K, Vec<V>> = HashMap::new();
    for (key, value) in entries {
        groups.entry(key).or_default().push(value);
    }
    groups
        .into_values()
        .filter(|group| group.len() > 1)
        .collect()
}

struct IdenticalFiles {
    size: u64,
    reclaimable: u64,
    files: Vec<(Candidate, usize)>,
}

fn build_identical(mut files: Vec<(Candidate, Option<StorageKey>)>) -> IdenticalFiles {
    files.sort_by(|(a, _), (b, _)| {
        a.modified
            .cmp(&b.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    let mut ids: HashMap<StorageKey, usize> = HashMap::new();
    let mut next_id = 0;
    let files: Vec<(Candidate, usize)> = files
        .into_iter()
        .map(|(file, key)| {
            let id = key
                .and_then(|key| ids.get(&key).copied())
                .unwrap_or_else(|| {
                    let id = next_id;
                    next_id += 1;
                    if let Some(key) = key {
                        ids.insert(key, id);
                    }
                    id
                });
            (file, id)
        })
        .collect();
    let size = files.first().map_or(0, |(file, _)| file.size);
    IdenticalFiles {
        size,
        reclaimable: size.saturating_mul(next_id.saturating_sub(1) as u64),
        files,
    }
}

/// Fichiers trouvés, à enregistrer dans [`DuplicateStore`] avant d'être montrés.
pub struct SearchOutcome {
    report: DuplicateReport,
    groups: Vec<IdenticalFiles>,
}

pub fn find_duplicates(
    roots: &[PathBuf],
    options: &DuplicateSearchOptions,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(DuplicateProgress),
) -> SearchOutcome {
    let started = Instant::now();
    let mut search = Search {
        options,
        cancel,
        on_progress,
        last_progress: started,
        scanned_files: 0,
        skipped: 0,
        truncated: false,
        done_bytes: 0,
        total_bytes: 0,
    };

    let listed = search.list_files(roots, &home_components());
    let same_size = group_by(listed.into_iter().map(|file| (file.size, file)));

    let mut sampled = Vec::new();
    for candidate in same_size.into_iter().flatten() {
        if search.cancelled() {
            break;
        }
        search.report_progress(SearchPhase::Listing);
        let sample = File::open(&candidate.path).and_then(|mut file| {
            let key = storage_key(&file);
            sample_fingerprint(&mut file, candidate.size).map(|print| (print, key))
        });
        match sample {
            Ok((print, key)) => sampled.push(((candidate.size, print), (candidate, key))),
            Err(_) => search.skipped += 1,
        }
    }
    let same_sample = group_by(sampled.into_iter());

    search.total_bytes = same_sample
        .iter()
        .flatten()
        .map(|(file, _)| file.size)
        .sum();
    let mut buffer = vec![0u8; READ_BUFFER_BYTES];
    let mut groups = Vec::new();
    for likely in same_sample {
        // Des fichiers qui partagent leurs blocs ont le même contenu : une lecture suffit.
        let mut known: HashMap<StorageKey, Fingerprint> = HashMap::new();
        let mut hashed = Vec::with_capacity(likely.len());
        for (file, key) in likely {
            if search.cancelled() {
                break;
            }
            let print = match key.and_then(|key| known.get(&key).copied()) {
                Some(print) if is_unchanged(&file.path, &file) => {
                    search.done_bytes += file.size;
                    Some(print)
                }
                _ => search.full_hash(&file, &mut buffer),
            };
            match print {
                Some(print) => {
                    if let Some(key) = key {
                        known.insert(key, print);
                    }
                    hashed.push((print, (file, key)));
                }
                None => search.skipped += 1,
            }
        }
        groups.extend(
            group_by(hashed.into_iter())
                .into_iter()
                .map(build_identical),
        );
    }

    groups.sort_by(|a, b| {
        b.reclaimable
            .cmp(&a.reclaimable)
            .then_with(|| b.size.cmp(&a.size))
            .then_with(|| a.files[0].0.path.cmp(&b.files[0].0.path))
    });
    let total_groups = groups.len();
    groups.truncate(MAX_GROUPS);

    SearchOutcome {
        report: DuplicateReport {
            roots: roots.iter().map(|root| strip_win_verbatim(root)).collect(),
            groups: Vec::new(),
            total_groups,
            scanned_files: search.scanned_files,
            skipped_count: search.skipped,
            truncated: search.truncated,
            cancelled: search.cancelled(),
            duration_ms: started.elapsed().as_millis() as u64,
        },
        groups,
    }
}

#[derive(Default)]
struct StoredSearch {
    generation: u64,
    groups: Vec<Vec<(String, Candidate)>>,
}

/// Résultats de la dernière recherche : seul lien entre un identifiant et un chemin.
#[derive(Default)]
pub struct DuplicateStore(Mutex<StoredSearch>);

impl DuplicateStore {
    fn lock(&self) -> MutexGuard<'_, StoredSearch> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Enregistre la recherche et rend le rapport à afficher. Une recherche interrompue laisse
    /// les résultats précédents utilisables.
    pub fn register(&self, outcome: SearchOutcome) -> DuplicateReport {
        let SearchOutcome { mut report, groups } = outcome;
        if report.cancelled {
            return report;
        }
        let mut stored = self.lock();
        // Un identifiant d'une ancienne recherche ne doit jamais désigner un nouveau fichier.
        stored.generation += 1;
        let generation = stored.generation;
        stored.groups.clear();
        for (group_index, group) in groups.into_iter().enumerate() {
            let group_id = format!("dup-{generation}-{group_index}");
            let mut entries = Vec::with_capacity(group.files.len());
            let mut shown = Vec::with_capacity(group.files.len());
            for (file_index, (file, storage_id)) in group.files.into_iter().enumerate() {
                let id = format!("{group_id}-{file_index}");
                shown.push(DuplicateFile {
                    id: id.clone(),
                    name: file_name(&file.path),
                    path: strip_win_verbatim(&file.path),
                    storage_id,
                    modified_date: file.modified_date.clone(),
                });
                entries.push((id, file));
            }
            stored.groups.push(entries);
            report.groups.push(DuplicateGroup {
                id: group_id,
                size_bytes: group.size,
                reclaimable_bytes: group.reclaimable,
                files: shown,
            });
        }
        report
    }

    pub fn path_of(&self, file_id: &str) -> Option<PathBuf> {
        self.lock()
            .groups
            .iter()
            .flatten()
            .find(|(id, _)| id == file_id)
            .map(|(_, file)| file.path.clone())
    }

    /// Met les fichiers à la Corbeille. Le verrou est gardé jusqu'au bout : deux demandes
    /// simultanées ne peuvent pas retirer chacune la copie que l'autre comptait garder.
    pub fn trash(
        &self,
        file_ids: &[String],
        move_to_trash: impl Fn(&Path) -> Result<(), String>,
    ) -> Result<TrashDuplicatesReport, String> {
        let selected: HashSet<&str> = file_ids.iter().map(String::as_str).collect();
        if selected.is_empty() {
            return Err("Aucun fichier sélectionné.".to_string());
        }
        let mut stored = self.lock();
        let known = stored
            .groups
            .iter()
            .flatten()
            .filter(|(id, _)| selected.contains(id.as_str()))
            .count();
        if known != selected.len() {
            return Err("Fichier absent de la dernière recherche. Relancez-la.".to_string());
        }
        let is_selected = |entry: &(String, Candidate)| selected.contains(entry.0.as_str());
        if stored
            .groups
            .iter()
            .any(|g| !g.is_empty() && g.iter().all(is_selected))
        {
            return Err(
                "Au moins un exemplaire de chaque groupe doit être conservé. Rien n'a été déplacé."
                    .to_string(),
            );
        }

        let mut report = TrashDuplicatesReport::default();
        for group in &mut stored.groups {
            let kept: Vec<Candidate> = group
                .iter()
                .filter(|entry| !is_selected(entry))
                .map(|(_, file)| file.clone())
                .collect();
            group.retain(|entry| {
                if !is_selected(entry) {
                    return true;
                }
                let (id, file) = entry;
                let result = if !kept.iter().any(|kept| is_unchanged(&kept.path, kept)) {
                    Err("La copie à conserver a changé ou disparu depuis la recherche.".to_string())
                } else if is_unchanged(&file.path, file) {
                    move_to_trash(&file.path)
                } else {
                    Err("Fichier modifié ou déplacé depuis la recherche.".to_string())
                };
                match result {
                    Ok(()) => {
                        report.trashed_ids.push(id.clone());
                        false
                    }
                    Err(reason) => {
                        report.failures.push(TrashFailure {
                            file_id: id.clone(),
                            name: file_name(&file.path),
                            reason,
                        });
                        true
                    }
                }
            });
        }
        Ok(report)
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "mokuro-duplicates-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(fs::canonicalize(dir).unwrap())
        }

        fn write(&self, relative: &str, content: &[u8]) -> PathBuf {
            let path = self.0.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn options() -> DuplicateSearchOptions {
        DuplicateSearchOptions {
            min_size_bytes: 1,
            extensions: Vec::new(),
            include_hidden: false,
        }
    }

    fn search(
        store: &DuplicateStore,
        dir: &TempDir,
        opts: &DuplicateSearchOptions,
    ) -> DuplicateReport {
        let roots = [dir.0.clone()];
        store.register(find_duplicates(
            &roots,
            opts,
            &AtomicBool::new(false),
            &|_| {},
        ))
    }

    fn names(group: &DuplicateGroup) -> Vec<&str> {
        let mut names: Vec<&str> = group.files.iter().map(|f| f.name.as_str()).collect();
        names.sort_unstable();
        names
    }

    fn components(path: &str) -> Vec<String> {
        path.split('/')
            .filter(|part| !part.is_empty())
            .map(str::to_lowercase)
            .collect()
    }

    fn delete(path: &Path) -> Result<(), String> {
        fs::remove_file(path).map_err(|err| err.to_string())
    }

    #[test]
    fn groups_only_strictly_identical_files() {
        let dir = TempDir::new();
        let content = vec![7u8; 20_000];
        // Même taille, mêmes 4 premiers et derniers Ko : seul le contenu entier les distingue.
        let mut near = content.clone();
        near[10_000] = 8;
        dir.write("a.bin", &content);
        dir.write("sub/b.bin", &content);
        dir.write("near.bin", &near);
        dir.write("other.bin", &[1u8; 300]);

        let report = search(&DuplicateStore::default(), &dir, &options());
        assert_eq!(report.scanned_files, 4);
        assert_eq!(report.groups.len(), 1);
        assert_eq!(names(&report.groups[0]), ["a.bin", "b.bin"]);
        assert_eq!(report.groups[0].size_bytes, 20_000);
        assert_eq!(report.groups[0].reclaimable_bytes, 20_000);
    }

    #[test]
    fn applies_size_extension_and_hidden_filters() {
        let dir = TempDir::new();
        for name in ["a.jpg", "b.JPG", "c.txt", "d.txt", ".e.jpg"] {
            dir.write(name, &[3u8; 5_000]);
        }
        dir.write("small1.jpg", b"x");
        dir.write("small2.jpg", b"x");
        dir.write("empty1.jpg", b"");
        dir.write("empty2.jpg", b"");

        let store = DuplicateStore::default();
        let mut opts = DuplicateSearchOptions {
            min_size_bytes: 1_000,
            extensions: vec![" .JPG ".to_string()],
            include_hidden: false,
        }
        .normalized()
        .unwrap();
        let report = search(&store, &dir, &opts);
        assert_eq!(report.groups.len(), 1);
        assert_eq!(names(&report.groups[0]), ["a.jpg", "b.JPG"]);

        opts.include_hidden = true;
        let report = search(&store, &dir, &opts);
        assert_eq!(names(&report.groups[0]), [".e.jpg", "a.jpg", "b.JPG"]);
    }

    #[test]
    fn rejects_invalid_filters() {
        let with = |ext: &str| DuplicateSearchOptions {
            extensions: vec![ext.to_string()],
            ..options()
        };
        assert!(with("../x").normalized().is_err());
        assert!(with("").normalized().is_err());
        let zero = DuplicateSearchOptions {
            min_size_bytes: 0,
            ..options()
        };
        assert_eq!(zero.normalized().unwrap().min_size_bytes, 1);
    }

    #[test]
    fn never_enters_packages_or_managed_folders() {
        let dir = TempDir::new();
        dir.write("photo.jpg", &[5u8; 2_000]);
        dir.write(
            "Mes photos.photoslibrary/originals/photo.jpg",
            &[5u8; 2_000],
        );
        dir.write("projet/node_modules/photo.jpg", &[5u8; 2_000]);
        let report = search(&DuplicateStore::default(), &dir, &options());
        assert_eq!(report.scanned_files, 1);
        assert!(report.groups.is_empty());
    }

    #[test]
    fn refuses_system_and_application_roots() {
        let home = components(if cfg!(windows) {
            "users/alice"
        } else {
            "/Users/alice"
        });
        let allowed = |path: &str| is_allowed_root(&components(path), &home);
        assert!(allowed("/Users/alice"));
        assert!(allowed("/Users/alice/Downloads"));
        assert!(allowed("/Users/alice/Documents/Library"));
        assert!(!allowed("/Users/alice/Photos.photoslibrary/originals"));
        if cfg!(windows) {
            assert!(!allowed("Windows/System32"));
            assert!(!allowed("Program Files (x86)/Jeu"));
            assert!(!allowed("Users/alice/AppData/Local"));
        } else {
            assert!(!allowed("/Applications/Utilities"));
            assert!(!allowed("/Users/alice/Library/Caches"));
        }
        if cfg!(target_os = "macos") {
            assert!(allowed("/Volumes/Cle/Photos"));
            assert!(allowed(
                "/Users/alice/Library/Mobile Documents/com~apple~CloudDocs"
            ));
            assert!(!allowed("/Users/alice/Library/Mobile Documents/x/A.app"));
        }
    }

    #[test]
    fn drops_nested_roots() {
        let roots = ["/a/b", "/a", "/a", "/ab"].map(PathBuf::from).to_vec();
        assert_eq!(without_nested(roots), ["/a", "/ab"].map(PathBuf::from));
    }

    #[test]
    fn hard_links_share_their_storage() {
        let dir = TempDir::new();
        let first = dir.write("a.bin", &[9u8; 6_000]);
        fs::hard_link(&first, dir.0.join("b.bin")).unwrap();
        let store = DuplicateStore::default();
        let report = search(&store, &dir, &options());
        assert_eq!(report.groups[0].files.len(), 2);
        assert_eq!(report.groups[0].reclaimable_bytes, 0);

        dir.write("c.bin", &[9u8; 6_000]);
        let report = search(&store, &dir, &options());
        assert_eq!(report.groups[0].files.len(), 3);
        assert_eq!(report.groups[0].reclaimable_bytes, 6_000);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn apfs_clones_share_their_storage() {
        let dir = TempDir::new();
        let content = vec![4u8; 50_000];
        let first = dir.write("a.bin", &content);
        // Sur APFS, `fs::copy` crée un clone.
        fs::copy(&first, dir.0.join("b.bin")).unwrap();
        let store = DuplicateStore::default();
        let report = search(&store, &dir, &options());
        assert_eq!(report.groups[0].reclaimable_bytes, 0);

        dir.write("c.bin", &content);
        let report = search(&store, &dir, &options());
        assert_eq!(report.groups[0].files.len(), 3);
        assert_eq!(report.groups[0].reclaimable_bytes, 50_000);
    }

    #[test]
    fn always_keeps_one_copy() {
        let dir = TempDir::new();
        dir.write("a.bin", &[1u8; 100]);
        dir.write("b.bin", &[1u8; 100]);
        let store = DuplicateStore::default();
        let report = search(&store, &dir, &options());
        let ids: Vec<String> = report.groups[0]
            .files
            .iter()
            .map(|f| f.id.clone())
            .collect();

        assert!(store.trash(&ids, delete).is_err());
        assert!(store.trash(&["dup-0-0-0".to_string()], delete).is_err());
        assert!(dir.0.join("a.bin").exists() && dir.0.join("b.bin").exists());

        let done = store.trash(&ids[..1], delete).unwrap();
        assert_eq!(done.trashed_ids, ids[..1]);
        // Le dernier exemplaire reste protégé, même demandé séparément.
        assert!(store.trash(&ids[1..], delete).is_err());
        assert!(store.path_of(&ids[1]).unwrap().exists());
    }

    #[test]
    fn refuses_when_a_copy_changed_since_the_search() {
        let dir = TempDir::new();
        for name in ["a.bin", "b.bin"] {
            dir.write(name, &[1u8; 100]);
        }
        let store = DuplicateStore::default();
        let report = search(&store, &dir, &options());
        let [first, second] = report.groups[0].files.as_slice() else {
            panic!("deux copies attendues");
        };
        // La copie à garder n'est plus identique.
        dir.write(&second.name, &[2u8; 101]);
        let done = store
            .trash(std::slice::from_ref(&first.id), delete)
            .unwrap();
        assert!(done.trashed_ids.is_empty());
        assert_eq!(done.failures.len(), 1);
        assert!(dir.0.join(&first.name).exists());
        // Le fichier à retirer non plus.
        let done = store
            .trash(std::slice::from_ref(&second.id), delete)
            .unwrap();
        assert_eq!(done.failures.len(), 1);
        assert!(dir.0.join(&second.name).exists());
    }

    #[test]
    fn cancelled_search_keeps_previous_results() {
        let dir = TempDir::new();
        dir.write("a.bin", &[1u8; 100]);
        dir.write("b.bin", &[1u8; 100]);
        let store = DuplicateStore::default();
        let report = search(&store, &dir, &options());
        let id = report.groups[0].files[0].id.clone();
        let roots = [dir.0.clone()];
        let cancelled = store.register(find_duplicates(
            &roots,
            &options(),
            &AtomicBool::new(true),
            &|_| {},
        ));
        assert!(cancelled.cancelled && cancelled.groups.is_empty());
        assert!(store.path_of(&id).is_some());
    }

    #[test]
    fn skips_vm_packages_vmware_utm_and_parallels() {
        let dir = TempDir::new();
        for pkg in ["Win11.vmwarevm", "Linux.utm", "Mac.pvm"] {
            dir.write(&format!("{pkg}/Data/disk-a.bin"), &[42u8; 256]);
            dir.write(&format!("{pkg}/Data/disk-b.bin"), &[42u8; 256]);
        }
        let store = DuplicateStore::default();
        let report = search(&store, &dir, &options());
        assert!(
            report.groups.is_empty(),
            "les doublons ne doivent jamais entrer dans .vmwarevm, .utm ou .pvm"
        );
        assert!(report.skipped_count >= 3);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn skips_system_declared_package_outside_extension_list() {
        use objc2::rc::autoreleasepool;
        use objc2_foundation::{NSNumber, NSString, NSURL, NSURLIsPackageKey};

        let dir = TempDir::new();
        let pkg = dir.0.join("ThirdParty.unlistedpkg");
        fs::create_dir_all(&pkg).unwrap();
        dir.write("ThirdParty.unlistedpkg/a.bin", &[99u8; 256]);
        dir.write("ThirdParty.unlistedpkg/b.bin", &[99u8; 256]);

        let marked = autoreleasepool(|_| {
            let url = NSURL::fileURLWithPath(&NSString::from_str(pkg.to_str().unwrap()));
            let yes = NSNumber::new_bool(true);
            // SAFETY: clé Foundation constante, valeur NSNumber booléenne.
            unsafe { url.setResourceValue_forKey_error(Some(&yes), NSURLIsPackageKey) }.is_ok()
        });
        assert!(
            marked,
            "macOS doit accepter NSURLIsPackageKey sur un dossier temporaire"
        );
        assert!(!crate::fs_guard::has_package_extension(&pkg));

        let store = DuplicateStore::default();
        let report = search(&store, &dir, &options());
        assert!(
            report.groups.is_empty(),
            "un paquet déclaré par macOS hors liste ne doit pas être parcouru"
        );
        assert!(report.skipped_count >= 1);
    }
}
