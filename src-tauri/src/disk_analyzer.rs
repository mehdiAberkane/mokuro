//! Analyseur d'espace disque visuel : répartition par type de fichier, plus gros dossiers et
//! plus gros fichiers individuels (MOK-76).
//!
//! Garde-fous :
//! - parcours borné et annulable (`Arc<AtomicBool>`) ;
//! - ignore les liens symboliques / reparse points NTFS et les placeholders Cloud OneDrive ;
//! - exclut les dossiers système critiques (`Windows`, `/System`, `$Recycle.Bin`, etc.) ;
//! - les actions (`open_analyzed_file_location`, `trash_analyzed_file`) utilisent uniquement
//!   des identifiants opaques stockés côté Rust (`DiskAnalyzerStore`), jamais de chemin libre,
//!   et envoient exclusivement vers la Corbeille.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Instant, UNIX_EPOCH};

use serde::Serialize;

const MAX_DEPTH: usize = 24;
const MAX_FILES: usize = 250_000;
const TOP_FILES_LIMIT: usize = 100;
const TOP_DIRS_LIMIT: usize = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileTypeCategory {
    Video,
    Archive,
    Image,
    Document,
    Audio,
    Other,
}

impl FileTypeCategory {
    pub const ALL: [Self; 6] = [
        Self::Video,
        Self::Archive,
        Self::Image,
        Self::Document,
        Self::Audio,
        Self::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Video => "Vidéos",
            Self::Archive => "Archives & installateurs",
            Self::Image => "Images",
            Self::Document => "Documents",
            Self::Audio => "Audio",
            Self::Other => "Autres fichiers",
        }
    }

    pub fn from_extension(ext: &str) -> Self {
        match ext.to_ascii_lowercase().as_str() {
            "mp4" | "mkv" | "avi" | "mov" | "wmv" | "flv" | "webm" | "m4v" | "mpg" | "mpeg"
            | "ts" => Self::Video,
            "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" | "img" | "dmg" | "pkg"
            | "msi" | "exe" | "cab" | "zst" => Self::Archive,
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg" | "tiff" | "tif" | "heic"
            | "heif" | "raw" | "cr2" | "nef" | "psd" | "ico" | "avif" => Self::Image,
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp"
            | "txt" | "md" | "rtf" | "csv" | "json" | "xml" | "epub" => Self::Document,
            "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" | "opus" | "aiff" => Self::Audio,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileCategoryStat {
    pub category: FileTypeCategory,
    pub label: String,
    pub total_bytes: u64,
    pub file_count: usize,
    pub percent: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalyzedFileEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    pub category: FileTypeCategory,
    pub modified_date: Option<String>,
    pub is_package: bool,
    pub can_trash: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalyzedDirEntry {
    pub name: String,
    pub path: String,
    pub total_bytes: u64,
    pub file_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskAnalysisReport {
    pub root_path: String,
    pub total_bytes: u64,
    pub total_files: usize,
    pub skipped_count: usize,
    pub truncated: bool,
    pub cancelled: bool,
    pub duration_ms: u64,
    pub categories: Vec<FileCategoryStat>,
    pub largest_files: Vec<AnalyzedFileEntry>,
    pub largest_dirs: Vec<AnalyzedDirEntry>,
}

#[derive(Debug, Clone)]
pub struct StoredAnalyzedFile {
    pub path: PathBuf,
    pub size_bytes: u64,
}

/// Stocke en mémoire les chemins et tailles correspondant aux identifiants opaques de la dernière
/// analyse **complète** (jamais remplacée par une analyse annulée ou dépassée — MOK-107).
#[derive(Default)]
pub struct DiskAnalyzerStore {
    generation: AtomicU64,
    files_by_id: Mutex<HashMap<String, StoredAnalyzedFile>>,
}

impl DiskAnalyzerStore {
    /// Enregistre le résultat d'une analyse uniquement si elle n'a pas été annulée ni dépassée.
    /// Attribue des identifiants générationnels (`file-<gen>-<n>`) pour rejeter tout ID périmé.
    pub fn register(
        &self,
        mut report: DiskAnalysisReport,
        files: &[(PathBuf, u64)],
        still_current: bool,
    ) -> DiskAnalysisReport {
        if report.cancelled || !still_current {
            report.cancelled = true;
            return report;
        }
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut guard) = self.files_by_id.lock() {
            guard.clear();
            for (idx, (entry, (path, size_bytes))) in report
                .largest_files
                .iter_mut()
                .zip(files.iter())
                .enumerate()
            {
                let id = format!("file-{generation}-{}", idx + 1);
                entry.id = id.clone();
                guard.insert(
                    id,
                    StoredAnalyzedFile {
                        path: path.clone(),
                        size_bytes: *size_bytes,
                    },
                );
            }
        }
        report
    }

    pub fn get(&self, id: &str) -> Option<StoredAnalyzedFile> {
        self.files_by_id
            .lock()
            .ok()
            .and_then(|guard| guard.get(id).cloned())
    }

    pub fn remove(&self, id: &str) {
        if let Ok(mut guard) = self.files_by_id.lock() {
            guard.remove(id);
        }
    }
}

/// Résout un raccourci (`downloads`, `videos`, `documents`, `pictures`, `desktop`, `home`)
/// ou un chemin local validé (lecteur ou dossier choisi par l'utilisateur).
pub fn resolve_analysis_target(target: &str) -> Result<PathBuf, String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err("Cible d'analyse vide.".to_string());
    }

    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME").map(PathBuf::from);

    let preset: Option<PathBuf> = match trimmed.to_ascii_lowercase().as_str() {
        "home" => home.clone(),
        "downloads" => home.as_ref().map(|h| h.join("Downloads")),
        "documents" => home.as_ref().map(|h| h.join("Documents")),
        "videos" => home.as_ref().map(|h| {
            if cfg!(target_os = "macos") {
                h.join("Movies")
            } else {
                h.join("Videos")
            }
        }),
        "pictures" => home.as_ref().map(|h| h.join("Pictures")),
        "desktop" => home.as_ref().map(|h| h.join("Desktop")),
        _ => None,
    };

    let candidate = match preset {
        Some(p) => p,
        None => {
            if trimmed.starts_with("\\\\") || trimmed.starts_with("//") {
                return Err("Les chemins réseau UNC ne sont pas autorisés.".to_string());
            }
            let path = PathBuf::from(trimmed);
            if !path.is_absolute() {
                return Err("Un chemin absolu est requis pour l'analyse.".to_string());
            }
            if path.components().any(|c| matches!(c, Component::ParentDir)) {
                return Err("Les segments '..' ne sont pas autorisés.".to_string());
            }
            path
        }
    };

    let canonical = fs::canonicalize(&candidate).map_err(|_| {
        format!(
            "Dossier introuvable ou inaccessible : {}",
            candidate.display()
        )
    })?;
    if !canonical.is_dir() {
        return Err("La cible sélectionnée n'est pas un dossier.".to_string());
    }
    if is_forbidden_system_root(&canonical) {
        return Err(
            "Ce dossier système critique est protégé et ne peut pas être analysé directement."
                .to_string(),
        );
    }
    Ok(canonical)
}

pub fn strip_win_verbatim(path: &Path) -> String {
    let raw = path.to_string_lossy();
    raw.strip_prefix("\\\\?\\").unwrap_or(&raw).to_string()
}

fn is_forbidden_system_root(path: &Path) -> bool {
    let clean = strip_win_verbatim(path).to_ascii_lowercase();
    #[cfg(windows)]
    {
        let norm = clean.replace('/', "\\");
        let norm_trimmed = norm.trim_end_matches('\\');
        norm_trimmed.ends_with(":\\windows")
            || norm_trimmed.contains(":\\windows\\")
            || norm_trimmed.ends_with(":\\$recycle.bin")
            || norm_trimmed.ends_with(":\\system volume information")
    }
    #[cfg(not(windows))]
    {
        const FORBIDDEN_UNIX_ROOTS: [&str; 9] = [
            "/system",
            "/usr",
            "/bin",
            "/sbin",
            "/dev",
            "/private/var/vm",
            "/etc",
            "/private/etc",
            "/cores",
        ];
        let norm = clean.trim_end_matches('/');
        FORBIDDEN_UNIX_ROOTS
            .iter()
            .any(|root| norm == *root || norm.starts_with(&format!("{root}/")))
    }
}

#[cfg(target_os = "macos")]
fn is_under_dir(path: &Path, dir: &Path) -> bool {
    path == dir || path.starts_with(dir)
}

#[cfg(target_os = "macos")]
fn is_protected_macos_location(path: &Path) -> Option<&'static str> {
    let clean = strip_win_verbatim(path);
    let p = Path::new(&clean);
    if is_under_dir(p, Path::new("/Applications"))
        || is_under_dir(p, Path::new("/System/Applications"))
    {
        return Some(
            "Refusé : utilisez la page Inventaire pour désinstaller une application macOS.",
        );
    }
    if let Some(home) = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
    {
        let home_apps = home.join("Applications");
        let home_lib = home.join("Library");
        let canon_home = fs::canonicalize(&home).ok();
        if is_under_dir(p, &home_apps)
            || canon_home
                .as_ref()
                .is_some_and(|ch| is_under_dir(p, &ch.join("Applications")))
        {
            return Some(
                "Refusé : utilisez la page Inventaire pour désinstaller une application macOS.",
            );
        }
        if is_under_dir(p, &home_lib)
            || canon_home
                .as_ref()
                .is_some_and(|ch| is_under_dir(p, &ch.join("Library")))
        {
            return Some(
                "Refusé : les fichiers de ~/Library sont protégés dans l'analyseur de disque.",
            );
        }
    }
    None
}

