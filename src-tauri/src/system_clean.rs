//! Nettoyage sécurisé des fichiers temporaires, caches système, logs et Corbeille (MOK-73).
//!
//! Architecture zéro-confiance :
//! - le frontend ne transmet jamais de chemins arbitraires : il ne sélectionne que des identifiants
//!   de catégories issus d'une liste blanche définie ici ;
//! - le nettoyage supprime uniquement le *contenu* des dossiers cibles (jamais la racine), sans
//!   suivre les liens symboliques ni les reparse points NTFS ;
//! - les fichiers verrouillés ou protégés sont ignorés proprement (`skipped_count`) sans bloquer
//!   le reste du nettoyage.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

const MAX_WALK_DEPTH: usize = 16;
const MAX_WALK_FILES: usize = 80_000;
const MAX_SAMPLE_ENTRIES: usize = 5;
/// Seuil d'âge minimal (24 h) pour `user_temp` afin de ne pas supprimer des fichiers d'installeurs actifs (MOK-98).
#[cfg_attr(not(windows), allow(dead_code))]
const USER_TEMP_MIN_AGE_SECS: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanCategoryGroup {
    System,
    Dev,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanSampleEntry {
    pub name: String,
    pub size_bytes: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanCategorySummary {
    pub id: String,
    pub group: CleanCategoryGroup,
    pub label: String,
    pub description: String,
    pub path: String,
    pub size_bytes: u64,
    pub file_count: usize,
    pub available: bool,
    pub requires_admin: bool,
    pub default_selected: bool,
    pub sample_entries: Vec<CleanSampleEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemCleanReport {
    pub categories: Vec<CleanCategorySummary>,
    pub total_bytes: u64,
    pub total_files: usize,
    pub scanned_at_ms: u64,
    pub running_as_admin: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanCategoryExecution {
    pub id: String,
    pub label: String,
    pub freed_bytes: u64,
    pub removed_count: usize,
    pub skipped_count: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemCleanExecutionReport {
    pub results: Vec<CleanCategoryExecution>,
    pub total_freed_bytes: u64,
    pub total_removed_count: usize,
    pub total_skipped_count: usize,
}

#[derive(Debug, Clone)]
enum TargetKind {
    /// Nettoie tout le contenu d'un ou plusieurs dossiers (sans supprimer la racine).
    DirectoryContents {
        paths: Vec<PathBuf>,
        /// Si non vide, seuls les fichiers racine dont le nom (minuscule) commence par un de ces préfixes sont ciblés.
        file_prefixes: &'static [&'static str],
        /// Préfixes de sous-dossiers de 1er niveau à ne jamais toucher (ex. `com.apple.`, `com.mokuro.`).
        excluded_top_prefixes: &'static [&'static str],
        /// Seuil d'âge minimal en secondes (ex. 24 h pour `user_temp`).
        min_age_secs: Option<u64>,
        /// Profondeur maximale de descente (0 = fichiers directs uniquement, ex. `Windows\Temp` en admin).
        max_depth: usize,
    },
    /// Corbeille système (API Win32 sur Windows, `~/.Trash` sur macOS).
    #[cfg_attr(not(windows), allow(dead_code))]
    WindowsRecycleBin,
}

#[derive(Debug, Clone)]
struct CleanTargetSpec {
    id: &'static str,
    group: CleanCategoryGroup,
    label: &'static str,
    description: &'static str,
    display_path: String,
    requires_admin: bool,
    default_selected: bool,
    kind: TargetKind,
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(windows)]
pub fn is_elevated() -> bool {
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

#[cfg(unix)]
pub fn is_elevated() -> bool {
    std::process::Command::new("/usr/bin/id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .is_some_and(|s| s.trim() == "0")
}

#[cfg(not(any(windows, unix)))]
pub fn is_elevated() -> bool {
    false
}

#[cfg(windows)]
fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_type().is_symlink() || crate::fs_guard::is_reparse_point_attr(meta.file_attributes())
}

#[cfg(not(windows))]
fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

fn normalize_cmp_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw
        .strip_prefix(r"\\?\")
        .unwrap_or(&raw)
        .trim_end_matches(['\\', '/']);
    #[cfg(windows)]
    {
        stripped.replace('/', "\\").to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        stripped.to_string()
    }
}

fn path_starts_with_canonical(candidate: &Path, root: &Path) -> bool {
    let cand = normalize_cmp_path(candidate);
    let root_s = normalize_cmp_path(root);
    if cand == root_s {
        return true;
    }
    let sep = if cfg!(windows) { '\\' } else { '/' };
    cand.starts_with(&format!("{root_s}{sep}"))
}

fn is_drive_or_fs_root(path: &Path) -> bool {
    let norm = normalize_cmp_path(path);
    if norm.is_empty() || norm == "/" {
        return true;
    }
    let bytes = norm.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn is_profile_or_top_level_profile_dir(canonical: &Path, user_profile: Option<&Path>) -> bool {
    let Some(profile) = user_profile.and_then(|p| fs::canonicalize(p).ok()) else {
        return false;
    };
    if normalize_cmp_path(canonical) == normalize_cmp_path(&profile) {
        return true;
    }
    // Rejette aussi les dossiers directs du profil (Documents, Desktop, Library, AppData...)
    if let Some(parent) = canonical.parent()
        && normalize_cmp_path(parent) == normalize_cmp_path(&profile)
    {
        return true;
    }
    false
}

/// Valide une racine de nettoyage système avant tout scan ou suppression (MOK-98) :
/// - existe et n'est pas un lien symbolique / jonction ;
/// - n'est ni une racine de lecteur, ni le profil utilisateur, ni un dossier direct du profil ;
/// - dernier segment présent dans `expected_leaf_names` (si non vide) ;
/// - situé strictement sous l'un des `allowed_ancestors` canoniques (si non vide).
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn validate_clean_root(
    candidate: &Path,
    expected_leaf_names: &[&str],
    allowed_ancestors: &[PathBuf],
    user_profile: Option<&Path>,
) -> Option<PathBuf> {
    let meta = fs::symlink_metadata(candidate).ok()?;
    if !meta.is_dir() || is_symlink_or_reparse(&meta) {
        return None;
    }
    let canonical = fs::canonicalize(candidate).ok()?;
    if is_drive_or_fs_root(&canonical) {
        return None;
    }
    if is_profile_or_top_level_profile_dir(&canonical, user_profile) {
        return None;
    }
    if !expected_leaf_names.is_empty() {
        let leaf = canonical
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_ascii_lowercase())?;
        if !expected_leaf_names
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(&leaf))
        {
            return None;
        }
    }
    if !allowed_ancestors.is_empty() {
        let inside_known = allowed_ancestors.iter().any(|anc| {
            fs::canonicalize(anc)
                .ok()
                .is_some_and(|anc_canon| path_starts_with_canonical(&canonical, &anc_canon))
        });
        if !inside_known {
            return None;
        }
    }
    Some(canonical)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn validate_user_temp_root(
    candidate: &Path,
    user_profile: Option<&Path>,
    local_app_data: Option<&Path>,
) -> Option<PathBuf> {
    let ancestors: Vec<PathBuf> = local_app_data
        .map(|p| vec![p.to_path_buf()])
        .unwrap_or_default();
    validate_clean_root(candidate, &["temp", "tmp"], &ancestors, user_profile)
}

/// Vérifie par descripteur (Windows) ou métadonnées sans suivi (Unix) qu'une entrée n'est pas
/// devenue un lien/jonction et reste strictement à l'intérieur de `canonical_root` (anti-TOCTOU).
#[cfg(windows)]
pub(crate) fn verify_entry_no_reparse_inside(path: &Path, canonical_root: &Path) -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, GetFileInformationByHandle, GetFinalPathNameByHandleW, OPEN_EXISTING,
    };

    let wide: Vec<u16> = OsStr::new(path).encode_wide().chain(Some(0)).collect();
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null_mut(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return false;
    }

    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let info_ok = unsafe { GetFileInformationByHandle(handle, &mut info) } != 0;
    if !info_ok || crate::fs_guard::is_reparse_point_attr(info.dwFileAttributes) {
        unsafe { CloseHandle(handle) };
        return false;
    }

    let mut buf = vec![0u16; 1024];
    let len = unsafe { GetFinalPathNameByHandleW(handle, buf.as_mut_ptr(), buf.len() as u32, 0) };
    unsafe { CloseHandle(handle) };
    if len == 0 || (len as usize) >= buf.len() {
        return false;
    }
    let final_path = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
    path_starts_with_canonical(&final_path, canonical_root)
}

#[cfg(not(windows))]
pub(crate) fn verify_entry_no_reparse_inside(path: &Path, canonical_root: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if is_symlink_or_reparse(&meta) {
        return false;
    }
    fs::canonicalize(path)
        .ok()
        .is_some_and(|canon| path_starts_with_canonical(&canon, canonical_root))
}

fn is_old_enough(meta: &fs::Metadata, min_age_secs: Option<u64>) -> bool {
    let Some(min_secs) = min_age_secs else {
        return true;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    let Ok(elapsed) = SystemTime::now().duration_since(modified) else {
        return false;
    };
    elapsed.as_secs() >= min_secs
}

fn is_excluded_top_entry(name: &str, excluded_prefixes: &[&str]) -> bool {
    let lower = name.to_ascii_lowercase();
    excluded_prefixes
        .iter()
        .any(|prefix| lower.starts_with(&prefix.to_ascii_lowercase()))
}

fn matches_file_prefixes(name: &str, prefixes: &[&str]) -> bool {
    if prefixes.is_empty() {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    prefixes
        .iter()
        .any(|prefix| lower.starts_with(&prefix.to_ascii_lowercase()))
}

#[derive(Default)]
struct MeasureStats {
    bytes: u64,
    files: usize,
    visited: usize,
}

fn measure_subtree(
    path: &Path,
    depth: usize,
    max_depth: usize,
    min_age_secs: Option<u64>,
    stats: &mut MeasureStats,
) {
    if depth > max_depth || stats.visited >= MAX_WALK_FILES {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if is_symlink_or_reparse(&meta) {
        return;
    }
    stats.visited += 1;
    if meta.is_file() {
        if !is_old_enough(&meta, min_age_secs) {
            return;
        }
        stats.bytes = stats.bytes.saturating_add(meta.len());
        stats.files += 1;
        return;
    }
    if !meta.is_dir() || depth >= max_depth {
        return;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        if stats.visited >= MAX_WALK_FILES {
            break;
        }
        measure_subtree(&entry.path(), depth + 1, max_depth, min_age_secs, stats);
    }
}

fn scan_directory_target(
    paths: &[PathBuf],
    file_prefixes: &[&str],
    excluded_top_prefixes: &[&str],
    min_age_secs: Option<u64>,
    max_depth: usize,
) -> (u64, usize, bool, Vec<CleanSampleEntry>) {
    let mut total_bytes = 0u64;
    let mut total_files = 0usize;
    let mut available = false;
    let mut samples: Vec<CleanSampleEntry> = Vec::new();
    let mut visited = 0usize;

    for root in paths {
        let Ok(root_meta) = fs::symlink_metadata(root) else {
            continue;
        };
        if !root_meta.is_dir() || is_symlink_or_reparse(&root_meta) {
            continue;
        }
        available = true;

        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            if visited >= MAX_WALK_FILES {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if is_excluded_top_entry(&name, excluded_top_prefixes) {
                continue;
            }
            let entry_path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&entry_path) else {
                continue;
            };
            if is_symlink_or_reparse(&meta) {
                continue;
            }
            if !file_prefixes.is_empty()
                && (!meta.is_file() || !matches_file_prefixes(&name, file_prefixes))
            {
                continue;
            }
            if meta.is_dir() && max_depth == 0 {
                continue;
            }

            let mut stats = MeasureStats {
                visited,
                ..MeasureStats::default()
            };
            measure_subtree(&entry_path, 0, max_depth, min_age_secs, &mut stats);
            visited = stats.visited;

            total_bytes = total_bytes.saturating_add(stats.bytes);
            total_files = total_files.saturating_add(stats.files);

            if stats.bytes > 0 {
                samples.push(CleanSampleEntry {
                    name,
                    size_bytes: stats.bytes,
                    is_dir: meta.is_dir(),
                });
            }
        }
    }

    samples.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.name.cmp(&b.name))
    });
    samples.truncate(MAX_SAMPLE_ENTRIES);

    (total_bytes, total_files, available, samples)
}

#[derive(Default)]
struct CleanStats {
    freed_bytes: u64,
    removed_count: usize,
    skipped_count: usize,
}

fn remove_entry_safely(
    path: &Path,
    canonical_root: &Path,
    depth: usize,
    max_depth: usize,
    min_age_secs: Option<u64>,
    stats: &mut CleanStats,
) {
    if depth > max_depth {
        stats.skipped_count += 1;
        return;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if is_symlink_or_reparse(&meta) || !verify_entry_no_reparse_inside(path, canonical_root) {
        stats.skipped_count += 1;
        return;
    }
    if meta.is_file() {
        if !is_old_enough(&meta, min_age_secs) {
            stats.skipped_count += 1;
            return;
        }
        let len = meta.len();
        match fs::remove_file(path) {
            Ok(()) => {
                stats.freed_bytes = stats.freed_bytes.saturating_add(len);
                stats.removed_count += 1;
            }
            Err(_) => {
                stats.skipped_count += 1;
            }
        }
        return;
    }
    if meta.is_dir() {
        if depth >= max_depth {
            stats.skipped_count += 1;
            return;
        }
        if let Ok(children) = fs::read_dir(path) {
            for child in children.flatten() {
                remove_entry_safely(
                    &child.path(),
                    canonical_root,
                    depth + 1,
                    max_depth,
                    min_age_secs,
                    stats,
                );
            }
        } else {
            stats.skipped_count += 1;
            return;
        }
        // Re-vérifie qu'il ne s'agit pas d'un reparse point avant suppression du sous-dossier vide.
        if verify_entry_no_reparse_inside(path, canonical_root) {
            let _ = fs::remove_dir(path);
        }
    }
}

fn clean_directory_target(
    paths: &[PathBuf],
    file_prefixes: &[&str],
    excluded_top_prefixes: &[&str],
    min_age_secs: Option<u64>,
    max_depth: usize,
) -> CleanStats {
    let mut stats = CleanStats::default();
    for root in paths {
        let Ok(root_meta) = fs::symlink_metadata(root) else {
            continue;
        };
        if !root_meta.is_dir() || is_symlink_or_reparse(&root_meta) {
            continue;
        }
        let Ok(canonical_root) = fs::canonicalize(root) else {
            continue;
        };
        let Ok(entries) = fs::read_dir(&canonical_root) else {
            stats.skipped_count += 1;
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if is_excluded_top_entry(&name, excluded_top_prefixes) {
                continue;
            }
            let entry_path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&entry_path) else {
                continue;
            };
            if is_symlink_or_reparse(&meta) {
                stats.skipped_count += 1;
                continue;
            }
            if !file_prefixes.is_empty()
                && (!meta.is_file() || !matches_file_prefixes(&name, file_prefixes))
            {
                continue;
            }
            if meta.is_dir() && max_depth == 0 {
                stats.skipped_count += 1;
                continue;
            }
            remove_entry_safely(
                &entry_path,
                &canonical_root,
                0,
                max_depth,
                min_age_secs,
                &mut stats,
            );
        }
    }
    stats
}

#[cfg(windows)]
fn query_windows_recycle_bin() -> (u64, usize, bool) {
    use windows_sys::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};

    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    let hr = unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info) };
    if hr == 0 {
        let bytes = info.i64Size.max(0) as u64;
        let items = info.i64NumItems.max(0) as usize;
        (bytes, items, true)
    } else {
        (0, 0, false)
    }
}

