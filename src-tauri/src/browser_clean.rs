//! Nettoyage sécurisé des navigateurs (caches, historique, cookies avec protection de domaines) — MOK-74.
//!
//! Architecture zéro-confiance :
//! - le frontend ne transmet jamais de chemins : uniquement des identifiants `"{browser}:{category}"`
//!   validés contre les navigateurs détectés localement ;
//! - **jamais** de modification des mots de passe (`Login Data`, `key4.db`, `logins.json`), favoris
//!   (`Bookmarks`, `places.sqlite`) ni extensions ;
//! - détection des navigateurs en cours d'exécution pour avertir des verrous SQLite ;
//! - liste d'exceptions de domaines (`keep_cookie_domains`) : tout profil dont la base de cookies
//!   contient l'un des domaines protégés est préservé automatiquement.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

const MAX_WALK_DEPTH: usize = 12;
const MAX_WALK_FILES: usize = 60_000;
/// Limite de lecture d'une base de cookies pour la détection des domaines protégés (32 Mo).
const MAX_COOKIE_SCAN_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserCleanCategoryKind {
    Cache,
    History,
    Cookies,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserCategorySummary {
    pub id: String,
    pub browser_id: String,
    pub kind: BrowserCleanCategoryKind,
    pub label: String,
    pub description: String,
    pub size_bytes: u64,
    pub file_count: usize,
    pub default_selected: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserSummary {
    pub id: String,
    pub name: String,
    pub is_running: bool,
    pub running_in_background: bool,
    pub access_limited: bool,
    pub access_note: Option<String>,
    pub profile_count: usize,
    pub total_bytes: u64,
    pub categories: Vec<BrowserCategorySummary>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseBrowserResult {
    pub browser_id: String,
    pub browser_name: String,
    pub closed: bool,
    pub still_running: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserCleanReport {
    pub browsers: Vec<BrowserSummary>,
    pub total_bytes: u64,
    pub scanned_at_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserCleanCategoryResult {
    pub id: String,
    pub label: String,
    pub freed_bytes: u64,
    pub removed_count: usize,
    pub skipped_count: usize,
    pub protected_domains: Vec<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserCleanExecutionReport {
    pub results: Vec<BrowserCleanCategoryResult>,
    pub total_freed_bytes: u64,
    pub total_removed_count: usize,
    pub total_skipped_count: usize,
}

#[derive(Debug, Clone)]
enum TargetEntry {
    /// Supprime le contenu du dossier (préserve la racine).
    DirContents(PathBuf),
    /// Supprime le fichier ciblé (avec vérification éventuelle des domaines protégés si cookie).
    File(PathBuf),
}

#[derive(Debug, Clone)]
struct BrowserCategorySpec {
    id: String,
    browser_id: String,
    kind: BrowserCleanCategoryKind,
    label: String,
    description: String,
    default_selected: bool,
    note: Option<String>,
    entries: Vec<TargetEntry>,
}

#[derive(Debug, Clone)]
struct BrowserSpec {
    id: String,
    name: String,
    process_names: &'static [&'static str],
    access_limited: bool,
    access_note: Option<String>,
    profile_count: usize,
    categories: Vec<BrowserCategorySpec>,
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

/// Vérifie qu'un chemin est un vrai dossier (jamais un lien symbolique ou une jonction NTFS — MOK-98).
fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .ok()
        .is_some_and(|meta| meta.is_dir() && !is_symlink_or_reparse(&meta))
}

/// Vérifie qu'un chemin est un vrai fichier (jamais un lien symbolique ou reparse point — MOK-98).
fn is_real_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .ok()
        .is_some_and(|meta| meta.is_file() && !is_symlink_or_reparse(&meta))
}

#[derive(Debug, Default)]
struct RunningProcessSnapshot {
    all_names: HashSet<String>,
    visible_window_names: HashSet<String>,
}

#[cfg_attr(not(windows), allow(dead_code))]
fn parse_csv_fields(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                current.push('"');
                let _ = chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if ch == ',' && !in_quotes {
            fields.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    fields.push(current);
    fields
}

#[cfg_attr(not(windows), allow(dead_code))]
fn is_meaningful_window_title(title: &str) -> bool {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    !matches!(
        lower.as_str(),
        "n/a" | "non applicable" | "olemainthreadwndname"
    )
}

#[cfg_attr(not(windows), allow(dead_code))]
fn parse_tasklist_verbose_csv(stdout: &str) -> RunningProcessSnapshot {
    let mut snapshot = RunningProcessSnapshot::default();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let fields = parse_csv_fields(trimmed);
        let Some(name_raw) = fields.first() else {
            continue;
        };
        let name = name_raw.trim().to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        snapshot.all_names.insert(name.clone());
        if let Some(window_title) = fields.last()
            && fields.len() >= 9
            && is_meaningful_window_title(window_title)
        {
            snapshot.visible_window_names.insert(name);
        }
    }
    snapshot
}

/// Détecte les noms de processus actifs en minuscules et ceux qui ont une fenêtre visible.
#[cfg(windows)]
fn running_process_snapshot() -> RunningProcessSnapshot {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    let tasklist = system_root.join("System32").join("tasklist.exe");
    let Ok(output) = Command::new(tasklist)
        .args(["/V", "/FO", "CSV", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return RunningProcessSnapshot::default();
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_tasklist_verbose_csv(&stdout)
}

#[cfg(target_os = "macos")]
fn running_process_snapshot() -> RunningProcessSnapshot {
    let Ok(output) = Command::new("/bin/ps").args(["-axo", "comm="]).output() else {
        return RunningProcessSnapshot::default();
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut snapshot = RunningProcessSnapshot::default();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(base) = Path::new(trimmed).file_name().and_then(|s| s.to_str()) {
            let lower = base.to_ascii_lowercase();
            snapshot.all_names.insert(lower.clone());
            snapshot.visible_window_names.insert(lower);
        }
    }
    snapshot
}

#[cfg(not(any(windows, target_os = "macos")))]
fn running_process_snapshot() -> RunningProcessSnapshot {
    RunningProcessSnapshot::default()
}

fn is_browser_running(running: &HashSet<String>, process_names: &[&str]) -> bool {
    process_names
        .iter()
        .any(|p| running.contains(&p.to_ascii_lowercase()))
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
struct BrowserCloseTarget {
    id: &'static str,
    name: &'static str,
    windows_exe: Option<&'static str>,
    macos_app_name: &'static str,
    process_names: &'static [&'static str],
}

/// Table blanche stricte : le frontend n'envoie qu'un identifiant connu, jamais un nom de processus.
/// Ne jamais inclure `msedgewebview2.exe` (moteur WebView2 de Mokuro).
fn browser_close_target(browser_id: &str) -> Option<BrowserCloseTarget> {
    match browser_id {
        "chrome" => Some(BrowserCloseTarget {
            id: "chrome",
            name: "Google Chrome",
            windows_exe: Some("chrome.exe"),
            macos_app_name: "Google Chrome",
            process_names: &["chrome.exe", "Google Chrome"],
        }),
        "edge" => Some(BrowserCloseTarget {
            id: "edge",
            name: "Microsoft Edge",
            windows_exe: Some("msedge.exe"),
            macos_app_name: "Microsoft Edge",
            process_names: &["msedge.exe", "Microsoft Edge"],
        }),
        "brave" => Some(BrowserCloseTarget {
            id: "brave",
            name: "Brave",
            windows_exe: Some("brave.exe"),
            macos_app_name: "Brave Browser",
            process_names: &["brave.exe", "Brave Browser"],
        }),
        "opera" => Some(BrowserCloseTarget {
            id: "opera",
            name: "Opera",
            windows_exe: Some("opera.exe"),
            macos_app_name: "Opera",
            process_names: &["opera.exe", "Opera"],
        }),
        "firefox" => Some(BrowserCloseTarget {
            id: "firefox",
            name: "Mozilla Firefox",
            windows_exe: Some("firefox.exe"),
            macos_app_name: "Firefox",
            process_names: &["firefox.exe", "firefox"],
        }),
        "safari" => Some(BrowserCloseTarget {
            id: "safari",
            name: "Safari",
            windows_exe: None,
            macos_app_name: "Safari",
            process_names: &["Safari"],
        }),
        _ => None,
    }
}

#[cfg(windows)]
pub fn close_browser(browser_id: &str) -> Result<CloseBrowserResult, String> {
    use std::os::windows::process::CommandExt;
    use std::thread;
    use std::time::Duration;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let target = browser_close_target(browser_id)
        .ok_or_else(|| format!("Navigateur inconnu ou non pris en charge : {browser_id}"))?;
    let exe = target.windows_exe.ok_or_else(|| {
        format!(
            "La fermeture automatique de {} n'est pas disponible sous Windows.",
            target.name
        )
    })?;

    // Garde-fou explicite : ne jamais toucher au moteur WebView2 de Mokuro.
    if exe.eq_ignore_ascii_case("msedgewebview2.exe") {
        return Err("Refus de fermer le moteur WebView2 système.".to_string());
    }

    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    let taskkill = system_root.join("System32").join("taskkill.exe");

    // 1. Fermeture gracieuse (WM_CLOSE) des éventuelles fenêtres ouvertes.
    let _ = Command::new(&taskkill)
        .args(["/IM", exe])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    thread::sleep(Duration::from_millis(800));
    let mut snapshot = running_process_snapshot();

    // 2. Arrêt des processus d'arrière-plan résiduels (ex. Startup Boost sans fenêtre).
    if is_browser_running(&snapshot.all_names, target.process_names) {
        let _ = Command::new(&taskkill)
            .args(["/F", "/IM", exe])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        thread::sleep(Duration::from_millis(600));
        snapshot = running_process_snapshot();
    }

    let still_running = is_browser_running(&snapshot.all_names, target.process_names);
    Ok(CloseBrowserResult {
        browser_id: target.id.to_string(),
        browser_name: target.name.to_string(),
        closed: !still_running,
        still_running,
    })
}

#[cfg(target_os = "macos")]
pub fn close_browser(browser_id: &str) -> Result<CloseBrowserResult, String> {
    use std::thread;
    use std::time::Duration;

    let target = browser_close_target(browser_id)
        .ok_or_else(|| format!("Navigateur inconnu ou non pris en charge : {browser_id}"))?;

    let script = format!("tell application \"{}\" to quit", target.macos_app_name);
    let _ = Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .output();

    let mut still_running = true;
    for _ in 0..4 {
        thread::sleep(Duration::from_millis(500));
        let snapshot = running_process_snapshot();
        still_running = is_browser_running(&snapshot.all_names, target.process_names);
        if !still_running {
            break;
        }
    }

    Ok(CloseBrowserResult {
        browser_id: target.id.to_string(),
        browser_name: target.name.to_string(),
        closed: !still_running,
        still_running,
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn close_browser(browser_id: &str) -> Result<CloseBrowserResult, String> {
    let _ = browser_id;
    Err(
        "La fermeture automatique des navigateurs n'est pas prise en charge sur ce système."
            .to_string(),
    )
}

pub(crate) fn discover_chromium_profiles(user_data_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(user_data_dir) else {
        return Vec::new();
    };
    let mut profiles = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_dir() || is_symlink_or_reparse(&meta) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "Default" || name.starts_with("Profile ") || name == "Guest Profile" {
            profiles.push(path);
        }
    }
    // Certains navigateurs comme Opera placent directement les fichiers dans le dossier racine.
    if profiles.is_empty()
        && (user_data_dir.join("Cache").is_dir() || user_data_dir.join("History").is_file())
    {
        profiles.push(user_data_dir.to_path_buf());
    }
    profiles.sort();
    profiles
}

/// Le système refuse la lecture de ce dossier (protection des données de macOS, droits Windows).
pub(crate) fn is_access_denied(dir: &Path) -> bool {
    fs::read_dir(dir).is_err_and(|err| err.kind() == std::io::ErrorKind::PermissionDenied)
}

/// Navigateur présent mais illisible : gardé dans la liste avec une explication, et seulement
/// les catégories dont un dossier reste accessible.
fn mark_unreadable(spec: &mut BrowserSpec) {
    spec.access_limited = true;
    spec.access_note = Some(
        if cfg!(target_os = "macos") {
            "macOS interdit à Mokuro de lire les données de ce navigateur : l'espace affiché est incomplet. Activez Mokuro dans Réglages Système > Confidentialité et sécurité > Accès complet au disque, puis rouvrez-le."
        } else {
            "Le système interdit à Mokuro de lire les données de ce navigateur : l'espace affiché est incomplet."
        }
        .to_string(),
    );
    spec.categories.retain(|category| {
        category.entries.iter().any(|entry| match entry {
            TargetEntry::DirContents(path) => fs::read_dir(path).is_ok(),
            TargetEntry::File(_) => true,
        })
    });
}

fn build_chromium_spec(
    id: &str,
    name: &str,
    process_names: &'static [&'static str],
    user_data_dir: &Path,
    extra_cache_dirs: Vec<PathBuf>,
) -> Option<BrowserSpec> {
    let denied = is_access_denied(user_data_dir);
    if !denied && !is_real_dir(user_data_dir) {
        return None;
    }
    let profiles = discover_chromium_profiles(user_data_dir);
    if profiles.is_empty() && !denied {
        return None;
    }

    let mut cache_entries: Vec<TargetEntry> = extra_cache_dirs
        .into_iter()
        .filter(|p| is_real_dir(p))
        .map(TargetEntry::DirContents)
        .collect();
    let mut history_entries = Vec::new();
    let mut cookie_entries = Vec::new();

    for profile in &profiles {
        for rel in [
            "Cache",
            "Code Cache",
            "GPUCache",
            "DawnCache",
            "GrShaderCache",
            "Service Worker/CacheStorage",
        ] {
            let candidate = profile.join(rel);
            if is_real_dir(&candidate) {
                cache_entries.push(TargetEntry::DirContents(candidate));
            }
        }

        for rel in [
            "History",
            "History-journal",
            "Visited Links",
            "Top Sites",
            "Top Sites-journal",
        ] {
            let candidate = profile.join(rel);
            if is_real_file(&candidate) {
                history_entries.push(TargetEntry::File(candidate));
            }
        }

        for rel in [
            "Network/Cookies",
            "Network/Cookies-journal",
            "Cookies",
            "Cookies-journal",
        ] {
            let candidate = profile.join(rel);
            if is_real_file(&candidate) {
                cookie_entries.push(TargetEntry::File(candidate));
            }
        }
    }

    let categories = vec![
        BrowserCategorySpec {
            id: format!("{id}:cache"),
            browser_id: id.to_string(),
            kind: BrowserCleanCategoryKind::Cache,
            label: "Caches HTTP, GPU et Code Cache".to_string(),
            description: "Fichiers temporaires reconstructibles (images, scripts, shaders web).".to_string(),
            default_selected: true,
            note: None,
            entries: cache_entries,
        },
        BrowserCategorySpec {
            id: format!("{id}:history"),
            browser_id: id.to_string(),
            kind: BrowserCleanCategoryKind::History,
            label: "Historique de navigation".to_string(),
            description: "Sites visités et liens récents (ne touche jamais aux favoris ni aux mots de passe).".to_string(),
            default_selected: false,
            note: None,
            entries: history_entries,
        },
        BrowserCategorySpec {
            id: format!("{id}:cookies"),
            browser_id: id.to_string(),
            kind: BrowserCleanCategoryKind::Cookies,
            label: "Cookies et sessions".to_string(),
            description: "Déconnecte les sites web sauf les profils contenant un domaine protégé ci-dessous.".to_string(),
            default_selected: false,
            note: None,
            entries: cookie_entries,
        },
    ];

    let mut spec = BrowserSpec {
        id: id.to_string(),
        name: name.to_string(),
        process_names,
        access_limited: false,
        access_note: None,
        profile_count: profiles.len(),
        categories,
    };
    if denied {
        mark_unreadable(&mut spec);
    }
    Some(spec)
}

fn build_firefox_spec(
    roaming_profiles_dir: &Path,
    local_cache_profiles_dir: Option<&Path>,
) -> Option<BrowserSpec> {
    let denied = is_access_denied(roaming_profiles_dir);
    if !denied && !is_real_dir(roaming_profiles_dir) {
        return None;
    }
    let mut profiles = Vec::new();
    for entry in fs::read_dir(roaming_profiles_dir)
        .into_iter()
        .flatten()
        .flatten()
    {
        let p = entry.path();
        if is_real_dir(&p) {
            profiles.push(p);
        }
    }
    if profiles.is_empty() && !denied {
        return None;
    }

    let mut cache_entries = Vec::new();
    let mut cookie_entries = Vec::new();

    for profile in &profiles {
        for rel in ["cache2", "startupCache", "shader-cache"] {
            let candidate = profile.join(rel);
            if is_real_dir(&candidate) {
                cache_entries.push(TargetEntry::DirContents(candidate));
            }
        }
        for rel in ["cookies.sqlite", "cookies.sqlite-shm", "cookies.sqlite-wal"] {
            let candidate = profile.join(rel);
            if is_real_file(&candidate) {
                cookie_entries.push(TargetEntry::File(candidate));
            }
        }
    }

    if let Some(cache_root) = local_cache_profiles_dir
        && is_real_dir(cache_root)
        && let Ok(local_entries) = fs::read_dir(cache_root)
    {
        for entry in local_entries.flatten() {
            let p = entry.path();
            if is_real_dir(&p) {
                for rel in ["cache2", "startupCache"] {
                    let candidate = p.join(rel);
                    if is_real_dir(&candidate) {
                        cache_entries.push(TargetEntry::DirContents(candidate));
                    }
                }
            }
        }
    }

    let categories = vec![
        BrowserCategorySpec {
            id: "firefox:cache".to_string(),
            browser_id: "firefox".to_string(),
            kind: BrowserCleanCategoryKind::Cache,
            label: "Cache Firefox (cache2 & startupCache)".to_string(),
            description: "Cache web reconstructible. Ne touche ni aux mots de passe (key4.db) ni aux favoris (places.sqlite).".to_string(),
            default_selected: true,
            note: Some("L'historique Firefox partage places.sqlite avec les favoris : il n'est pas supprimé ici pour protéger vos marque-pages.".to_string()),
            entries: cache_entries,
        },
        BrowserCategorySpec {
            id: "firefox:cookies".to_string(),
            browser_id: "firefox".to_string(),
            kind: BrowserCleanCategoryKind::Cookies,
            label: "Cookies et sessions".to_string(),
            description: "Base cookies.sqlite (préservée automatiquement si un domaine d'exception y est détecté).".to_string(),
            default_selected: false,
            note: None,
            entries: cookie_entries,
        },
    ];

    let mut spec = BrowserSpec {
        id: "firefox".to_string(),
        name: "Mozilla Firefox".to_string(),
        process_names: &["firefox.exe", "firefox"],
        access_limited: false,
        access_note: None,
        profile_count: profiles.len(),
        categories,
    };
    if denied {
        mark_unreadable(&mut spec);
    }
    Some(spec)
}

#[cfg(windows)]
fn discover_browsers() -> Vec<BrowserSpec> {
    let mut browsers = Vec::new();
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);

    if let Some(ref local_dir) = local {
        let chromium_defs: [(&str, &str, &[&str], &[&str]); 3] = [
            (
                "chrome",
                "Google Chrome",
                &["chrome.exe"],
                &["Google", "Chrome", "User Data"],
            ),
            (
                "edge",
                "Microsoft Edge",
                &["msedge.exe"],
                &["Microsoft", "Edge", "User Data"],
            ),
            (
                "brave",
                "Brave",
                &["brave.exe"],
                &["BraveSoftware", "Brave-Browser", "User Data"],
            ),
        ];
        for (id, name, procs, rel) in chromium_defs {
            let mut dir = local_dir.clone();
            for seg in rel {
                dir.push(seg);
            }
            if let Some(spec) = build_chromium_spec(id, name, procs, &dir, Vec::new()) {
                browsers.push(spec);
            }
        }
    }

    if let Some(ref roaming_dir) = roaming {
        let opera_dir = roaming_dir.join("Opera Software").join("Opera Stable");
        let opera_local_cache = local
            .as_ref()
            .map(|l| vec![l.join("Opera Software").join("Opera Stable").join("Cache")])
            .unwrap_or_default();
        if let Some(spec) = build_chromium_spec(
            "opera",
            "Opera",
            &["opera.exe"],
            &opera_dir,
            opera_local_cache,
        ) {
            browsers.push(spec);
        }

        let ff_roaming = roaming_dir.join("Mozilla").join("Firefox").join("Profiles");
        let ff_local = local
            .as_ref()
            .map(|l| l.join("Mozilla").join("Firefox").join("Profiles"));
        if let Some(spec) = build_firefox_spec(&ff_roaming, ff_local.as_deref()) {
            browsers.push(spec);
        }
    }

    browsers
}

#[cfg(target_os = "macos")]
fn discover_browsers() -> Vec<BrowserSpec> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    let app_support = home.join("Library").join("Application Support");
    let caches = home.join("Library").join("Caches");
    let mut browsers = Vec::new();

    struct MacChromiumDef {
        id: &'static str,
        name: &'static str,
        procs: &'static [&'static str],
        data_rel: &'static [&'static str],
        cache_rel: &'static [&'static str],
    }

    let chromium_defs = [
        MacChromiumDef {
            id: "chrome",
            name: "Google Chrome",
            procs: &["Google Chrome"],
            data_rel: &["Google", "Chrome"],
            cache_rel: &["Google", "Chrome"],
        },
        MacChromiumDef {
            id: "edge",
            name: "Microsoft Edge",
            procs: &["Microsoft Edge"],
            data_rel: &["Microsoft Edge"],
            cache_rel: &["Microsoft Edge"],
        },
        MacChromiumDef {
            id: "brave",
            name: "Brave",
            procs: &["Brave Browser"],
            data_rel: &["BraveSoftware", "Brave-Browser"],
            cache_rel: &["BraveSoftware", "Brave-Browser"],
        },
        MacChromiumDef {
            id: "opera",
            name: "Opera",
            procs: &["Opera"],
            data_rel: &["com.operasoftware.Opera"],
            cache_rel: &["com.operasoftware.Opera"],
        },
    ];

    for def in chromium_defs {
        let mut data_dir = app_support.clone();
        for seg in def.data_rel {
            data_dir.push(seg);
        }
        let mut cache_dir = caches.clone();
        for seg in def.cache_rel {
            cache_dir.push(seg);
        }
        if let Some(spec) =
            build_chromium_spec(def.id, def.name, def.procs, &data_dir, vec![cache_dir])
        {
            browsers.push(spec);
        }
    }

    let ff_data = app_support.join("Firefox").join("Profiles");
    let ff_cache = caches.join("Firefox").join("Profiles");
    if let Some(spec) = build_firefox_spec(&ff_data, Some(&ff_cache)) {
        browsers.push(spec);
    }

    // Safari (macOS) : peut être restreint sans Accès complet au disque.
    let safari_dir = home.join("Library").join("Safari");
    let safari_cache = caches.join("com.apple.Safari");
    let safari_cookies = home
        .join("Library")
        .join("Cookies")
        .join("Cookies.binarycookies");
    if safari_dir.exists() || safari_cache.exists() {
        let readable = fs::read_dir(&safari_dir).is_ok();
        let mut cache_entries = Vec::new();
        if safari_cache.is_dir() {
            cache_entries.push(TargetEntry::DirContents(safari_cache));
        }
        let mut history_entries = Vec::new();
        if readable {
            for rel in ["History.db", "History.db-shm", "History.db-wal"] {
                let p = safari_dir.join(rel);
                if p.is_file() {
                    history_entries.push(TargetEntry::File(p));
                }
            }
        }
        let mut cookie_entries = Vec::new();
        if safari_cookies.is_file() {
            cookie_entries.push(TargetEntry::File(safari_cookies));
        }

        browsers.push(BrowserSpec {
            id: "safari".to_string(),
            name: "Safari".to_string(),
            process_names: &["Safari"],
            access_limited: !readable,
            access_note: (!readable).then(|| {
                "Accès complet au disque requis pour lire l'historique Safari dans ~/Library/Safari.".to_string()
            }),
            profile_count: 1,
            categories: vec![
                BrowserCategorySpec {
                    id: "safari:cache".to_string(),
                    browser_id: "safari".to_string(),
                    kind: BrowserCleanCategoryKind::Cache,
                    label: "Cache Safari".to_string(),
                    description: "Cache reconstructible dans ~/Library/Caches/com.apple.Safari.".to_string(),
                    default_selected: true,
                    note: None,
                    entries: cache_entries,
                },
                BrowserCategorySpec {
                    id: "safari:history".to_string(),
                    browser_id: "safari".to_string(),
                    kind: BrowserCleanCategoryKind::History,
                    label: "Historique Safari".to_string(),
                    description: "Historique de navigation (sans toucher aux signets ni au Trousseau).".to_string(),
                    default_selected: false,
                    note: (!readable).then(|| "Nécessite l'Accès complet au disque.".to_string()),
                    entries: history_entries,
                },
                BrowserCategorySpec {
                    id: "safari:cookies".to_string(),
                    browser_id: "safari".to_string(),
                    kind: BrowserCleanCategoryKind::Cookies,
                    label: "Cookies Safari".to_string(),
                    description: "Cookies.binarycookies (préservé si un domaine d'exception y est détecté).".to_string(),
                    default_selected: false,
                    note: None,
                    entries: cookie_entries,
                },
            ],
        });
    }

    browsers
}

#[cfg(not(any(windows, target_os = "macos")))]
fn discover_browsers() -> Vec<BrowserSpec> {
    Vec::new()
}

#[derive(Default)]
struct MeasureStats {
    bytes: u64,
    files: usize,
    visited: usize,
}

fn measure_path(path: &Path, depth: usize, stats: &mut MeasureStats) {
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
        measure_path(&entry.path(), depth + 1, stats);
    }
}

fn measure_entries(entries: &[TargetEntry]) -> (u64, usize) {
    let mut stats = MeasureStats::default();
    for entry in entries {
        match entry {
            TargetEntry::File(p) => measure_path(p, 0, &mut stats),
            TargetEntry::DirContents(dir) => {
                if let Ok(children) = fs::read_dir(dir) {
                    for child in children.flatten() {
                        measure_path(&child.path(), 0, &mut stats);
                    }
                }
            }
        }
    }
    (stats.bytes, stats.files)
}

#[derive(Default)]
struct RemoveStats {
    freed_bytes: u64,
    removed_count: usize,
    skipped_count: usize,
}

fn remove_tree(path: &Path, canonical_root: &Path, depth: usize, stats: &mut RemoveStats) {
    if depth > MAX_WALK_DEPTH {
        stats.skipped_count += 1;
        return;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if is_symlink_or_reparse(&meta)
        || !crate::system_clean::verify_entry_no_reparse_inside(path, canonical_root)
    {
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
                remove_tree(&child.path(), canonical_root, depth + 1, stats);
            }
        } else {
            stats.skipped_count += 1;
            return;
        }
        if crate::system_clean::verify_entry_no_reparse_inside(path, canonical_root) {
            let _ = fs::remove_dir(path);
        }
    }
}

