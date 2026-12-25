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
fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_type().is_symlink() || crate::fs_guard::is_reparse_point_attr(meta.file_attributes())
}

#[cfg(not(windows))]
fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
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

fn measure_subtree(path: &Path, depth: usize, stats: &mut MeasureStats) {
    if depth > MAX_WALK_DEPTH || stats.visited >= MAX_WALK_FILES {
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
        stats.bytes = stats.bytes.saturating_add(meta.len());
        stats.files += 1;
        return;
    }
    if !meta.is_dir() {
        return;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        if stats.visited >= MAX_WALK_FILES {
            break;
        }
        measure_subtree(&entry.path(), depth + 1, stats);
    }
}

fn scan_directory_target(
    paths: &[PathBuf],
    file_prefixes: &[&str],
    excluded_top_prefixes: &[&str],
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

            let mut stats = MeasureStats {
                visited,
                ..MeasureStats::default()
            };
            measure_subtree(&entry_path, 0, &mut stats);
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

fn remove_entry_safely(path: &Path, depth: usize, stats: &mut CleanStats) {
    if depth > MAX_WALK_DEPTH {
        stats.skipped_count += 1;
        return;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if is_symlink_or_reparse(&meta) {
        stats.skipped_count += 1;
        return;
    }
    if meta.is_file() {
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
        if let Ok(children) = fs::read_dir(path) {
            for child in children.flatten() {
                remove_entry_safely(&child.path(), depth + 1, stats);
            }
        } else {
            stats.skipped_count += 1;
            return;
        }
        // Ne retire le sous-dossier que s'il est désormais vide (sinon un fichier verrouillé y reste).
        let _ = fs::remove_dir(path);
    }
}

fn clean_directory_target(
    paths: &[PathBuf],
    file_prefixes: &[&str],
    excluded_top_prefixes: &[&str],
) -> CleanStats {
    let mut stats = CleanStats::default();
    for root in paths {
        let Ok(root_meta) = fs::symlink_metadata(root) else {
            continue;
        };
        if !root_meta.is_dir() || is_symlink_or_reparse(&root_meta) {
            continue;
        }
        let Ok(entries) = fs::read_dir(root) else {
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
            remove_entry_safely(&entry_path, 0, &mut stats);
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

    let user_temp = std::env::temp_dir();
    specs.push(CleanTargetSpec {
        id: "user_temp",
        group: CleanCategoryGroup::System,
        label: "Fichiers temporaires utilisateur",
        description: "Fichiers temporaires créés par les applications dans %TEMP% (les fichiers en cours d'utilisation sont ignorés).",
        display_path: user_temp.to_string_lossy().to_string(),
        requires_admin: false,
        default_selected: true,
        kind: TargetKind::DirectoryContents {
            paths: vec![user_temp],
            file_prefixes: &[],
            excluded_top_prefixes: &[],
        },
    });

    if let Some(ref local) = local_app_data {
        let explorer_dir = local.join("Microsoft").join("Windows").join("Explorer");
        specs.push(CleanTargetSpec {
            id: "explorer_thumbnails",
            group: CleanCategoryGroup::System,
            label: "Cache des miniatures Explorer",
            description: "Fichiers thumbcache_*.db et iconcache_*.db recréés automatiquement par l'Explorateur Windows.",
            display_path: explorer_dir.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: true,
            kind: TargetKind::DirectoryContents {
                paths: vec![explorer_dir],
                file_prefixes: &["thumbcache_", "iconcache_"],
                excluded_top_prefixes: &[],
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
                paths: vec![wer_archive, wer_queue],
                file_prefixes: &[],
                excluded_top_prefixes: &[],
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
        specs.push(CleanTargetSpec {
            id: "npm_cache",
            group: CleanCategoryGroup::Dev,
            label: "Cache npm",
            description: "Paquets téléchargés en cache par Node.js / npm (re-téléchargés au besoin).",
            display_path: npm_cache.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: false,
            kind: TargetKind::DirectoryContents {
                paths: vec![npm_cache],
                file_prefixes: &[],
                excluded_top_prefixes: &[],
            },
        });

        let pip_cache = local.join("pip").join("Cache");
        specs.push(CleanTargetSpec {
            id: "pip_cache",
            group: CleanCategoryGroup::Dev,
            label: "Cache pip (Python)",
            description: "Archives wheel et sources Python mises en cache par pip.",
            display_path: pip_cache.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: false,
            kind: TargetKind::DirectoryContents {
                paths: vec![pip_cache],
                file_prefixes: &[],
                excluded_top_prefixes: &[],
            },
        });
    }

    if let Some(ref profile) = user_profile {
        let cargo_cache = profile.join(".cargo").join("registry").join("cache");
        specs.push(CleanTargetSpec {
            id: "cargo_cache",
            group: CleanCategoryGroup::Dev,
            label: "Cache Cargo (archives crates)",
            description: "Archives .crate téléchargées par Cargo (re-téléchargées automatiquement lors d'un build).",
            display_path: cargo_cache.to_string_lossy().to_string(),
            requires_admin: false,
            default_selected: false,
            kind: TargetKind::DirectoryContents {
                paths: vec![cargo_cache],
                file_prefixes: &[],
                excluded_top_prefixes: &[],
            },
        });
    }

    let win_temp = system_root.join("Temp");
    specs.push(CleanTargetSpec {
        id: "windows_temp",
        group: CleanCategoryGroup::System,
        label: "Temporaires système (Windows\\Temp)",
        description: "Fichiers temporaires système. Certains fichiers peuvent nécessiter des droits administrateur.",
        display_path: win_temp.to_string_lossy().to_string(),
        requires_admin: true,
        default_selected: false,
        kind: TargetKind::DirectoryContents {
            paths: vec![win_temp],
            file_prefixes: &[],
            excluded_top_prefixes: &[],
        },
    });

    let wu_download = system_root.join("SoftwareDistribution").join("Download");
    specs.push(CleanTargetSpec {
        id: "windows_update_cache",
        group: CleanCategoryGroup::System,
        label: "Cache de téléchargement Windows Update",
        description: "Anciens fichiers téléchargés par Windows Update (droits administrateur requis).",
        display_path: wu_download.to_string_lossy().to_string(),
        requires_admin: true,
        default_selected: false,
        kind: TargetKind::DirectoryContents {
            paths: vec![wu_download],
            file_prefixes: &[],
            excluded_top_prefixes: &[],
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
                paths: vec![caches],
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
                paths: vec![logs],
                file_prefixes: &[],
                excluded_top_prefixes: &[],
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
                paths: vec![trash],
                file_prefixes: &[],
                excluded_top_prefixes: &[],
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
                paths: vec![homebrew_cache],
                file_prefixes: &[],
                excluded_top_prefixes: &[],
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
                paths: vec![npm_cache],
                file_prefixes: &[],
                excluded_top_prefixes: &[],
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
                paths: vec![pip_cache],
                file_prefixes: &[],
                excluded_top_prefixes: &[],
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
                paths: vec![cargo_cache],
                file_prefixes: &[],
                excluded_top_prefixes: &[],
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
                paths: vec![xcode_derived],
                file_prefixes: &[],
                excluded_top_prefixes: &[],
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
            } => scan_directory_target(paths, file_prefixes, excluded_top_prefixes),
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
            } => {
                let stats = clean_directory_target(paths, file_prefixes, excluded_top_prefixes);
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
}