#[cfg(windows)]
fn empty_windows_recycle_bin() -> Result<(u64, usize), String> {
    use windows_sys::Win32::UI::Shell::{
        SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW,
    };

    let (before_bytes, before_items, _) = query_windows_recycle_bin();
    if before_items == 0 && before_bytes == 0 {
        return Ok((0, 0));
    }
    let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    let hr = unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), flags) };
    // E_UNEXPECTED (0x8000FFFF) peut être renvoyé si la Corbeille est déjà vide.
    if hr == 0 || hr == -2147418113i32 {
        Ok((before_bytes, before_items))
    } else {
        Err(format!(
            "Impossible de vider la Corbeille (code 0x{:08X}).",
            hr as u32
        ))
    }
}

#[cfg(windows)]
fn default_targets() -> Vec<CleanTargetSpec> {
    let mut specs = Vec::new();
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let user_profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    let elevated = is_elevated();

    let raw_user_temp = std::env::temp_dir();
    let validated_user_temp = validate_user_temp_root(
        &raw_user_temp,
        user_profile.as_deref(),
        local_app_data.as_deref(),
    );
    let user_temp_paths = validated_user_temp.into_iter().collect::<Vec<_>>();
    let user_temp_valid = !user_temp_paths.is_empty();
    specs.push(CleanTargetSpec {
        id: "user_temp",
        group: CleanCategoryGroup::System,
        label: "Fichiers temporaires utilisateur",
        description: if user_temp_valid {
            "Fichiers temporaires modifiés depuis plus de 24 h dans %TEMP% (les fichiers récents ou utilisés sont ignorés)."
        } else {
            "Désactivé par sécurité : %TEMP% ne pointe pas vers un sous-dossier Temp valide du profil local."
        },
        display_path: raw_user_temp.to_string_lossy().to_string(),
        requires_admin: false,
        default_selected: user_temp_valid,
        kind: TargetKind::DirectoryContents {
            paths: user_temp_paths,
            file_prefixes: &[],
            excluded_top_prefixes: &[],
            min_age_secs: Some(USER_TEMP_MIN_AGE_SECS),
            max_depth: MAX_WALK_DEPTH,
        },
    });

    if let Some(ref local) = local_app_data {
        let explorer_dir = local.join("Microsoft").join("Windows").join("Explorer");
        let explorer_paths = validate_clean_root(
            &explorer_dir,
            &["explorer"],
            std::slice::from_ref(local),
            user_profile.as_deref(),
        )
        .into_iter()
        .collect();
        specs.push(CleanTargetSpec {
            id: "explorer_thumbnails",
            group: CleanCategoryGroup::System,
            label: "Cache des miniatures Explorer",
            description: "Fichiers thumbcache_*.db et iconcache_*.db recréés automatiquement par l'Explorateur Windows.",
            display_path: explorer_dir.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: true,
            kind: TargetKind::DirectoryContents {
                paths: explorer_paths,
                file_prefixes: &["thumbcache_", "iconcache_"],
                excluded_top_prefixes: &[],
                min_age_secs: None,
                max_depth: 0,
            },
        });

        let wer_archive = local
            .join("Microsoft")
            .join("Windows")
            .join("WER")
            .join("ReportArchive");
        let wer_queue = local
            .join("Microsoft")
            .join("Windows")
            .join("WER")
            .join("ReportQueue");
        let wer_paths: Vec<PathBuf> = [
            validate_clean_root(
                &wer_archive,
                &["reportarchive"],
                std::slice::from_ref(local),
                user_profile.as_deref(),
            ),
            validate_clean_root(
                &wer_queue,
                &["reportqueue"],
                std::slice::from_ref(local),
                user_profile.as_deref(),
            ),
        ]
        .into_iter()
        .flatten()
        .collect();
        specs.push(CleanTargetSpec {
            id: "wer_reports",
            group: CleanCategoryGroup::System,
            label: "Rapports d'erreurs Windows (WER)",
            description: "Anciens rapports de plantage archivés par Windows Error Reporting.",
            display_path: local
                .join("Microsoft")
                .join("Windows")
                .join("WER")
                .to_string_lossy()
                .to_string(),
            requires_admin: false,
            default_selected: true,
            kind: TargetKind::DirectoryContents {
                paths: wer_paths,
                file_prefixes: &[],
                excluded_top_prefixes: &[],
                min_age_secs: None,
                max_depth: MAX_WALK_DEPTH,
            },
        });
    }

    specs.push(CleanTargetSpec {
        id: "recycle_bin",
        group: CleanCategoryGroup::System,
        label: "Corbeille Windows",
        description: "Vide définitivement les fichiers déjà présents dans la Corbeille. Décoché par défaut.",
        display_path: "Corbeille Windows".to_string(),
        requires_admin: false,
        default_selected: false,
        kind: TargetKind::WindowsRecycleBin,
    });

    if let Some(ref local) = local_app_data {
        let npm_cache = local.join("npm-cache");
        let npm_paths = validate_clean_root(
            &npm_cache,
            &["npm-cache"],
            std::slice::from_ref(local),
            user_profile.as_deref(),
        )
        .into_iter()
        .collect();
        specs.push(CleanTargetSpec {
            id: "npm_cache",
            group: CleanCategoryGroup::Dev,
            label: "Cache npm",
            description: "Paquets téléchargés en cache par Node.js / npm (re-téléchargés au besoin).",
            display_path: npm_cache.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: false,
            kind: TargetKind::DirectoryContents {
                paths: npm_paths,
                file_prefixes: &[],
                excluded_top_prefixes: &[],
                min_age_secs: None,
                max_depth: MAX_WALK_DEPTH,
            },
        });

        let pip_cache = local.join("pip").join("Cache");
        let pip_paths = validate_clean_root(
            &pip_cache,
            &["cache"],
            std::slice::from_ref(local),
            user_profile.as_deref(),
        )
        .into_iter()
        .collect();
        specs.push(CleanTargetSpec {
            id: "pip_cache",
            group: CleanCategoryGroup::Dev,
            label: "Cache pip (Python)",
            description: "Archives wheel et sources Python mises en cache par pip.",
            display_path: pip_cache.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: false,
            kind: TargetKind::DirectoryContents {
                paths: pip_paths,
                file_prefixes: &[],
                excluded_top_prefixes: &[],
                min_age_secs: None,
                max_depth: MAX_WALK_DEPTH,
            },
        });
    }

    if let Some(ref profile) = user_profile {
        let cargo_cache = profile.join(".cargo").join("registry").join("cache");
        let cargo_paths = validate_clean_root(
            &cargo_cache,
            &["cache"],
            std::slice::from_ref(profile),
            Some(profile),
        )
        .into_iter()
        .collect();
        specs.push(CleanTargetSpec {
            id: "cargo_cache",
            group: CleanCategoryGroup::Dev,
            label: "Cache Cargo (archives crates)",
            description: "Archives .crate téléchargées par Cargo (re-téléchargées automatiquement lors d'un build).",
            display_path: cargo_cache.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: false,
            kind: TargetKind::DirectoryContents {
                paths: cargo_paths,
                file_prefixes: &[],
                excluded_top_prefixes: &[],
                min_age_secs: None,
                max_depth: MAX_WALK_DEPTH,
            },
        });
    }

    let win_temp = system_root.join("Temp");
    let win_temp_paths = validate_clean_root(
        &win_temp,
        &["temp"],
        std::slice::from_ref(&system_root),
        user_profile.as_deref(),
    )
    .into_iter()
    .collect();
    specs.push(CleanTargetSpec {
        id: "windows_temp",
        group: CleanCategoryGroup::System,
        label: "Temporaires système (Windows\\Temp)",
        description: if elevated {
            "Mode administrateur : par sécurité, seuls les fichiers directs de Windows\\Temp sont nettoyés (sans descendre dans les sous-dossiers)."
        } else {
            "Fichiers temporaires système. Certains fichiers peuvent nécessiter des droits administrateur."
        },
        display_path: win_temp.to_string_lossy().to_string(),
        requires_admin: true,
        default_selected: false,
        kind: TargetKind::DirectoryContents {
            paths: win_temp_paths,
            file_prefixes: &[],
            excluded_top_prefixes: &[],
            min_age_secs: Some(USER_TEMP_MIN_AGE_SECS),
            // En administrateur, ne jamais descendre dans les sous-dossiers de Windows\Temp (MOK-98).
            max_depth: if elevated { 0 } else { MAX_WALK_DEPTH },
        },
    });

    let wu_download = system_root.join("SoftwareDistribution").join("Download");
    let wu_paths = validate_clean_root(
        &wu_download,
        &["download"],
        std::slice::from_ref(&system_root),
        user_profile.as_deref(),
    )
    .into_iter()
    .collect();
    specs.push(CleanTargetSpec {
        id: "windows_update_cache",
        group: CleanCategoryGroup::System,
        label: "Cache de téléchargement Windows Update",
        description: "Anciens fichiers téléchargés par Windows Update (droits administrateur requis).",
        display_path: wu_download.to_string_lossy().to_string(),
        requires_admin: true,
        default_selected: false,
        kind: TargetKind::DirectoryContents {
            paths: wu_paths,
            file_prefixes: &[],
            excluded_top_prefixes: &[],
            min_age_secs: None,
            max_depth: MAX_WALK_DEPTH,
        },
    });

    specs
}