fn normalize_domains(domains: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in domains {
        let cleaned = raw
            .trim()
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_start_matches("*.")
            .trim_start_matches('.')
            .split('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if cleaned.len() >= 3 && cleaned.contains('.') && seen.insert(cleaned.clone()) {
            out.push(cleaned);
        }
    }
    out
}

/// Vérifie si une base de cookies contient un ou plusieurs domaines protégés par l'utilisateur.
/// Les `host_key` / `host` dans Chromium, Firefox et Safari sont stockés en ASCII clair.
fn find_protected_domains_in_file(path: &Path, domains: &[String]) -> Vec<String> {
    if domains.is_empty() {
        return Vec::new();
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Vec::new();
    };
    if !meta.is_file() || is_symlink_or_reparse(&meta) || meta.len() > MAX_COOKIE_SCAN_BYTES {
        return Vec::new();
    }
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    let lower_bytes: Vec<u8> = bytes.iter().map(|b| b.to_ascii_lowercase()).collect();
    let mut matched = Vec::new();
    for domain in domains {
        let needle = domain.as_bytes();
        if lower_bytes.windows(needle.len()).any(|w| w == needle) {
            matched.push(domain.clone());
        }
    }
    matched
}

fn scan_with_specs(specs: &[BrowserSpec], running: &RunningProcessSnapshot) -> BrowserCleanReport {
    let mut browsers = Vec::with_capacity(specs.len());
    let mut grand_total = 0u64;

    for spec in specs {
        let mut categories = Vec::with_capacity(spec.categories.len());
        let mut browser_total = 0u64;

        for cat in &spec.categories {
            let (bytes, files) = measure_entries(&cat.entries);
            browser_total = browser_total.saturating_add(bytes);
            categories.push(BrowserCategorySummary {
                id: cat.id.clone(),
                browser_id: cat.browser_id.clone(),
                kind: cat.kind,
                label: cat.label.clone(),
                description: cat.description.clone(),
                size_bytes: bytes,
                file_count: files,
                default_selected: cat.default_selected,
                note: cat.note.clone(),
            });
        }

        grand_total = grand_total.saturating_add(browser_total);
        let is_running = is_browser_running(&running.all_names, spec.process_names);
        let has_visible_window =
            is_browser_running(&running.visible_window_names, spec.process_names);
        browsers.push(BrowserSummary {
            id: spec.id.clone(),
            name: spec.name.clone(),
            is_running,
            running_in_background: is_running && !has_visible_window,
            access_limited: spec.access_limited,
            access_note: spec.access_note.clone(),
            profile_count: spec.profile_count,
            total_bytes: browser_total,
            categories,
        });
    }

    BrowserCleanReport {
        browsers,
        total_bytes: grand_total,
        scanned_at_ms: now_epoch_ms(),
    }
}