#[cfg(not(target_os = "macos"))]
fn is_protected_macos_location(_path: &Path) -> Option<&'static str> {
    None
}

/// Vérifie si une cible est interdite de mise à la Corbeille depuis l'analyseur de disque
/// (dossier système, paquet macOS ou contenu d'un paquet, `~/Library`, `Applications`).
pub(crate) fn protected_trash_reason(path: &Path) -> Option<&'static str> {
    if is_forbidden_system_root(path) {
        return Some("Refusé : ce fichier appartient à un dossier système protégé.");
    }
    if crate::fs_guard::is_macos_package_dir(path) {
        return Some(
            "Refusé : un paquet macOS ne peut pas être envoyé à la Corbeille depuis l'analyseur de disque.",
        );
    }
    if crate::fs_guard::is_inside_macos_package(path) {
        return Some(
            "Refusé : ce fichier se trouve à l'intérieur d'un paquet macOS (application, photothèque ou machine virtuelle).",
        );
    }
    is_protected_macos_location(path)
}

fn should_skip_dir_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    #[cfg(windows)]
    {
        matches!(
            lower.as_str(),
            "windows"
                | "$recycle.bin"
                | "system volume information"
                | "recovery"
                | "config.msi"
                | "msocache"
                | "perflogs"
        )
    }
    #[cfg(not(windows))]
    {
        matches!(
            lower.as_str(),
            "system" | "dev" | "volumes" | "cores" | ".trash" | ".spotlight-v100" | ".fseventsd"
        )
    }
}