#[cfg(target_os = "macos")]
fn default_targets() -> Vec<CleanTargetSpec> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    let library = home.join("Library");
    let caches = library.join("Caches");
    let logs = library.join("Logs");
    let trash = home.join(".Trash");
    let homebrew_cache = caches.join("Homebrew");
    let npm_cache = home.join(".npm").join("_cacache");
    let pip_cache = caches.join("pip");
    let cargo_cache = home.join(".cargo").join("registry").join("cache");
    let xcode_derived = library.join("Developer").join("Xcode").join("DerivedData");

    let valid_dir = |p: &Path, leaf: &[&str]| -> Vec<PathBuf> {
        validate_clean_root(p, leaf, std::slice::from_ref(&home), Some(&home))
            .into_iter()
            .collect()
    };
    let trash_paths: Vec<PathBuf> = fs::symlink_metadata(&trash)
        .ok()
        .filter(|m| m.is_dir() && !is_symlink_or_reparse(m))
        .and_then(|_| fs::canonicalize(&trash).ok())
        .into_iter()
        .collect();

    vec![
        CleanTargetSpec {
            id: "macos_user_caches",
            group: CleanCategoryGroup::System,
            label: "Caches applicatifs utilisateur",
            description: "Caches tiers dans ~/Library/Caches (exclut com.apple.*, com.mokuro.*, les navigateurs et les caches dev dédiés).",
            display_path: caches.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: true,
            kind: TargetKind::DirectoryContents {
                paths: valid_dir(&caches, &["caches"]),
                file_prefixes: &[],
                excluded_top_prefixes: &[
                    "com.apple.",
                    "com.mokuro.",
                    "homebrew",
                    "pip",
                    "cloudkit",
                    "familycircled",
                    // Navigateurs : nettoyés à part, avec contrôle de ceux qui sont ouverts.
                    "google",
                    "microsoft edge",
                    "bravesoftware",
                    "com.operasoftware.",
                    "firefox",
                    "mozilla",
                ],
                min_age_secs: None,
                max_depth: MAX_WALK_DEPTH,
            },
        },
        CleanTargetSpec {
            id: "macos_user_logs",
            group: CleanCategoryGroup::System,
            label: "Journaux applicatifs (~/Library/Logs)",
            description: "Anciens fichiers de journaux applicatifs dans ~/Library/Logs.",
            display_path: logs.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: true,
            kind: TargetKind::DirectoryContents {
                paths: valid_dir(&logs, &["logs"]),
                file_prefixes: &[],
                excluded_top_prefixes: &[],
                min_age_secs: None,
                max_depth: MAX_WALK_DEPTH,
            },
        },
        CleanTargetSpec {
            id: "recycle_bin",
            group: CleanCategoryGroup::System,
            label: "Corbeille macOS (~/.Trash)",
            description: "Vide définitivement les fichiers déjà présents dans la Corbeille. Décoché par défaut.",
            display_path: trash.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: false,
            kind: TargetKind::DirectoryContents {
                paths: trash_paths,
                file_prefixes: &[],
                excluded_top_prefixes: &[],
                min_age_secs: None,
                max_depth: MAX_WALK_DEPTH,
            },
        },
        CleanTargetSpec {
            id: "homebrew_cache",
            group: CleanCategoryGroup::Dev,
            label: "Cache Homebrew",
            description: "Archives téléchargées par Homebrew dans ~/Library/Caches/Homebrew.",
            display_path: homebrew_cache.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: false,
            kind: TargetKind::DirectoryContents {
                paths: valid_dir(&homebrew_cache, &["homebrew"]),
                file_prefixes: &[],
                excluded_top_prefixes: &[],
                min_age_secs: None,
                max_depth: MAX_WALK_DEPTH,
            },
        },
        CleanTargetSpec {
            id: "npm_cache",
            group: CleanCategoryGroup::Dev,
            label: "Cache npm",
            description: "Paquets mis en cache par Node.js / npm (~/.npm/_cacache).",
            display_path: npm_cache.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: false,
            kind: TargetKind::DirectoryContents {
                paths: valid_dir(&npm_cache, &["_cacache"]),
                file_prefixes: &[],
                excluded_top_prefixes: &[],
                min_age_secs: None,
                max_depth: MAX_WALK_DEPTH,
            },
        },
        CleanTargetSpec {
            id: "pip_cache",
            group: CleanCategoryGroup::Dev,
            label: "Cache pip (Python)",
            description: "Archives wheel et sources Python mises en cache par pip.",
            display_path: pip_cache.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: false,
            kind: TargetKind::DirectoryContents {
                paths: valid_dir(&pip_cache, &["pip"]),
                file_prefixes: &[],
                excluded_top_prefixes: &[],
                min_age_secs: None,
                max_depth: MAX_WALK_DEPTH,
            },
        },
        CleanTargetSpec {
            id: "cargo_cache",
            group: CleanCategoryGroup::Dev,
            label: "Cache Cargo (archives crates)",
            description: "Archives .crate téléchargées par Cargo (~/.cargo/registry/cache).",
            display_path: cargo_cache.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: false,
            kind: TargetKind::DirectoryContents {
                paths: valid_dir(&cargo_cache, &["cache"]),
                file_prefixes: &[],
                excluded_top_prefixes: &[],
                min_age_secs: None,
                max_depth: MAX_WALK_DEPTH,
            },
        },
        CleanTargetSpec {
            id: "xcode_derived_data",
            group: CleanCategoryGroup::Dev,
            label: "Xcode DerivedData",
            description: "Artefacts de compilation intermédiaires Xcode (recompilés automatiquement).",
            display_path: xcode_derived.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: false,
            kind: TargetKind::DirectoryContents {
                paths: valid_dir(&xcode_derived, &["deriveddata"]),
                file_prefixes: &[],
                excluded_top_prefixes: &[],
                min_age_secs: None,
                max_depth: MAX_WALK_DEPTH,
            },
        },
    ]
}