fn execute_with_specs(
    specs: &[BrowserSpec],
    category_ids: &[String],
    keep_cookie_domains: &[String],
) -> Result<BrowserCleanExecutionReport, String> {
    if category_ids.is_empty() {
        return Err("Aucune catégorie navigateur sélectionnée.".to_string());
    }

    let normalized_domains = normalize_domains(keep_cookie_domains);
    let mut all_categories: Vec<(&BrowserSpec, &BrowserCategorySpec)> = Vec::new();
    for spec in specs {
        for cat in &spec.categories {
            all_categories.push((spec, cat));
        }
    }

    for id in category_ids {
        if !all_categories.iter().any(|(_, cat)| cat.id == *id) {
            return Err(format!("Catégorie navigateur inconnue ou refusée : {id}"));
        }
    }

    let mut seen = HashSet::new();
    let mut results = Vec::new();
    let mut total_freed_bytes = 0u64;
    let mut total_removed_count = 0usize;
    let mut total_skipped_count = 0usize;

    for id in category_ids {
        if !seen.insert(id.as_str()) {
            continue;
        }
        let Some((browser, cat)) = all_categories.iter().find(|(_, c)| c.id == *id) else {
            continue;
        };

        let mut stats = RemoveStats::default();
        let mut protected_set: HashSet<String> = HashSet::new();

        for entry in &cat.entries {
            match entry {
                TargetEntry::DirContents(dir) => {
                    if !is_real_dir(dir) {
                        stats.skipped_count += 1;
                        continue;
                    }
                    let Ok(canonical_dir) = fs::canonicalize(dir) else {
                        stats.skipped_count += 1;
                        continue;
                    };
                    if let Ok(children) = fs::read_dir(&canonical_dir) {
                        for child in children.flatten() {
                            remove_tree(&child.path(), &canonical_dir, 0, &mut stats);
                        }
                    }
                }
                TargetEntry::File(file) => {
                    if !is_real_file(file) {
                        stats.skipped_count += 1;
                        continue;
                    }
                    if cat.kind == BrowserCleanCategoryKind::Cookies
                        && !normalized_domains.is_empty()
                    {
                        let matched = find_protected_domains_in_file(file, &normalized_domains);
                        if !matched.is_empty() {
                            for d in matched {
                                protected_set.insert(d);
                            }
                            stats.skipped_count += 1;
                            continue;
                        }
                    }
                    let Some(parent_canon) = file.parent().and_then(|p| fs::canonicalize(p).ok())
                    else {
                        stats.skipped_count += 1;
                        continue;
                    };
                    remove_tree(file, &parent_canon, 0, &mut stats);
                }
            }
        }

        let mut protected_domains: Vec<String> = protected_set.into_iter().collect();
        protected_domains.sort();
        let note = if !protected_domains.is_empty() {
            Some(format!(
                "Base de cookies préservée car des sessions protégées y ont été détectées ({}).",
                protected_domains.join(", ")
            ))
        } else {
            None
        };

        total_freed_bytes = total_freed_bytes.saturating_add(stats.freed_bytes);
        total_removed_count = total_removed_count.saturating_add(stats.removed_count);
        total_skipped_count = total_skipped_count.saturating_add(stats.skipped_count);

        results.push(BrowserCleanCategoryResult {
            id: cat.id.clone(),
            label: format!("{} — {}", browser.name, cat.label),
            freed_bytes: stats.freed_bytes,
            removed_count: stats.removed_count,
            skipped_count: stats.skipped_count,
            protected_domains,
            note,
        });
    }

    Ok(BrowserCleanExecutionReport {
        results,
        total_freed_bytes,
        total_removed_count,
        total_skipped_count,
    })
}