#[cfg(windows)]
fn is_skipped_metadata(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    if meta.file_type().is_symlink() {
        return true;
    }
    let attrs = meta.file_attributes();
    crate::fs_guard::is_reparse_point_attr(attrs)
        || crate::fs_guard::is_cloud_placeholder_attr(attrs)
}

#[cfg(not(windows))]
fn is_skipped_metadata(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

#[cfg(unix)]
fn file_disk_size(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.blocks().saturating_mul(512)
}

#[cfg(not(unix))]
fn file_disk_size(meta: &fs::Metadata) -> u64 {
    meta.len()
}

pub fn format_modified_date(meta: &fs::Metadata) -> Option<String> {
    let mtime = meta.modified().ok()?;
    let secs = mtime.duration_since(UNIX_EPOCH).ok()?.as_secs();
    // Conversion UNIX epoch -> YYYY-MM-DD (algorithme civil de Howard Hinnant).
    let days = (secs / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    Some(format!("{year:04}-{m:02}-{d:02}"))
}

#[derive(Eq, PartialEq)]
struct RankedFile {
    size_bytes: u64,
    path: PathBuf,
    name: String,
    category: FileTypeCategory,
    modified_date: Option<String>,
    is_package: bool,
    can_trash: bool,
}

impl Ord for RankedFile {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.size_bytes
            .cmp(&other.size_bytes)
            .then_with(|| self.path.cmp(&other.path))
    }
}

impl PartialOrd for RankedFile {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

struct WalkState<'a> {
    cancel: &'a AtomicBool,
    total_bytes: u64,
    total_files: usize,
    skipped_count: usize,
    truncated: bool,
    cat_bytes: HashMap<FileTypeCategory, u64>,
    cat_counts: HashMap<FileTypeCategory, usize>,
    top_files: BinaryHeap<Reverse<RankedFile>>,
}

impl<'a> WalkState<'a> {
    fn new(cancel: &'a AtomicBool) -> Self {
        Self {
            cancel,
            total_bytes: 0,
            total_files: 0,
            skipped_count: 0,
            truncated: false,
            cat_bytes: HashMap::new(),
            cat_counts: HashMap::new(),
            top_files: BinaryHeap::new(),
        }
    }

    fn record_file(&mut self, path: PathBuf, meta: &fs::Metadata) -> u64 {
        let size = file_disk_size(meta);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_default();
        let category = FileTypeCategory::from_extension(&ext);

        self.total_bytes = self.total_bytes.saturating_add(size);
        self.total_files += 1;
        *self.cat_bytes.entry(category).or_insert(0) += size;
        *self.cat_counts.entry(category).or_insert(0) += 1;

        let can_trash = protected_trash_reason(&path).is_none();
        if size > 0 {
            let should_push = self.top_files.len() < TOP_FILES_LIMIT
                || self
                    .top_files
                    .peek()
                    .is_some_and(|smallest| size > smallest.0.size_bytes);
            if should_push {
                self.top_files.push(Reverse(RankedFile {
                    size_bytes: size,
                    path,
                    name,
                    category,
                    modified_date: format_modified_date(meta),
                    is_package: false,
                    can_trash,
                }));
                if self.top_files.len() > TOP_FILES_LIMIT {
                    self.top_files.pop();
                }
            }
        }
        size
    }

    fn measure_package_size(&mut self, dir: &Path, depth: usize) -> u64 {
        if self.cancel.load(Ordering::Relaxed) || depth > MAX_DEPTH {
            return 0;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            self.skipped_count += 1;
            return 0;
        };
        let mut bytes = 0u64;
        for entry in entries.flatten() {
            if self.cancel.load(Ordering::Relaxed) {
                break;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_skipped_metadata(&meta) {
                continue;
            }
            if meta.is_file() {
                bytes = bytes.saturating_add(file_disk_size(&meta));
            } else if meta.is_dir() {
                bytes = bytes.saturating_add(self.measure_package_size(&path, depth + 1));
            }
        }
        bytes
    }

    fn record_package(&mut self, path: PathBuf, meta: &fs::Metadata, depth: usize) -> u64 {
        let size = self.measure_package_size(&path, depth + 1);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let category = FileTypeCategory::Other;

        self.total_bytes = self.total_bytes.saturating_add(size);
        self.total_files += 1;
        *self.cat_bytes.entry(category).or_insert(0) += size;
        *self.cat_counts.entry(category).or_insert(0) += 1;

        if size > 0 {
            let should_push = self.top_files.len() < TOP_FILES_LIMIT
                || self
                    .top_files
                    .peek()
                    .is_some_and(|smallest| size > smallest.0.size_bytes);
            if should_push {
                self.top_files.push(Reverse(RankedFile {
                    size_bytes: size,
                    path,
                    name,
                    category,
                    modified_date: format_modified_date(meta),
                    is_package: true,
                    can_trash: false,
                }));
                if self.top_files.len() > TOP_FILES_LIMIT {
                    self.top_files.pop();
                }
            }
        }
        size
    }

    fn walk_dir(&mut self, dir: &Path, depth: usize) -> (u64, usize) {
        if self.cancel.load(Ordering::Relaxed) {
            return (0, 0);
        }
        if depth > MAX_DEPTH {
            self.skipped_count += 1;
            return (0, 0);
        }
        if self.total_files >= MAX_FILES {
            self.truncated = true;
            return (0, 0);
        }

        let Ok(entries) = fs::read_dir(dir) else {
            self.skipped_count += 1;
            return (0, 0);
        };

        let mut dir_bytes = 0u64;
        let mut dir_files = 0usize;

        for entry in entries.flatten() {
            if self.cancel.load(Ordering::Relaxed) {
                break;
            }
            if self.total_files >= MAX_FILES {
                self.truncated = true;
                break;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                self.skipped_count += 1;
                continue;
            };
            if is_skipped_metadata(&meta) {
                self.skipped_count += 1;
                continue;
            }
            if meta.is_file() {
                let sz = self.record_file(path, &meta);
                dir_bytes = dir_bytes.saturating_add(sz);
                dir_files += 1;
            } else if meta.is_dir() {
                let name = entry.file_name().to_string_lossy().to_string();
                if depth == 0 && should_skip_dir_name(&name) {
                    self.skipped_count += 1;
                    continue;
                }
                if crate::fs_guard::is_macos_package_dir(&path) {
                    let pkg_bytes = self.record_package(path, &meta, depth);
                    dir_bytes = dir_bytes.saturating_add(pkg_bytes);
                    dir_files += 1;
                } else {
                    let (sub_bytes, sub_files) = self.walk_dir(&path, depth + 1);
                    dir_bytes = dir_bytes.saturating_add(sub_bytes);
                    dir_files = dir_files.saturating_add(sub_files);
                }
            }
        }

        (dir_bytes, dir_files)
    }
}

/// Analyse un dossier ou volume local et retourne le rapport + les `(chemin, taille)` des plus
/// gros fichiers à enregistrer dans `DiskAnalyzerStore`.
pub fn analyze_directory(
    root: &Path,
    cancel: &AtomicBool,
) -> (DiskAnalysisReport, Vec<(PathBuf, u64)>) {
    let started = Instant::now();
    let mut state = WalkState::new(cancel);
    let mut direct_dirs: Vec<AnalyzedDirEntry> = Vec::new();

    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            if state.total_files >= MAX_FILES {
                state.truncated = true;
                break;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                state.skipped_count += 1;
                continue;
            };
            if is_skipped_metadata(&meta) {
                state.skipped_count += 1;
                continue;
            }
            if meta.is_file() {
                state.record_file(path, &meta);
            } else if meta.is_dir() {
                let name = entry.file_name().to_string_lossy().to_string();
                if should_skip_dir_name(&name) {
                    state.skipped_count += 1;
                    continue;
                }
                if crate::fs_guard::is_macos_package_dir(&path) {
                    state.record_package(path, &meta, 0);
                } else {
                    let (dir_bytes, dir_files) = state.walk_dir(&path, 1);
                    if dir_bytes > 0 {
                        direct_dirs.push(AnalyzedDirEntry {
                            name,
                            path: strip_win_verbatim(&path),
                            total_bytes: dir_bytes,
                            file_count: dir_files,
                        });
                    }
                }
            }
        }
    }

    direct_dirs.sort_by(|a, b| {
        b.total_bytes
            .cmp(&a.total_bytes)
            .then_with(|| a.name.cmp(&b.name))
    });
    direct_dirs.truncate(TOP_DIRS_LIMIT);

    let mut ranked: Vec<RankedFile> = state.top_files.into_iter().map(|r| r.0).collect();
    ranked.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut tracked_files = Vec::with_capacity(ranked.len());
    let largest_files: Vec<AnalyzedFileEntry> = ranked
        .into_iter()
        .enumerate()
        .map(|(idx, f)| {
            let id = format!("file-{}", idx + 1);
            tracked_files.push((f.path.clone(), f.size_bytes));
            AnalyzedFileEntry {
                id,
                name: f.name,
                path: strip_win_verbatim(&f.path),
                size_bytes: f.size_bytes,
                category: f.category,
                modified_date: f.modified_date,
                is_package: f.is_package,
                can_trash: f.can_trash,
            }
        })
        .collect();

    let mut categories: Vec<FileCategoryStat> = FileTypeCategory::ALL
        .iter()
        .map(|&cat| {
            let total_bytes = *state.cat_bytes.get(&cat).unwrap_or(&0);
            let file_count = *state.cat_counts.get(&cat).unwrap_or(&0);
            let percent = if state.total_bytes > 0 {
                (total_bytes as f64 / state.total_bytes as f64) * 100.0
            } else {
                0.0
            };
            FileCategoryStat {
                category: cat,
                label: cat.label().to_string(),
                total_bytes,
                file_count,
                percent,
            }
        })
        .collect();
    categories.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));

    let report = DiskAnalysisReport {
        root_path: strip_win_verbatim(root),
        total_bytes: state.total_bytes,
        total_files: state.total_files,
        skipped_count: state.skipped_count,
        truncated: state.truncated,
        cancelled: cancel.load(Ordering::Relaxed),
        duration_ms: started.elapsed().as_millis() as u64,
        categories,
        largest_files,
        largest_dirs: direct_dirs,
    };

    (report, tracked_files)
}