#[cfg(not(any(windows, target_os = "macos")))]
fn default_targets() -> Vec<CleanTargetSpec> {
    Vec::new()
}

fn scan_with_targets(targets: &[CleanTargetSpec]) -> SystemCleanReport {
    let mut categories = Vec::with_capacity(targets.len());
    let mut total_bytes = 0u64;
    let mut total_files = 0usize;

    for spec in targets {
        let (size_bytes, file_count, available, sample_entries) = match &spec.kind {
            TargetKind::DirectoryContents {
                paths,
                file_prefixes,
                excluded_top_prefixes,
                min_age_secs,
                max_depth,
            } => scan_directory_target(
                paths,
                file_prefixes,
                excluded_top_prefixes,
                *min_age_secs,
                *max_depth,
            ),
            TargetKind::WindowsRecycleBin => {
                #[cfg(windows)]
                {
                    let (b, c, ok) = query_windows_recycle_bin();
                    (b, c, ok, Vec::new())
                }
                #[cfg(not(windows))]
                {
                    (0, 0, false, Vec::new())
                }
            }
        };

        total_bytes = total_bytes.saturating_add(size_bytes);
        total_files = total_files.saturating_add(file_count);

        categories.push(CleanCategorySummary {
            id: spec.id.to_string(),
            group: spec.group,
            label: spec.label.to_string(),
            description: spec.description.to_string(),
            path: spec.display_path.clone(),
            size_bytes,
            file_count,
            available,
            requires_admin: spec.requires_admin,
            default_selected: spec.default_selected,
            sample_entries,
        });
    }

    SystemCleanReport {
        categories,
        total_bytes,
        total_files,
        scanned_at_ms: now_epoch_ms(),
        running_as_admin: is_elevated(),
    }
}