pub fn scan_browser_clean() -> BrowserCleanReport {
    let specs = discover_browsers();
    let running = running_process_snapshot();
    scan_with_specs(&specs, &running)
}

pub fn execute_browser_clean(
    category_ids: &[String],
    keep_cookie_domains: &[String],
) -> Result<BrowserCleanExecutionReport, String> {
    let specs = discover_browsers();
    execute_with_specs(&specs, category_ids, keep_cookie_domains)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mokuro-browserclean-{tag}-{}-{}",
            std::process::id(),
            now_epoch_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn cleans_chromium_caches_and_history_without_ever_touching_passwords_or_bookmarks() {
        let root = temp_test_dir("chromium");
        let default_profile = root.join("Default");
        fs::create_dir_all(default_profile.join("Cache")).unwrap();
        fs::write(
            default_profile.join("Cache").join("f_0001"),
            vec![b'a'; 2048],
        )
        .unwrap();
        fs::write(default_profile.join("History"), vec![b'h'; 512]).unwrap();
        fs::write(default_profile.join("Login Data"), vec![b'p'; 1024]).unwrap();
        fs::write(default_profile.join("Bookmarks"), vec![b'b'; 256]).unwrap();

        let spec = build_chromium_spec(
            "chrome",
            "Google Chrome",
            &["chrome.exe"],
            &root,
            Vec::new(),
        )
        .expect("chrome spec");
        let specs = vec![spec];

        let report = scan_with_specs(&specs, &RunningProcessSnapshot::default());
        assert_eq!(report.browsers.len(), 1);
        assert_eq!(report.browsers[0].profile_count, 1);
        let cache = report.browsers[0]
            .categories
            .iter()
            .find(|c| c.kind == BrowserCleanCategoryKind::Cache)
            .unwrap();
        assert_eq!(cache.size_bytes, 2048);
        assert!(cache.default_selected);

        let exec = execute_with_specs(
            &specs,
            &["chrome:cache".to_string(), "chrome:history".to_string()],
            &[],
        )
        .unwrap();
        assert_eq!(exec.total_freed_bytes, 2560);
        assert!(!default_profile.join("Cache").join("f_0001").exists());
        assert!(!default_profile.join("History").exists());
        // Garde-fou strict : mots de passe et favoris intacts !
        assert!(default_profile.join("Login Data").exists());
        assert!(default_profile.join("Bookmarks").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn protects_cookie_database_when_exception_domain_is_present() {
        let root = temp_test_dir("cookies");
        let p1 = root.join("Default");
        let p2 = root.join("Profile 1");
        fs::create_dir_all(p1.join("Network")).unwrap();
        fs::create_dir_all(p2.join("Network")).unwrap();
        fs::write(
            p1.join("Network").join("Cookies"),
            b"SQLite format 3... .github.com ...",
        )
        .unwrap();
        fs::write(
            p2.join("Network").join("Cookies"),
            b"SQLite format 3... .tracker.example ...",
        )
        .unwrap();

        let spec = build_chromium_spec(
            "chrome",
            "Google Chrome",
            &["chrome.exe"],
            &root,
            Vec::new(),
        )
        .expect("chrome spec");
        let specs = vec![spec];

        let exec = execute_with_specs(
            &specs,
            &["chrome:cookies".to_string()],
            &["https://github.com/".to_string()],
        )
        .unwrap();

        assert_eq!(exec.results.len(), 1);
        assert_eq!(
            exec.results[0].protected_domains,
            vec!["github.com".to_string()]
        );
        // Profil Default protégé, Profile 1 nettoyé !
        assert!(p1.join("Network").join("Cookies").exists());
        assert!(!p2.join("Network").join("Cookies").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_browser_stays_listed_with_its_readable_cache() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_test_dir("denied");
        let (data, cache) = (root.join("data"), root.join("cache"));
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("f_0001"), vec![b'a'; 100]).unwrap();
        fs::set_permissions(&data, fs::Permissions::from_mode(0o000)).unwrap();
        let chrome = build_chromium_spec(
            "chrome",
            "Google Chrome",
            &["x"],
            &data,
            vec![cache.clone()],
        );
        let firefox = build_firefox_spec(&data, None);
        fs::set_permissions(&data, fs::Permissions::from_mode(0o700)).unwrap();

        let specs = [chrome.expect("chrome"), firefox.expect("firefox")];
        let report = scan_with_specs(&specs, &RunningProcessSnapshot::default());
        assert!(
            report
                .browsers
                .iter()
                .all(|b| b.access_limited && b.access_note.is_some() && b.profile_count == 0)
        );
        assert_eq!(report.browsers[0].categories.len(), 1);
        assert_eq!(report.browsers[0].total_bytes, 100);
        assert!(report.browsers[1].categories.is_empty());
        assert!(build_chromium_spec("chrome", "x", &["x"], &root.join("absent"), vec![]).is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_unknown_browser_category_ids() {
        let specs = Vec::new();
        assert!(execute_with_specs(&specs, &[], &[]).is_err());
        assert!(execute_with_specs(&specs, &["../evil:cache".to_string()], &[]).is_err());
    }

    #[test]
    fn distinguishes_background_browser_from_visible_window_and_ignores_webview2() {
        let csv = concat!(
            "\"msedge.exe\",\"1001\",\"Console\",\"1\",\"80 000 Ko\",\"Running\",\"PC\\User\",\"0:00:05\",\"N/A\"\n",
            "\"msedge.exe\",\"1002\",\"Console\",\"1\",\"40 000 Ko\",\"Running\",\"PC\\User\",\"0:00:02\",\"Non applicable\"\n",
            "\"msedgewebview2.exe\",\"2001\",\"Console\",\"1\",\"90 000 Ko\",\"Running\",\"PC\\User\",\"0:00:10\",\"Mokuro\"\n",
            "\"chrome.exe\",\"3001\",\"Console\",\"1\",\"120 000 Ko\",\"Running\",\"PC\\User\",\"0:01:00\",\"GitHub - Google Chrome\"\n",
            "\"chrome.exe\",\"3002\",\"Console\",\"1\",\"30 000 Ko\",\"Running\",\"PC\\User\",\"0:00:01\",\"N/A\"\n",
        );
        let snapshot = parse_tasklist_verbose_csv(csv);

        let root = temp_test_dir("bg-detect");
        let edge_dir = root.join("edge");
        let chrome_dir = root.join("chrome");
        fs::create_dir_all(edge_dir.join("Default").join("Cache")).unwrap();
        fs::create_dir_all(chrome_dir.join("Default").join("Cache")).unwrap();

        let specs = vec![
            build_chromium_spec("edge", "Microsoft Edge", &["msedge.exe"], &edge_dir, vec![])
                .unwrap(),
            build_chromium_spec(
                "chrome",
                "Google Chrome",
                &["chrome.exe"],
                &chrome_dir,
                vec![],
            )
            .unwrap(),
        ];

        let report = scan_with_specs(&specs, &snapshot);
        let edge = report.browsers.iter().find(|b| b.id == "edge").unwrap();
        let chrome = report.browsers.iter().find(|b| b.id == "chrome").unwrap();

        assert!(edge.is_running);
        assert!(edge.running_in_background);
        assert!(chrome.is_running);
        assert!(!chrome.running_in_background);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn close_browser_whitelist_rejects_arbitrary_ids_and_never_targets_webview2() {
        assert!(browser_close_target("msedgewebview2.exe").is_none());
        assert!(browser_close_target("explorer.exe").is_none());
        assert!(browser_close_target("../edge").is_none());

        let edge = browser_close_target("edge").expect("edge target");
        assert_eq!(edge.windows_exe, Some("msedge.exe"));
        assert!(!edge.process_names.contains(&"msedgewebview2.exe"));
    }

    #[cfg(unix)]
    #[test]
    fn never_follows_symlink_browser_cache_root() {
        use std::os::unix::fs::symlink;
        let root = temp_test_dir("symlink-cache");
        let victim = root.join("victim");
        let profile = root.join("Default");
        fs::create_dir_all(&victim).unwrap();
        fs::create_dir_all(&profile).unwrap();
        fs::write(victim.join("important.txt"), b"do not delete").unwrap();
        symlink(&victim, profile.join("Cache")).unwrap();

        let spec = build_chromium_spec("chrome", "Google Chrome", &["chrome"], &root, vec![])
            .expect("chrome spec");
        let exec = execute_with_specs(&[spec], &["chrome:cache".to_string()], &[]).unwrap();
        assert_eq!(exec.total_removed_count, 0);
        assert!(victim.join("important.txt").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn never_follows_junction_browser_cache_root() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let root = temp_test_dir("junction-cache");
        let victim = root.join("victim");
        let profile = root.join("Default");
        fs::create_dir_all(&victim).unwrap();
        fs::create_dir_all(&profile).unwrap();
        fs::write(victim.join("important.txt"), b"do not delete").unwrap();

        let cache_junction = profile.join("Cache");
        let status = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &cache_junction.to_string_lossy(),
                &victim.to_string_lossy(),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .expect("mklink /J");
        assert!(status.success());

        let spec = build_chromium_spec("chrome", "Google Chrome", &["chrome.exe"], &root, vec![])
            .expect("chrome spec");
        let exec = execute_with_specs(&[spec], &["chrome:cache".to_string()], &[]).unwrap();
        assert_eq!(exec.total_removed_count, 0);
        assert!(victim.join("important.txt").exists());

        let _ = fs::remove_dir(&cache_junction);
        let _ = fs::remove_dir_all(&root);
    }
}