/// Construit l'argument brut `explorer.exe /select,"<chemin>"` (MOK-85).
///
/// Sous Windows, `Command::arg(format!("/select,{clean}"))` entoure tout l'argument de guillemets
/// dès que le chemin contient un espace (`"/select,C:\..."`), ce qu'`explorer.exe` refuse en
/// retombant sur Mes Documents. Placer les guillemets *après* `/select,` via `raw_arg` gère à la
/// fois les espaces, les virgules et les caractères accentués.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn explorer_select_raw_arg(clean_path: &str) -> String {
    let sanitized = clean_path.replace(['"', '\r', '\n', '\0'], "");
    format!("/select,\"{sanitized}\"")
}

/// Révèle un fichier ou paquet macOS analysé dans l'Explorateur Windows ou le Finder macOS.
pub fn open_analyzed_file_location(path: &Path) -> Result<(), String> {
    let canonical = fs::canonicalize(path)
        .map_err(|_| "Ce fichier n'existe plus ou est inaccessible.".to_string())?;
    let is_package = canonical.is_dir() && crate::fs_guard::is_macos_package_dir(&canonical);
    if !canonical.is_file() && !is_package {
        return Err("La cible n'est plus un fichier valide.".to_string());
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        let clean = strip_win_verbatim(&canonical);
        let system_root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
        std::process::Command::new(system_root.join("explorer.exe"))
            .raw_arg(explorer_select_raw_arg(&clean))
            .spawn()
            .map_err(|e| format!("Impossible d'ouvrir l'Explorateur : {e}"))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open")
            .arg("-R")
            .arg(&canonical)
            .spawn()
            .map_err(|e| format!("Impossible d'ouvrir le Finder : {e}"))?;
        Ok(())
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = canonical;
        Err("Ouverture de l'emplacement non prise en charge sur ce système.".to_string())
    }
}