fn execute_with_targets(
    targets: &[CleanTargetSpec],
    requested_ids: &[String],
) -> Result<SystemCleanExecutionReport, String> {
    if requested_ids.is_empty() {
        return Err("Aucune catégorie sélectionnée pour le nettoyage.".to_string());
    }

    let allowed: HashSet<&str> = targets.iter().map(|t| t.id).collect();
    for id in requested_ids {
        if !allowed.contains(id.as_str()) {
            return Err(format!("Catégorie de nettoyage inconnue ou refusée : {id}"));
        }
    }

    let mut seen = HashSet::new();
    let mut results = Vec::new();
    let mut total_freed_bytes = 0u64;
    let mut total_removed_count = 0usize;
    let mut total_skipped_count = 0usize;

    for id in requested_ids {
        if !seen.insert(id.as_str()) {
            continue;
        }
        let Some(spec) = targets.iter().find(|t| t.id == id.as_str()) else {
            continue;
        };

        let exec = match &spec.kind {
            TargetKind::DirectoryContents {
                paths,
                file_prefixes,
                excluded_top_prefixes,
                min_age_secs,
                max_depth,
            } => {
                let stats = clean_directory_target(
                    paths,
                    file_prefixes,
                    excluded_top_prefixes,
                    *min_age_secs,
                    *max_depth,
                );
                CleanCategoryExecution {
                    id: spec.id.to_string(),
                    label: spec.label.to_string(),
                    freed_bytes: stats.freed_bytes,
                    removed_count: stats.removed_count,
                    skipped_count: stats.skipped_count,
                    error: None,
                }
            }
            TargetKind::WindowsRecycleBin => {
                #[cfg(windows)]
                match empty_windows_recycle_bin() {
                    Ok((freed, removed)) => CleanCategoryExecution {
                        id: spec.id.to_string(),
                        label: spec.label.to_string(),
                        freed_bytes: freed,
                        removed_count: removed,
                        skipped_count: 0,
                        error: None,
                    },
                    Err(err) => CleanCategoryExecution {
                        id: spec.id.to_string(),
                        label: spec.label.to_string(),
                        freed_bytes: 0,
                        removed_count: 0,
                        skipped_count: 0,
                        error: Some(err),
                    },
                }
                #[cfg(not(windows))]
                CleanCategoryExecution {
                    id: spec.id.to_string(),
                    label: spec.label.to_string(),
                    freed_bytes: 0,
                    removed_count: 0,
                    skipped_count: 0,
                    error: Some("Corbeille Windows indisponible sur cette plateforme.".to_string()),
                }
            }
        };

        total_freed_bytes = total_freed_bytes.saturating_add(exec.freed_bytes);
        total_removed_count = total_removed_count.saturating_add(exec.removed_count);
        total_skipped_count = total_skipped_count.saturating_add(exec.skipped_count);
        results.push(exec);
    }

    Ok(SystemCleanExecutionReport {
        results,
        total_freed_bytes,
        total_removed_count,
        total_skipped_count,
    })
}