/// Vérifie que la taille du fichier sur disque correspond toujours à celle du rapport avant
/// d'envoyer le fichier vers la Corbeille (MOK-107).
pub fn trash_analyzed_file_verified(path: &Path, expected_size_bytes: u64) -> Result<(), String> {
    let canonical = fs::canonicalize(path)
        .map_err(|_| "Ce fichier n'existe plus ou est inaccessible.".to_string())?;
    let meta = fs::metadata(&canonical)
        .map_err(|_| "Impossible de lire les métadonnées de ce fichier.".to_string())?;
    if !meta.is_file() {
        return Err(
            "Seuls des fichiers individuels peuvent être envoyés à la Corbeille ici.".to_string(),
        );
    }
    if meta.len() != expected_size_bytes {
        return Err(
            "Ce fichier a changé sur le disque depuis la dernière analyse (taille différente). Relancez l'analyse avant de le supprimer."
                .to_string(),
        );
    }
    trash_analyzed_file(&canonical)
}

/// Envoie un fichier analysé vers la Corbeille (jamais de suppression définitive).
pub fn trash_analyzed_file(path: &Path) -> Result<(), String> {
    if let Some(reason) = protected_trash_reason(path) {
        return Err(reason.to_string());
    }
    let canonical = fs::canonicalize(path)
        .map_err(|_| "Ce fichier n'existe plus ou est inaccessible.".to_string())?;
    if let Some(reason) = protected_trash_reason(&canonical) {
        return Err(reason.to_string());
    }
    if !canonical.is_file() {
        return Err(
            "Seuls des fichiers individuels peuvent être envoyés à la Corbeille ici.".to_string(),
        );
    }

    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use std::ptr::{null, null_mut};
        use windows_sys::Win32::UI::Shell::{
            FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FOF_WANTNUKEWARNING,
            SHFILEOPSTRUCTW, SHFileOperationW,
        };

        let clean = strip_win_verbatim(&canonical);
        let mut wide: Vec<u16> = OsStr::new(&clean).encode_wide().collect();
        wide.push(0);
        wide.push(0);

        let mut op = SHFILEOPSTRUCTW {
            hwnd: null_mut(),
            wFunc: FO_DELETE,
            pFrom: wide.as_ptr(),
            pTo: null(),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_WANTNUKEWARNING) as u16,
            fAnyOperationsAborted: 0,
            hNameMappings: null_mut(),
            lpszProgressTitle: null(),
        };

        let code = unsafe { SHFileOperationW(&mut op) };
        if code != 0 || op.fAnyOperationsAborted != 0 {
            return Err(format!(
                "L'envoi vers la Corbeille a échoué ou a été annulé (code {code})."
            ));
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        crate::mac_uninstall::move_to_trash(&canonical).map(drop)
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err("Envoi vers la Corbeille non pris en charge sur ce système.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "mokuro-diskanalyzer-{tag}-{}-{now}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn classifies_extensions_into_expected_categories() {
        assert_eq!(
            FileTypeCategory::from_extension("MKV"),
            FileTypeCategory::Video
        );
        assert_eq!(
            FileTypeCategory::from_extension("iso"),
            FileTypeCategory::Archive
        );
        assert_eq!(
            FileTypeCategory::from_extension("png"),
            FileTypeCategory::Image
        );
        assert_eq!(
            FileTypeCategory::from_extension("pdf"),
            FileTypeCategory::Document
        );
        assert_eq!(
            FileTypeCategory::from_extension("flac"),
            FileTypeCategory::Audio
        );
        assert_eq!(
            FileTypeCategory::from_extension("bin"),
            FileTypeCategory::Other
        );
    }

    #[test]
    fn analyzes_directory_categories_largest_files_and_largest_dirs() {
        let root = temp_test_dir("basic");
        fs::create_dir_all(root.join("Videos")).unwrap();
        fs::create_dir_all(root.join("Archives")).unwrap();
        fs::write(root.join("Videos").join("clip.mp4"), vec![b'v'; 16_384]).unwrap();
        fs::write(root.join("Archives").join("backup.zip"), vec![b'a'; 8_192]).unwrap();
        fs::write(root.join("notes.pdf"), vec![b'd'; 4_096]).unwrap();

        let cancel = AtomicBool::new(false);
        let (report, id_pairs) = analyze_directory(&root, &cancel);

        assert!(!report.cancelled);
        assert_eq!(report.total_files, 3);
        assert!(report.total_bytes >= 28_672);
        assert_eq!(report.largest_files.len(), 3);
        assert_eq!(report.largest_files[0].name, "clip.mp4");
        assert_eq!(report.largest_files[0].category, FileTypeCategory::Video);
        assert_eq!(id_pairs.len(), 3);
        assert_eq!(report.largest_dirs.len(), 2);
        assert_eq!(report.largest_dirs[0].name, "Videos");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn respects_cancellation_flag() {
        let root = temp_test_dir("cancel");
        fs::write(root.join("file.mp4"), vec![b'x'; 4096]).unwrap();
        let cancel = AtomicBool::new(true);
        let (report, _) = analyze_directory(&root, &cancel);
        assert!(report.cancelled);
        assert_eq!(report.total_files, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn builds_explorer_select_raw_arg_with_spaces_and_commas() {
        let arg = explorer_select_raw_arg("C:\\Users\\Alice\\Mes Images\\photo, vacances (1).jpg");
        assert_eq!(
            arg,
            "/select,\"C:\\Users\\Alice\\Mes Images\\photo, vacances (1).jpg\""
        );
        assert!(!arg.starts_with('"'));
    }

    #[test]
    fn rejects_unc_and_traversal_targets() {
        assert!(resolve_analysis_target("\\\\server\\share").is_err());
        assert!(resolve_analysis_target("relative/path").is_err());
        assert!(resolve_analysis_target("C:\\Users\\..\\Windows").is_err());
    }

    #[test]
    fn cancelled_second_analysis_never_overwrites_previous_store_entries() {
        let root_a = temp_test_dir("gen-a");
        let root_b = temp_test_dir("gen-b");
        let file_a = root_a.join("movie-a.mp4");
        let file_b = root_b.join("movie-b.mp4");
        fs::write(&file_a, vec![b'a'; 8192]).unwrap();
        fs::write(&file_b, vec![b'b'; 16_384]).unwrap();

        let store = DiskAnalyzerStore::default();

        // Analyse A complète -> enregistrée sous génération 1 (`file-1-1`)
        let cancel_a = AtomicBool::new(false);
        let (raw_a, files_a) = analyze_directory(&root_a, &cancel_a);
        let report_a = store.register(raw_a, &files_a, true);
        assert!(!report_a.cancelled);
        assert_eq!(report_a.largest_files.len(), 1);
        let id_a = report_a.largest_files[0].id.clone();
        assert_eq!(id_a, "file-1-1");

        // Analyse B annulée -> ne doit JAMAIS écraser le store de A
        let cancel_b = AtomicBool::new(false);
        let (mut raw_b, files_b) = analyze_directory(&root_b, &cancel_b);
        raw_b.cancelled = true;
        let report_b = store.register(raw_b, &files_b, false);
        assert!(report_b.cancelled);

        // `id_a` pointe toujours exactement vers `file_a` (et jamais vers `file_b`)
        let stored = store.get(&id_a).expect("entry from analysis A preserved");
        assert_eq!(stored.path, file_a);
        assert_eq!(stored.size_bytes, 8192);
        assert!(store.get("file-1").is_none());

        // Une nouvelle analyse B complète passe à la génération 2 et invalide `file-1-1`
        let (raw_b2, files_b2) = analyze_directory(&root_b, &cancel_b);
        let report_b2 = store.register(raw_b2, &files_b2, true);
        assert_eq!(report_b2.largest_files[0].id, "file-2-1");
        assert!(store.get(&id_a).is_none());
        assert_eq!(store.get("file-2-1").unwrap().path, file_b);

        let _ = fs::remove_dir_all(&root_a);
        let _ = fs::remove_dir_all(&root_b);
    }

    #[test]
    fn refuses_trash_when_file_size_changed_since_analysis() {
        let root = temp_test_dir("size-check");
        let target = root.join("archive.zip");
        fs::write(&target, vec![b'z'; 4096]).unwrap();

        // Taille modifiée sur disque -> refus avant tout appel Corbeille
        let err = trash_analyzed_file_verified(&target, 2048).unwrap_err();
        assert!(err.contains("taille différente"));
        assert!(target.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn analyzer_treats_packages_as_single_entry_and_refuses_trash_inside_them() {
        let root = temp_test_dir("packages");
        let photos = root.join("MaBibliotheque.photoslibrary").join("originals");
        let app = root.join("Outil.app").join("Contents").join("MacOS");
        let utm = root.join("Linux.utm").join("Data");
        fs::create_dir_all(&photos).unwrap();
        fs::create_dir_all(&app).unwrap();
        fs::create_dir_all(&utm).unwrap();

        let photo_file = photos.join("vacances.jpg");
        let app_bin = app.join("Outil");
        let utm_disk = utm.join("disk.qcow2");
        let normal_file = root.join("video.mp4");
        fs::write(&photo_file, vec![b'p'; 16_384]).unwrap();
        fs::write(&app_bin, vec![b'a'; 12_288]).unwrap();
        fs::write(&utm_disk, vec![b'u'; 20_480]).unwrap();
        fs::write(&normal_file, vec![b'v'; 8_192]).unwrap();

        let cancel = AtomicBool::new(false);
        let (report, _) = analyze_directory(&root, &cancel);

        // Aucun fichier interne d'un paquet ne doit apparaître individuellement
        let names: Vec<&str> = report
            .largest_files
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert!(!names.contains(&"vacances.jpg"));
        assert!(!names.contains(&"Outil"));
        assert!(!names.contains(&"disk.qcow2"));
        assert!(names.contains(&"MaBibliotheque.photoslibrary"));
        assert!(names.contains(&"Outil.app"));
        assert!(names.contains(&"Linux.utm"));
        assert!(names.contains(&"video.mp4"));

        for pkg_name in ["MaBibliotheque.photoslibrary", "Outil.app", "Linux.utm"] {
            let entry = report
                .largest_files
                .iter()
                .find(|f| f.name == pkg_name)
                .unwrap();
            assert!(entry.is_package, "{pkg_name}");
            assert!(!entry.can_trash, "{pkg_name}");
        }

        // Refus strict côté Rust dans trash_analyzed_file
        assert!(trash_analyzed_file(&photo_file).is_err());
        assert!(trash_analyzed_file(&app_bin).is_err());
        assert!(trash_analyzed_file(&utm_disk).is_err());
        assert!(photo_file.exists());
        assert!(app_bin.exists());
        assert!(utm_disk.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(not(windows))]
    #[test]
    fn refuses_trash_for_usr_local_and_user_library() {
        assert!(is_forbidden_system_root(Path::new("/usr/local/bin/tool")));
        assert!(is_forbidden_system_root(Path::new("/etc/hosts")));
        assert!(is_forbidden_system_root(Path::new("/private/etc/hosts")));
        assert!(trash_analyzed_file(Path::new("/usr/local/bin/tool")).is_err());

        #[cfg(target_os = "macos")]
        if let Some(home) = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|h| h.is_absolute())
        {
            let lib_file = home
                .join("Library")
                .join("Preferences")
                .join("com.test.plist");
            assert!(trash_analyzed_file(&lib_file).is_err());
            let app_file = PathBuf::from("/Applications/Test.app/Contents/MacOS/Test");
            assert!(trash_analyzed_file(&app_file).is_err());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn skips_system_declared_package_with_unlisted_extension() {
        use objc2::rc::autoreleasepool;
        use objc2_foundation::{NSNumber, NSString, NSURL, NSURLIsPackageKey};

        let root = temp_test_dir("sys-pkg");
        let custom_pkg = root.join("CustomBundle.unlistedext");
        fs::create_dir_all(&custom_pkg).unwrap();
        let inner = custom_pkg.join("secret.bin");
        fs::write(&inner, vec![b'x'; 16_384]).unwrap();

        // Déclare le dossier comme paquet auprès de macOS (bit kHasBundle via NSURLIsPackageKey).
        let marked = autoreleasepool(|_| {
            let url = NSURL::fileURLWithPath(&NSString::from_str(custom_pkg.to_str().unwrap()));
            let yes = NSNumber::new_bool(true);
            // SAFETY: clé Foundation constante, valeur NSNumber booléenne.
            unsafe { url.setResourceValue_forKey_error(Some(&yes), NSURLIsPackageKey) }.is_ok()
        });
        assert!(
            marked,
            "macOS doit accepter NSURLIsPackageKey sur un dossier temporaire"
        );
        assert!(!crate::fs_guard::has_package_extension(&custom_pkg));
        assert!(crate::fs_guard::is_macos_package_dir(&custom_pkg));

        let cancel = AtomicBool::new(false);
        let (report, _) = analyze_directory(&root, &cancel);
        assert!(report.largest_files.iter().all(|f| f.name != "secret.bin"));
        let entry = report
            .largest_files
            .iter()
            .find(|f| f.name == "CustomBundle.unlistedext")
            .expect("le paquet doit être compté comme un seul élément");
        assert!(entry.is_package);
        assert!(!entry.can_trash);
        assert!(trash_analyzed_file(&inner).is_err());

        let _ = fs::remove_dir_all(&root);
    }
}