/// Analyse toutes les catégories de nettoyage système autorisées sur la plateforme courante.
pub fn scan_system_clean() -> SystemCleanReport {
    let targets = default_targets();
    scan_with_targets(&targets)
}

/// Nettoie uniquement les catégories explicitement demandées (validées contre la liste blanche).
pub fn execute_system_clean(category_ids: &[String]) -> Result<SystemCleanExecutionReport, String> {
    let targets = default_targets();
    execute_with_targets(&targets, category_ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mokuro-sysclean-{tag}-{}-{}",
            std::process::id(),
            now_epoch_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn scans_and_cleans_directory_contents_while_keeping_root_and_protected_prefixes() {
        let root = temp_test_dir("basic");
        fs::write(root.join("junk.tmp"), vec![b'a'; 1024]).unwrap();
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::write(root.join("nested").join("cache.bin"), vec![b'b'; 2048]).unwrap();
        fs::create_dir_all(root.join("com.apple.Safari")).unwrap();
        fs::write(
            root.join("com.apple.Safari").join("keep.db"),
            vec![b'c'; 512],
        )
        .unwrap();
        fs::create_dir_all(root.join("com.mokuro.app")).unwrap();
        fs::write(
            root.join("com.mokuro.app").join("icon.png"),
            vec![b'd'; 256],
        )
        .unwrap();

        let targets = vec![CleanTargetSpec {
            id: "test_cache",
            group: CleanCategoryGroup::System,
            label: "Cache test",
            description: "desc",
            display_path: root.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: true,
            kind: TargetKind::DirectoryContents {
                paths: vec![root.clone()],
                file_prefixes: &[],
                excluded_top_prefixes: &["com.apple.", "com.mokuro."],
                min_age_secs: None,
                max_depth: MAX_WALK_DEPTH,
            },
        }];

        let report = scan_with_targets(&targets);
        assert_eq!(report.categories.len(), 1);
        assert_eq!(report.total_bytes, 3072);
        assert_eq!(report.total_files, 2);
        assert!(report.categories[0].available);

        let exec = execute_with_targets(&targets, &["test_cache".to_string()]).unwrap();
        assert_eq!(exec.total_freed_bytes, 3072);
        assert_eq!(exec.total_removed_count, 2);
        assert!(
            root.exists(),
            "la racine du cache ne doit jamais être supprimée"
        );
        assert!(!root.join("junk.tmp").exists());
        assert!(!root.join("nested").exists());
        assert!(root.join("com.apple.Safari").join("keep.db").exists());
        assert!(root.join("com.mokuro.app").join("icon.png").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn respects_file_prefix_whitelist_for_thumbnail_caches() {
        let root = temp_test_dir("prefixes");
        fs::write(root.join("thumbcache_256.db"), vec![b'x'; 400]).unwrap();
        fs::write(root.join("iconcache_32.db"), vec![b'y'; 600]).unwrap();
        fs::write(root.join("important.dat"), vec![b'z'; 900]).unwrap();

        let targets = vec![CleanTargetSpec {
            id: "thumbs",
            group: CleanCategoryGroup::System,
            label: "Miniatures",
            description: "desc",
            display_path: root.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: true,
            kind: TargetKind::DirectoryContents {
                paths: vec![root.clone()],
                file_prefixes: &["thumbcache_", "iconcache_"],
                excluded_top_prefixes: &[],
                min_age_secs: None,
                max_depth: 0,
            },
        }];

        let report = scan_with_targets(&targets);
        assert_eq!(report.total_bytes, 1000);
        assert_eq!(report.total_files, 2);

        let exec = execute_with_targets(&targets, &["thumbs".to_string()]).unwrap();
        assert_eq!(exec.total_freed_bytes, 1000);
        assert!(!root.join("thumbcache_256.db").exists());
        assert!(!root.join("iconcache_32.db").exists());
        assert!(root.join("important.dat").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_unknown_or_empty_category_ids() {
        let targets = default_targets();
        assert!(execute_with_targets(&targets, &[]).is_err());
        assert!(execute_with_targets(&targets, &["../evil".to_string()]).is_err());
    }

    #[test]
    fn rejects_arbitrary_profile_or_drive_root_as_user_temp() {
        let sandbox = temp_test_dir("validate-temp");
        let profile = sandbox.join("Alice");
        let local = profile.join("AppData").join("Local");
        let valid_temp = local.join("Temp");
        let random_dir = sandbox.join("MesDonnees");
        let docs_dir = profile.join("Documents");
        fs::create_dir_all(&valid_temp).unwrap();
        fs::create_dir_all(&random_dir).unwrap();
        fs::create_dir_all(&docs_dir).unwrap();

        // 1. Dossier quelconque -> refusé
        assert!(validate_user_temp_root(&random_dir, Some(&profile), Some(&local)).is_none());
        // 2. Profil utilisateur -> refusé
        assert!(validate_user_temp_root(&profile, Some(&profile), Some(&local)).is_none());
        // 3. Dossier direct du profil (Documents) -> refusé
        assert!(validate_user_temp_root(&docs_dir, Some(&profile), Some(&local)).is_none());
        // 4. Racine de lecteur / système -> refusée
        let drive_root = if cfg!(windows) {
            Path::new(r"C:\")
        } else {
            Path::new("/")
        };
        assert!(validate_user_temp_root(drive_root, Some(&profile), Some(&local)).is_none());
        // 5. Sous-dossier Temp légitime dans AppData\Local -> accepté
        assert!(validate_user_temp_root(&valid_temp, Some(&profile), Some(&local)).is_some());

        let _ = fs::remove_dir_all(&sandbox);
    }

    #[test]
    fn enforces_age_threshold_and_zero_depth_rule_for_admin_windows_temp() {
        let root = temp_test_dir("age-depth");
        fs::write(root.join("fresh.tmp"), vec![b'f'; 512]).unwrap();
        fs::create_dir_all(root.join("subdir")).unwrap();
        fs::write(root.join("subdir").join("nested.tmp"), vec![b'n'; 512]).unwrap();

        // Avec seuil 24 h : le fichier fraîchement créé est préservé.
        let targets_age = vec![CleanTargetSpec {
            id: "user_temp",
            group: CleanCategoryGroup::System,
            label: "Temp",
            description: "desc",
            display_path: root.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: true,
            kind: TargetKind::DirectoryContents {
                paths: vec![root.clone()],
                file_prefixes: &[],
                excluded_top_prefixes: &[],
                min_age_secs: Some(USER_TEMP_MIN_AGE_SECS),
                max_depth: MAX_WALK_DEPTH,
            },
        }];
        let exec_age = execute_with_targets(&targets_age, &["user_temp".to_string()]).unwrap();
        assert_eq!(exec_age.total_removed_count, 0);
        assert!(root.join("fresh.tmp").exists());

        // En mode admin (max_depth = 0) sans seuil d'âge : seul le fichier direct est retiré,
        // le sous-dossier et son contenu restent intacts.
        let targets_admin = vec![CleanTargetSpec {
            id: "windows_temp",
            group: CleanCategoryGroup::System,
            label: "WinTemp",
            description: "desc",
            display_path: root.to_string_lossy().to_string(),
            requires_admin: true,
            default_selected: false,
            kind: TargetKind::DirectoryContents {
                paths: vec![root.clone()],
                file_prefixes: &[],
                excluded_top_prefixes: &[],
                min_age_secs: None,
                max_depth: 0,
            },
        }];
        let exec_admin =
            execute_with_targets(&targets_admin, &["windows_temp".to_string()]).unwrap();
        assert_eq!(exec_admin.total_removed_count, 1);
        assert!(!root.join("fresh.tmp").exists());
        assert!(root.join("subdir").join("nested.tmp").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn never_follows_symlink_root_or_nested_symlink_dir() {
        use std::os::unix::fs::symlink;
        let sandbox = temp_test_dir("symlinks");
        let victim = sandbox.join("victim");
        fs::create_dir_all(&victim).unwrap();
        fs::write(victim.join("secret.txt"), b"keep me").unwrap();

        // 1. Racine de cache remplacée par un lien symbolique
        let fake_root = sandbox.join("Cache");
        symlink(&victim, &fake_root).unwrap();
        let stats_root = clean_directory_target(&[fake_root], &[], &[], None, MAX_WALK_DEPTH);
        assert_eq!(stats_root.removed_count, 0);
        assert!(victim.join("secret.txt").exists());

        // 2. Sous-dossier remplacé par un lien symbolique
        let real_root = sandbox.join("RealCache");
        fs::create_dir_all(&real_root).unwrap();
        symlink(&victim, real_root.join("sub")).unwrap();
        let stats_sub = clean_directory_target(&[real_root], &[], &[], None, MAX_WALK_DEPTH);
        assert_eq!(stats_sub.removed_count, 0);
        assert!(victim.join("secret.txt").exists());

        let _ = fs::remove_dir_all(&sandbox);
    }

    #[cfg(windows)]
    #[test]
    fn never_follows_ntfs_junction_root_or_nested_junction() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let sandbox = temp_test_dir("junctions");
        let victim = sandbox.join("victim");
        fs::create_dir_all(&victim).unwrap();
        fs::write(victim.join("secret.txt"), b"keep me").unwrap();

        // 1. Racine remplacée par une jonction NTFS (`mklink /J`)
        let fake_root = sandbox.join("Cache");
        let status1 = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &fake_root.to_string_lossy(),
                &victim.to_string_lossy(),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .expect("mklink /J");
        assert!(status1.success());

        let stats_root = clean_directory_target(
            std::slice::from_ref(&fake_root),
            &[],
            &[],
            None,
            MAX_WALK_DEPTH,
        );
        assert_eq!(stats_root.removed_count, 0);
        assert!(victim.join("secret.txt").exists());

        // 2. Sous-dossier remplacé par une jonction NTFS
        let real_root = sandbox.join("RealCache");
        fs::create_dir_all(&real_root).unwrap();
        let nested_junction = real_root.join("sub");
        let status2 = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &nested_junction.to_string_lossy(),
                &victim.to_string_lossy(),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .expect("mklink /J nested");
        assert!(status2.success());

        let stats_sub = clean_directory_target(
            std::slice::from_ref(&real_root),
            &[],
            &[],
            None,
            MAX_WALK_DEPTH,
        );
        assert_eq!(stats_sub.removed_count, 0);
        assert!(victim.join("secret.txt").exists());

        let _ = fs::remove_dir(&fake_root);
        let _ = fs::remove_dir(&nested_junction);
        let _ = fs::remove_dir_all(&sandbox);
    }
}
