//! Empreinte disque complète (AppData / ProgramData / My Games / Steam Shaders)
//! & Détecteur de résidus orphelins avec envoi réversible vers la Corbeille Windows (MOK-18 / F-01).
//!
//! Garanties de sécurité :
//! - résolution autoritaire par ID côté Rust (jamais de chemin libre depuis le frontend) ;
//! - respect strict de `fs_guard` (rejet racines, dossiers système, symlinks, Reparse Points, OneDrive) ;
//! - liste d'exclusion complète des dossiers OS, pilotes, navigateurs, runtimes et dossiers critiques ;
//! - nettoyage exclusivement via la **Corbeille Windows** (`SHFileOperationW` + `FOF_ALLOWUNDO`),
//!   jamais de suppression définitive directe.

use std::collections::{HashMap, HashSet, VecDeque};
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::disk_size::compute_dir_size_bytes;
use crate::fs_guard::{
    allocated_file_size_bytes, is_safe_scannable_dir, should_skip_entry_metadata,
};
use crate::icons::icon_cache_stem;
use crate::models::{InstalledItem, normalize_path};
use crate::scanners::steam::{
    detect_steam_root_paths, parse_library_folders_vdf, unix_secs_to_iso_date,
};

/// Seuil minimal par défaut (1 Mo) pour signaler un résidu orphelin pertinent.
pub const DEFAULT_MIN_ORPHAN_BYTES: u64 = 1024 * 1024;
const HIGH_CONFIDENCE_MIN_BYTES: u64 = 10 * 1024 * 1024;
const SECONDS_PER_DAY: u64 = 86_400;
const ORPHAN_MAX_DEPTH: usize = 32;
const ORPHAN_MAX_ENTRIES: usize = 250_000;
const ORPHAN_MAX_DURATION: Duration = Duration::from_secs(15);
/// Plafond de sécurité pour l'archivage `.zip` (2 Go) afin d'éviter de saturer le disque.
pub(crate) const MAX_ARCHIVE_SOURCE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FootprintCategory {
    AppdataRoaming,
    AppdataLocal,
    ProgramData,
    MyGames,
    SteamShadercache,
    MacApplicationSupport,
    MacCaches,
    MacPreferences,
    MacContainers,
    MacGroupContainers,
    MacSavedState,
    MacLogs,
    MacHttpStorages,
    MacWebkit,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CompanionDir {
    pub category: FootprintCategory,
    pub label: String,
    pub path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ItemFootprint {
    pub item_id: String,
    pub install_bytes: Option<u64>,
    pub companion_dirs: Vec<CompanionDir>,
    pub companion_total_bytes: u64,
    pub combined_total_bytes: u64,
    /// Des dossiers de l'application n'ont pas pu être lus : les totaux sont des minimums.
    pub partial: bool,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OrphanConfidence {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OrphanLeftover {
    pub id: String,
    pub name: String,
    pub category: FootprintCategory,
    pub path: String,
    pub size_bytes: u64,
    pub last_modified_date: Option<String>,
    pub inactive_days: Option<u64>,
    pub confidence: OrphanConfidence,
    pub reason: String,
    pub probable_saves: bool,
    pub contains_sensitive_files: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OrphanScanReport {
    pub items: Vec<OrphanLeftover>,
    pub total_bytes: u64,
    pub high_confidence_count: usize,
    /// Dossiers que le système a refusé de laisser lire : signalés, jamais comptés comme vides.
    pub unreadable_paths: Vec<String>,
    pub scanned_at_ms: u64,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OrphanArchiveResult {
    pub archive_path: String,
    pub files_archived: usize,
    pub archive_bytes: u64,
}

/// Racines système locales explorées (injectables dans les tests unitaires).
#[derive(Debug, Clone, Default)]
pub struct FootprintRoots {
    pub appdata_roaming: Option<PathBuf>,
    pub appdata_local: Option<PathBuf>,
    pub program_data: Option<PathBuf>,
    pub my_games: Option<PathBuf>,
    pub steam_libraries: Vec<PathBuf>,
    /// `~/Library` sur macOS (MOK-52), sinon `None`.
    pub mac_library: Option<PathBuf>,
}

impl FootprintRoots {
    pub fn detect_system() -> Self {
        #[cfg(windows)]
        let (appdata_roaming, appdata_local, program_data, my_games) = (
            env::var("APPDATA").ok().map(PathBuf::from),
            env::var("LOCALAPPDATA").ok().map(PathBuf::from),
            env::var("PROGRAMDATA")
                .ok()
                .map(PathBuf::from)
                .or_else(|| Some(PathBuf::from("C:\\ProgramData"))),
            env::var("USERPROFILE")
                .ok()
                .map(|p| PathBuf::from(p).join("Documents").join("My Games")),
        );
        #[cfg(not(windows))]
        let (appdata_roaming, appdata_local, program_data, my_games) = (None, None, None, None);

        let mut steam_libraries = Vec::new();
        let mut seen = HashSet::new();
        for root in detect_steam_root_paths() {
            if let Some(norm) = root.to_str().and_then(normalize_path)
                && seen.insert(norm.to_ascii_lowercase())
            {
                steam_libraries.push(PathBuf::from(norm));
            }
            for vdf in [
                root.join("steamapps").join("libraryfolders.vdf"),
                root.join("config").join("libraryfolders.vdf"),
            ] {
                if let Ok(content) = fs::read_to_string(&vdf) {
                    for folder in parse_library_folders_vdf(&content) {
                        if seen.insert(folder.to_ascii_lowercase()) {
                            steam_libraries.push(PathBuf::from(folder));
                        }
                    }
                }
            }
        }

        Self {
            appdata_roaming,
            appdata_local,
            program_data,
            my_games,
            steam_libraries,
            mac_library: env::var_os("HOME")
                .filter(|home| cfg!(target_os = "macos") && !home.is_empty())
                .map(|home| PathBuf::from(home).join("Library")),
        }
    }

    pub fn scan_zones(&self) -> Vec<(FootprintCategory, &'static str, &Path)> {
        let mut zones = Vec::new();
        if let Some(p) = self.appdata_roaming.as_deref() {
            zones.push((FootprintCategory::AppdataRoaming, "AppData Roaming", p));
        }
        if let Some(p) = self.appdata_local.as_deref() {
            zones.push((FootprintCategory::AppdataLocal, "AppData Local", p));
        }
        if let Some(p) = self.program_data.as_deref() {
            zones.push((FootprintCategory::ProgramData, "ProgramData", p));
        }
        if let Some(p) = self.my_games.as_deref() {
            zones.push((FootprintCategory::MyGames, "Documents\\My Games", p));
        }
        zones
    }
}

/// Dossiers protégés (système, pilotes, runtimes, outils critiques, navigateurs, launchers, Mokuro)
/// qui ne doivent JAMAIS être proposés comme résidus orphelins ni envoyés à la corbeille.
const PROTECTED_DIR_NAMES: &[&str] = &[
    "microsoft",
    "windows",
    "windowsapps",
    "packages",
    "temp",
    "tmp",
    "cache",
    "caches",
    "programs",
    "common",
    "common files",
    "system",
    "system32",
    "drivers",
    "nvidia",
    "nvidia corporation",
    "amd",
    "ati",
    "intel",
    "realtek",
    "qualcomm",
    "dell",
    "hp",
    "hewlett-packard",
    "lenovo",
    "asus",
    "msi",
    "gigabyte",
    "logitech",
    "lghub",
    "corsair",
    "razer",
    "steelseries",
    "apple",
    "apple computer",
    "google",
    "mozilla",
    "bravesoftware",
    "opera software",
    "vivaldi",
    "chromium",
    "edge",
    "adobe",
    "oracle",
    "java",
    "sun",
    "python",
    "pip",
    "npm",
    "npm-cache",
    "yarn",
    "pnpm",
    "nvm",
    "node",
    "cargo",
    "rustup",
    "go",
    "scoop",
    "chocolatey",
    "winget",
    "dotnet",
    "nuget",
    "git",
    "github",
    "gnupg",
    "gpg",
    "ssh",
    "docker",
    "wsl",
    "vmware",
    "virtualbox",
    "onedrive",
    "dropbox",
    "icloud",
    "mokuro",
    "com.mokuro.app",
    "aether",
    "tauri",
    "webview2",
    "ebwebview",
    "crashdumps",
    "d3dscache",
    "d3dcache",
    "fontconfig",
    "squirreltemp",
    "elevateddiagnostics",
    "connecteddevicesplatform",
    "comms",
    "diagnostics",
    "history",
    "inetcache",
    "low",
    "local",
    "locallow",
    "roaming",
    "start menu",
    "templates",
    "package cache",
    "usoprivate",
    "usoshared",
    "installshield",
    "installshield installation information",
    "steam",
    "valve",
    "epic",
    "epicgameslauncher",
    "ubisoft",
    "electronic arts",
    "ea",
    "ea desktop",
    "gog.com",
    "riot games",
    "battle.net",
    "blizzard",
    "blizzard entertainment",
    "xbox",
    "discord",
    "slack",
    "spotify",
    "code",
    "vscode",
    "jetbrains",
    "cursor",
    "antigravity",
    "unity",
    "unrealengine",
    "cef",
    "electron",
    "updater",
    "updates",
    "serviceprofiles",
    "ssh-agent",
    "crypto",
    "protect",
    "credentials",
    "identities",
    "virtualstore",
    "publishers",
    "peerdistrepub",
    "software",
    "application data",
];

pub(crate) const GENERIC_TOKENS: &[&str] = &[
    "app",
    "apps",
    "bin",
    "client",
    "common",
    "core",
    "data",
    "desktop",
    "edition",
    "files",
    "game",
    "games",
    "home",
    "inc",
    "install",
    "installer",
    "launcher",
    "lib",
    "local",
    "ltd",
    "main",
    "manager",
    "microsoft",
    "pack",
    "pc",
    "player",
    "pro",
    "program",
    "programs",
    "release",
    "runtime",
    "server",
    "service",
    "setup",
    "software",
    "standard",
    "studio",
    "system",
    "tool",
    "tools",
    "update",
    "updater",
    "user",
    "utility",
    "version",
    "win",
    "win32",
    "win64",
    "windows",
    "x64",
    "x86",
];

/// Normalise un libellé en chaîne alphanumérique minuscule pour comparaison tolérante
/// (ex. `"7-Zip 24.09 (x64)"` -> `"7zip"`).
pub fn normalize_match_key(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    for token in raw.split(|c: char| !c.is_ascii_alphanumeric()) {
        let lower = token.to_ascii_lowercase();
        if lower.is_empty() {
            continue;
        }
        // Ignorer les jetons purement numériques (versions) et architectures
        if lower.bytes().all(|b| b.is_ascii_digit())
            || matches!(
                lower.as_str(),
                "x64" | "x86" | "64bit" | "32bit" | "bit" | "v"
            )
        {
            continue;
        }
        cleaned.push_str(&lower);
    }
    cleaned
}

pub(crate) fn is_protected_folder_name(folder_name: &str) -> bool {
    let trimmed = folder_name.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('.')
        || trimmed.starts_with('$')
        || trimmed.starts_with('{')
    {
        return true;
    }

    let lower = trimmed.to_ascii_lowercase();
    if PROTECTED_DIR_NAMES.contains(&lower.as_str()) {
        return true;
    }

    // Préfixes système / métadonnées Windows
    lower.starts_with("microsoft.")
        || lower.starts_with("windows.")
        || lower.starts_with("regid.")
        || lower.starts_with("intel")
        || lower.starts_with("nvidia")
        || lower.starts_with("amd")
        || lower.contains("webview")
        || lower.contains("onedrive")
}

/// Construit les clés de correspondance propres à un `InstalledItem` (nom + dossier feuille).
pub(crate) fn extract_item_match_keys(item: &InstalledItem) -> Vec<String> {
    let mut keys = Vec::new();
    let mut seen = HashSet::new();

    let mut push_key = |raw: &str| {
        let key = normalize_match_key(raw);
        if key.len() >= 4 && !GENERIC_TOKENS.contains(&key.as_str()) && seen.insert(key.clone()) {
            keys.push(key);
        }
    };

    push_key(&item.name);

    if let Some(loc) = item.install_location.as_deref()
        && let Some(leaf) = Path::new(loc).file_name().and_then(|n| n.to_str())
    {
        push_key(leaf);
    }

    keys
}

/// Indique si deux chemins se chevauchent (identiques ou l'un est parent de l'autre).
fn paths_overlap(a: &str, b: &str) -> bool {
    let a_low = a.trim_end_matches('\\').to_ascii_lowercase();
    let b_low = b.trim_end_matches('\\').to_ascii_lowercase();
    if a_low == b_low {
        return true;
    }
    a_low.starts_with(&format!("{b_low}\\")) || b_low.starts_with(&format!("{a_low}\\"))
}

/// Calcule l'empreinte disque complète (dossiers annexes AppData/ProgramData/My Games/Steam Shaders)
/// pour un `InstalledItem` donné.
pub fn compute_item_footprint(
    item: &InstalledItem,
    roots: &FootprintRoots,
    cancel: &AtomicBool,
) -> ItemFootprint {
    let mut companion_dirs: Vec<CompanionDir> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    let item_keys = extract_item_match_keys(item);
    let publisher_key = item
        .publisher
        .as_deref()
        .map(normalize_match_key)
        .filter(|k| k.len() >= 4 && !GENERIC_TOKENS.contains(&k.as_str()));

    let mut push_companion = |category: FootprintCategory, label: &str, candidate: PathBuf| {
        let Some(norm) = candidate.to_str().and_then(normalize_path) else {
            return;
        };
        if let Some(loc) = item.install_location.as_deref()
            && paths_overlap(loc, &norm)
        {
            return;
        }
        let lower = norm.to_ascii_lowercase();
        if !seen_paths.insert(lower) {
            return;
        }
        if let Some(size_bytes) = compute_dir_size_bytes(Path::new(&norm), cancel)
            && size_bytes > 0
        {
            companion_dirs.push(CompanionDir {
                category,
                label: label.to_string(),
                path: norm,
                size_bytes,
            });
        }
    };

    // 1. Steam shadercache & compatdata par AppID exact
    if let Some(app_id) = item.steam_app_id {
        for lib in &roots.steam_libraries {
            let shader = lib
                .join("steamapps")
                .join("shadercache")
                .join(app_id.to_string());
            if shader.is_dir() {
                push_companion(
                    FootprintCategory::SteamShadercache,
                    "Cache Shaders Steam",
                    shader,
                );
            }
            let compat = lib
                .join("steamapps")
                .join("compatdata")
                .join(app_id.to_string());
            if compat.is_dir() {
                push_companion(
                    FootprintCategory::SteamShadercache,
                    "Compatdata Steam",
                    compat,
                );
            }
        }
    }

    // 2. Dossiers annexes dans AppData Roaming / Local / ProgramData / My Games
    if !item_keys.is_empty() {
        for (category, label, zone_root) in roots.scan_zones() {
            let Ok(entries) = fs::read_dir(zone_root) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if !meta.is_dir() || should_skip_entry_metadata(&meta) {
                    continue;
                }
                let Some(dir_name) = entry.file_name().to_str().map(ToString::to_string) else {
                    continue;
                };
                let dir_key = normalize_match_key(&dir_name);
                if dir_key.len() < 4 {
                    continue;
                }

                // Correspondance directe sur le nom du programme / dossier d'installation
                if item_keys.iter().any(|k| k == &dir_key) {
                    push_companion(category, label, path);
                    continue;
                }

                // Correspondance 2 niveaux : `<Éditeur>\<Produit>` (ex. AppData\JetBrains\RustRover)
                if let Some(pub_k) = publisher_key.as_deref()
                    && pub_k == dir_key
                    && let Ok(sub_entries) = fs::read_dir(&path)
                {
                    for sub in sub_entries.flatten() {
                        let sub_path = sub.path();
                        let Ok(sub_meta) = fs::symlink_metadata(&sub_path) else {
                            continue;
                        };
                        if !sub_meta.is_dir() || should_skip_entry_metadata(&sub_meta) {
                            continue;
                        }
                        let sub_file_name = sub.file_name();
                        let Some(sub_name) = sub_file_name.to_str() else {
                            continue;
                        };
                        let sub_key = normalize_match_key(sub_name);
                        if item_keys.iter().any(|k| {
                            k == &sub_key || (sub_key.len() >= 5 && sub_key.starts_with(k))
                        }) {
                            push_companion(category, label, sub_path);
                        }
                    }
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    let mut partial = false;
    #[cfg(not(target_os = "macos"))]
    let partial = false;
    #[cfg(target_os = "macos")]
    if let Some(library) = roots.mac_library.as_deref() {
        let mac = crate::mac_leftovers::companion_dirs(
            library,
            item,
            cancel,
            crate::full_disk_access::detect().can_read_protected(),
        );
        companion_dirs.extend(mac.dirs);
        partial = mac.partial;
    }

    companion_dirs.sort_by_key(|a| std::cmp::Reverse(a.size_bytes));
    let companion_total_bytes: u64 = companion_dirs.iter().map(|d| d.size_bytes).sum();
    let combined_total_bytes = item
        .size_bytes
        .unwrap_or(0)
        .saturating_add(companion_total_bytes);

    ItemFootprint {
        item_id: item.id.clone(),
        install_bytes: item.size_bytes,
        companion_dirs,
        companion_total_bytes,
        combined_total_bytes,
        partial,
    }
}

/// Construit l'index des clés et chemins des programmes actuellement installés pour exclure tout faux positif.
pub(crate) struct InstalledIndex {
    exact_keys: HashSet<String>,
    word_tokens: HashSet<String>,
    install_locations: Vec<String>,
}

impl InstalledIndex {
    pub(crate) fn from_items(items: &[InstalledItem]) -> Self {
        let mut exact_keys = HashSet::new();
        let mut word_tokens = HashSet::new();
        let mut install_locations = Vec::new();

        for item in items {
            let name_key = normalize_match_key(&item.name);
            if name_key.len() >= 3 {
                exact_keys.insert(name_key);
            }
            for tok in item.name.split(|c: char| !c.is_ascii_alphanumeric()) {
                let low = tok.to_ascii_lowercase();
                if low.len() >= 4 && !GENERIC_TOKENS.contains(&low.as_str()) {
                    word_tokens.insert(low);
                }
            }

            if let Some(pub_name) = item.publisher.as_deref() {
                let pub_key = normalize_match_key(pub_name);
                if pub_key.len() >= 3 {
                    exact_keys.insert(pub_key);
                }
                for tok in pub_name.split(|c: char| !c.is_ascii_alphanumeric()) {
                    let low = tok.to_ascii_lowercase();
                    if low.len() >= 4 && !GENERIC_TOKENS.contains(&low.as_str()) {
                        word_tokens.insert(low);
                    }
                }
            }

            if let Some(loc) = item.install_location.as_deref() {
                install_locations.push(loc.to_string());
                if let Some(leaf) = Path::new(loc).file_name().and_then(|n| n.to_str()) {
                    let leaf_key = normalize_match_key(leaf);
                    if leaf_key.len() >= 3 {
                        exact_keys.insert(leaf_key);
                    }
                }
            }
        }

        Self {
            exact_keys,
            word_tokens,
            install_locations,
        }
    }

    fn matches_folder(&self, folder_name: &str, full_path: &str) -> bool {
        if self
            .install_locations
            .iter()
            .any(|loc| paths_overlap(loc, full_path))
        {
            return true;
        }
        self.matches_name(folder_name)
    }

    /// Correspondance par nom seulement (nom de dossier contre programmes et éditeurs installés).
    pub(crate) fn matches_name(&self, folder_name: &str) -> bool {
        let key = normalize_match_key(folder_name);
        if key.len() < 3 {
            return true; // Trop court pour affirmer que c'est un résidu
        }
        if self.exact_keys.contains(&key) {
            return true;
        }

        // Vérifier correspondance par sous-chaîne significative avec les programmes/éditeurs installés
        if key.len() >= 4
            && self
                .exact_keys
                .iter()
                .any(|known| known.len() >= 4 && (known.contains(&key) || key.contains(known)))
        {
            return true;
        }

        for tok in folder_name.split(|c: char| !c.is_ascii_alphanumeric()) {
            let low = tok.to_ascii_lowercase();
            if low.len() >= 4
                && !GENERIC_TOKENS.contains(&low.as_str())
                && self.word_tokens.contains(&low)
            {
                return true;
            }
        }

        false
    }
}

/// Détecte les noms de fichiers sensibles (portefeuilles crypto, coffres de mots de passe,
/// clés privées, certificats ou bases de données locales) qui imposent une prudence maximale.
pub fn is_sensitive_file_name(file_name: &str) -> bool {
    let lower = file_name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if lower.starts_with("wallet")
        || matches!(
            lower.as_str(),
            "id_rsa" | "id_ed25519" | "id_ecdsa" | "id_dsa" | "seed.txt" | "recovery.txt"
        )
    {
        return true;
    }
    matches!(
        Path::new(&lower).extension().and_then(|e| e.to_str()),
        Some(
            "kdbx"
                | "key"
                | "pem"
                | "pfx"
                | "p12"
                | "jks"
                | "keystore"
                | "sqlite"
                | "sqlite3"
                | "db"
                | "mdb"
                | "accdb"
                | "ovpn"
        )
    )
}

#[derive(Debug, Clone, Default)]
pub(crate) struct OrphanDirStats {
    pub(crate) size_bytes: u64,
    pub(crate) newest_mtime_secs: Option<u64>,
    pub(crate) contains_sensitive_files: bool,
    /// Au moins un sous-dossier refusé par le système : la taille est alors incomplète.
    pub(crate) unreadable: bool,
}

/// Parcourt un dossier candidat en une seule passe : calcule sa taille réelle, relève la date
/// du fichier le plus récent (évite le biais du `mtime` racine NTFS) et détecte les fichiers sensibles.
pub(crate) fn inspect_orphan_dir(root: &Path, cancel: &AtomicBool) -> Option<OrphanDirStats> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let root_meta = fs::symlink_metadata(root).ok()?;
    if !root_meta.is_dir() || should_skip_entry_metadata(&root_meta) {
        return None;
    }

    let started = Instant::now();
    let mut queue = VecDeque::new();
    queue.push_back((root.to_path_buf(), 0usize));

    let mut stats = OrphanDirStats::default();
    let mut entries_seen: usize = 0;

    while let Some((dir, depth)) = queue.pop_front() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if started.elapsed() >= ORPHAN_MAX_DURATION || entries_seen >= ORPHAN_MAX_ENTRIES {
            break;
        }
        let read_dir = match fs::read_dir(&dir) {
            Ok(read_dir) => read_dir,
            Err(e) => {
                stats.unreadable |= e.kind() == std::io::ErrorKind::PermissionDenied;
                continue;
            }
        };
        for entry in read_dir.flatten() {
            entries_seen += 1;
            if entries_seen >= ORPHAN_MAX_ENTRIES
                || (entries_seen.is_multiple_of(512)
                    && (cancel.load(Ordering::Relaxed) || started.elapsed() >= ORPHAN_MAX_DURATION))
            {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                break;
            }

            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if should_skip_entry_metadata(&meta) {
                continue;
            }

            if meta.is_file() {
                stats.size_bytes = stats
                    .size_bytes
                    .saturating_add(allocated_file_size_bytes(&path, &meta));
                if let Some(secs) = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                {
                    stats.newest_mtime_secs =
                        Some(stats.newest_mtime_secs.map_or(secs, |prev| prev.max(secs)));
                }
                if !stats.contains_sensitive_files
                    && let Some(name) = entry.file_name().to_str()
                    && is_sensitive_file_name(name)
                {
                    stats.contains_sensitive_files = true;
                }
            } else if meta.is_dir() && depth < ORPHAN_MAX_DEPTH {
                queue.push_back((path, depth + 1));
            }
        }
    }

    if stats.newest_mtime_secs.is_none() {
        stats.newest_mtime_secs = root_meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
    }

    Some(stats)
}

/// Calcule le niveau de confiance et l'explication pour un résidu orphelin :
/// - présence de fichiers sensibles -> toujours `Low` ;
/// - `Documents\My Games` -> jamais au-dessus de `Medium` (« sauvegardes probables ») ;
/// - autres zones -> `High` uniquement si inactif >= 90 j et >= 10 Mo.
pub fn classify_orphan_confidence(
    category: FootprintCategory,
    size_bytes: u64,
    inactive_days: Option<u64>,
    contains_sensitive_files: bool,
) -> (OrphanConfidence, String) {
    if contains_sensitive_files {
        let base = if category == FootprintCategory::MyGames {
            "Sauvegardes probables contenant des fichiers sensibles (base de données, clé ou coffre) — vérifiez et archivez avant nettoyage."
        } else {
            "Contient des fichiers sensibles (portefeuille, coffre, clé privée ou base de données) — vérification manuelle requise."
        };
        return (OrphanConfidence::Low, base.to_string());
    }

    if category == FootprintCategory::MyGames {
        return match inactive_days {
            Some(days) if days >= 30 => (
                OrphanConfidence::Medium,
                format!(
                    "Sauvegardes probables d'un jeu désinstallé (dernier fichier modifié il y a {days} jours) — archivez en .zip avant nettoyage."
                ),
            ),
            Some(days) => (
                OrphanConfidence::Low,
                format!(
                    "Sauvegardes probables modifiées récemment (il y a {days} j) — archivez en .zip avant nettoyage."
                ),
            ),
            None => (
                OrphanConfidence::Low,
                "Sauvegardes probables d'un jeu (date indisponible) — archivez en .zip avant nettoyage."
                    .to_string(),
            ),
        };
    }

    match inactive_days {
        Some(days) if days >= 90 && size_bytes >= HIGH_CONFIDENCE_MIN_BYTES => (
            OrphanConfidence::High,
            format!(
                "Aucun programme correspondant détecté et dernier fichier modifié il y a {days} jours."
            ),
        ),
        Some(days) if days >= 30 => (
            OrphanConfidence::Medium,
            format!(
                "Aucun programme correspondant détecté ; dernier fichier modifié il y a {days} jours."
            ),
        ),
        Some(days) => (
            OrphanConfidence::Low,
            format!(
                "Fichier interne modifié récemment (il y a {days} j) — vérifier qu'il ne s'agit pas d'un outil portable."
            ),
        ),
        None => (
            OrphanConfidence::Low,
            "Aucun programme correspondant détecté (date de modification indisponible)."
                .to_string(),
        ),
    }
}

/// Scanne les dossiers `AppData`, `ProgramData` et `Documents\My Games` pour repérer les résidus orphelins
/// probables d'applications déjà désinstallées, avec niveau de confiance et taille réelle.
pub fn scan_orphan_leftovers(
    installed_items: &[InstalledItem],
    roots: &FootprintRoots,
    min_size_bytes: u64,
    now_secs: u64,
    cancel: &AtomicBool,
) -> OrphanScanReport {
    let index = InstalledIndex::from_items(installed_items);
    let mut found: Vec<OrphanLeftover> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut cancelled = false;
    let mut unreadable_paths: Vec<String> = Vec::new();

    'zones: for (category, _, zone_root) in roots.scan_zones() {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let Ok(entries) = fs::read_dir(zone_root) else {
            continue;
        };

        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break 'zones;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_dir() || should_skip_entry_metadata(&meta) {
                continue;
            }

            let Some(folder_name) = entry.file_name().to_str().map(ToString::to_string) else {
                continue;
            };
            if is_protected_folder_name(&folder_name) {
                continue;
            }

            let Some(norm_path) = path.to_str().and_then(normalize_path) else {
                continue;
            };
            if !is_safe_scannable_dir(&norm_path) {
                continue;
            }
            if !seen_paths.insert(norm_path.to_ascii_lowercase()) {
                continue;
            }

            if index.matches_folder(&folder_name, &norm_path) {
                continue;
            }

            let Some(stats) = inspect_orphan_dir(Path::new(&norm_path), cancel) else {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break 'zones;
                }
                continue;
            };
            if stats.unreadable && stats.size_bytes == 0 {
                unreadable_paths.push(norm_path);
                continue;
            }
            if stats.size_bytes < min_size_bytes {
                continue;
            }

            let last_modified_date = stats.newest_mtime_secs.and_then(unix_secs_to_iso_date);
            let inactive_days = stats
                .newest_mtime_secs
                .map(|m| now_secs.saturating_sub(m) / SECONDS_PER_DAY);

            let (confidence, reason) = classify_orphan_confidence(
                category,
                stats.size_bytes,
                inactive_days,
                stats.contains_sensitive_files,
            );

            let id = format!(
                "orphan:{}",
                icon_cache_stem(&norm_path.to_ascii_lowercase())
            );
            found.push(OrphanLeftover {
                id,
                name: folder_name,
                category,
                path: norm_path,
                size_bytes: stats.size_bytes,
                last_modified_date,
                inactive_days,
                confidence,
                reason,
                probable_saves: category == FootprintCategory::MyGames,
                contains_sensitive_files: stats.contains_sensitive_files,
            });
        }
    }

    #[cfg(target_os = "macos")]
    if let Some(library) = roots.mac_library.as_deref().filter(|_| !cancelled) {
        let mac = crate::mac_leftovers::scan(
            library,
            installed_items,
            min_size_bytes,
            now_secs,
            cancel,
            &crate::mac_leftovers::system_app_presence,
            crate::full_disk_access::detect().can_read_protected(),
        );
        found.extend(mac.items);
        unreadable_paths.extend(mac.unreadable);
        cancelled = mac.cancelled;
    }

    // Trier par niveau de confiance (High -> Medium -> Low), puis par taille décroissante
    let conf_rank = |c: OrphanConfidence| match c {
        OrphanConfidence::High => 0u8,
        OrphanConfidence::Medium => 1u8,
        OrphanConfidence::Low => 2u8,
    };
    found.sort_by(|a, b| {
        conf_rank(a.confidence)
            .cmp(&conf_rank(b.confidence))
            .then_with(|| b.size_bytes.cmp(&a.size_bytes))
    });

    let total_bytes: u64 = found.iter().map(|o| o.size_bytes).sum();
    let high_confidence_count = found
        .iter()
        .filter(|o| o.confidence == OrphanConfidence::High)
        .count();
    let scanned_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);

    OrphanScanReport {
        items: found,
        total_bytes,
        high_confidence_count,
        unreadable_paths,
        scanned_at_ms,
        cancelled,
    }
}

/// Valide qu'un dossier orphelin est strictement un sous-dossier réel d'une racine autorisée
/// (et ni protégé, ni lien symbolique, ni dossier système) avant toute opération Corbeille ou Explorateur.
pub fn validate_orphan_target_path(
    target_path: &str,
    roots: &FootprintRoots,
) -> Result<PathBuf, String> {
    #[cfg(target_os = "macos")]
    if let Some(library) = roots.mac_library.as_deref() {
        return crate::mac_leftovers::validate_target(
            target_path,
            library,
            &crate::mac_leftovers::system_app_presence,
        );
    }

    let norm =
        normalize_path(target_path).ok_or_else(|| "Chemin de résidu invalide.".to_string())?;
    if !is_safe_scannable_dir(&norm) {
        return Err("Chemin refusé par les garde-fous système.".to_string());
    }

    let path = Path::new(&norm);
    let folder_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Nom de dossier introuvable.".to_string())?;
    if is_protected_folder_name(folder_name) {
        return Err(format!(
            "Opération bloquée : `{folder_name}` est un dossier protégé."
        ));
    }

    let meta = fs::symlink_metadata(path)
        .map_err(|_| "Ce dossier résiduel n'existe plus sur le disque.".to_string())?;
    if !meta.is_dir() || should_skip_entry_metadata(&meta) {
        return Err(
            "Opération bloquée : la cible doit être un dossier local réel (hors lien symbolique / Cloud)."
                .to_string(),
        );
    }

    let canonical_target = fs::canonicalize(path)
        .map_err(|_| "Impossible de résoudre le chemin canonique du dossier.".to_string())?;

    // Vérifier que le dossier appartient strictement à l'une des 4 racines autorisées (et n'est pas la racine elle-même)
    let inside_allowed_root = roots.scan_zones().into_iter().any(|(_, _, root)| {
        let Ok(canon_root) = fs::canonicalize(root) else {
            return false;
        };
        canonical_target != canon_root && canonical_target.starts_with(&canon_root)
    });

    if !inside_allowed_root {
        return Err(
            "Opération bloquée : le dossier ne se situe pas dans une zone AppData / ProgramData / My Games autorisée."
                .to_string(),
        );
    }

    Ok(canonical_target)
}

/// Politique de la Corbeille Windows sur un volume (injectable dans les tests unitaires).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecycleBinPolicy {
    pub disabled: bool,
    pub max_capacity_bytes: Option<u64>,
}

/// Vérifie qu'un dossier de taille `folder_bytes` peut être placé dans la Corbeille
/// sans jamais risquer une suppression définitive silencieuse.
pub fn ensure_fits_recycle_bin(folder_bytes: u64, policy: &RecycleBinPolicy) -> Result<(), String> {
    if policy.disabled {
        return Err(
            "Envoi refusé : la Corbeille Windows est désactivée sur ce lecteur (risque de suppression définitive)."
                .to_string(),
        );
    }
    if let Some(max_bytes) = policy.max_capacity_bytes
        && folder_bytes > max_bytes
    {
        return Err(format!(
            "Envoi refusé : ce dossier ({} Mo) dépasse la capacité maximale de la Corbeille sur ce lecteur ({} Mo). Archivez-le ou videz/agrandissez la Corbeille.",
            folder_bytes / (1024 * 1024),
            max_bytes / (1024 * 1024),
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn query_recycle_bin_item_count(volume_root: &str) -> Option<i64> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};

    let wide: Vec<u16> = OsStr::new(volume_root)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    let hr = unsafe { SHQueryRecycleBinW(wide.as_ptr(), &mut info) };
    if hr == 0 {
        Some(info.i64NumItems)
    } else {
        None
    }
}

#[cfg(windows)]
fn read_volume_recycle_bin_policy(volume_root: &str) -> RecycleBinPolicy {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let mut policy = RecycleBinPolicy {
        disabled: false,
        max_capacity_bytes: None,
    };

    let wide_root: Vec<u16> = OsStr::new(volume_root)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut vol_buf = [0u16; 128];
    let ok = unsafe {
        GetVolumeNameForVolumeMountPointW(
            wide_root.as_ptr(),
            vol_buf.as_mut_ptr(),
            vol_buf.len() as u32,
        )
    };
    if ok == 0 {
        return policy;
    }

    let len = vol_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(vol_buf.len());
    let vol_name = String::from_utf16_lossy(&vol_buf[..len]);
    // Format attendu : `\\?\Volume{GUID}\` -> extraire `{GUID}`
    let Some(start) = vol_name.find('{') else {
        return policy;
    };
    let Some(end) = vol_name.find('}') else {
        return policy;
    };
    if end <= start {
        return policy;
    }
    let guid = &vol_name[start..=end];

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key_path = format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\BitBucket\\Volume\\{guid}"
    );
    if let Ok(key) = hkcu.open_subkey(&key_path) {
        if let Ok(nuke) = key.get_value::<u32, _>("NukeOnDelete")
            && nuke != 0
        {
            policy.disabled = true;
        }
        if let Ok(max_mb) = key.get_value::<u32, _>("MaxCapacity")
            && max_mb > 0
        {
            policy.max_capacity_bytes = Some(u64::from(max_mb) * 1024 * 1024);
        }
    }

    policy
}

/// Envoie un dossier validé vers la **Corbeille Windows** via `SHFileOperationW` (`FOF_ALLOWUNDO | FOF_WANTNUKEWARNING`).
/// Refuse l'opération si la Corbeille est désactivée ou trop petite pour le dossier, et vérifie après coup
/// que le dossier a bien disparu et rejoint la Corbeille. Jamais de suppression définitive silencieuse.
#[cfg(windows)]
pub fn send_orphan_to_recycle_bin(target_path: &str, roots: &FootprintRoots) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FOF_WANTNUKEWARNING,
        SHFILEOPSTRUCTW, SHFileOperationW,
    };

    let canonical = validate_orphan_target_path(target_path, roots)?;
    let raw_str = canonical
        .to_str()
        .ok_or_else(|| "Chemin canonique non UTF-8.".to_string())?;
    let clean_win_path = raw_str.strip_prefix("\\\\?\\").unwrap_or(raw_str);

    // 1. Vérifier avant l'appel que la Corbeille du volume est active et suffisamment grande
    let volume_root = if clean_win_path.len() >= 2 && clean_win_path.as_bytes()[1] == b':' {
        format!("{}\\", &clean_win_path[..2])
    } else {
        return Err("Envoi refusé : impossible d'identifier le lecteur cible.".to_string());
    };

    let cancel = AtomicBool::new(false);
    let folder_bytes = compute_dir_size_bytes(&canonical, &cancel).unwrap_or(0);
    let policy = read_volume_recycle_bin_policy(&volume_root);
    ensure_fits_recycle_bin(folder_bytes, &policy)?;

    let before_count = query_recycle_bin_item_count(&volume_root);

    // SHFileOperationW exige une liste de chaînes UTF-16 doublement terminée par NUL (\0\0).
    // FOF_WANTNUKEWARNING surcharge FOF_NOCONFIRMATION si Windows devait détruire définitivement.
    let wide: Vec<u16> = OsStr::new(clean_win_path)
        .encode_wide()
        .chain([0u16, 0u16])
        .collect();

    let mut op = SHFILEOPSTRUCTW {
        hwnd: null_mut(),
        wFunc: FO_DELETE,
        pFrom: wide.as_ptr(),
        pTo: null(),
        fFlags: (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FOF_NOCONFIRMATION | FOF_SILENT) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: null_mut(),
        lpszProgressTitle: null(),
    };

    // SAFETY: `wide` reste vivant pendant tout l'appel et se termine par `\0\0`.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.fAnyOperationsAborted != 0 {
        return Err(format!(
            "Envoi vers la Corbeille annulé ou impossible (code {code}). Le dossier n'a pas été supprimé définitivement."
        ));
    }

    // 2. Vérifier après coup que le dossier a bien été déplacé dans la Corbeille
    if canonical.exists() {
        return Err(
            "Le dossier est toujours présent sur le disque après l'opération Corbeille."
                .to_string(),
        );
    }
    if let (Some(before), Some(after)) = (before_count, query_recycle_bin_item_count(&volume_root))
        && after <= before
    {
        return Err(
            "Avertissement : le compteur de la Corbeille n'a pas augmenté après l'opération."
                .to_string(),
        );
    }

    Ok(())
}

/// Met un reste validé à la Corbeille du Mac, puis vérifie qu'il s'y trouve (MOK-52).
#[cfg(target_os = "macos")]
pub fn send_orphan_to_recycle_bin(target_path: &str, roots: &FootprintRoots) -> Result<(), String> {
    let canonical = validate_orphan_target_path(target_path, roots)?;
    crate::mac_uninstall::move_to_trash(&canonical).map(drop)
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn send_orphan_to_recycle_bin(
    _target_path: &str,
    _roots: &FootprintRoots,
) -> Result<(), String> {
    Err("L'envoi vers la Corbeille n'est pas pris en charge sur ce système.".to_string())
}

/// Dossier par défaut pour les archives `.zip` de sauvegarde avant nettoyage (`Documents\Mokuro-Backups`).
pub fn default_orphan_backups_dir() -> Result<PathBuf, String> {
    #[cfg(windows)]
    let home = env::var("USERPROFILE");
    #[cfg(not(windows))]
    let home = env::var("HOME");
    let home = home.map_err(|_| {
        "Impossible de localiser le dossier Documents de l'utilisateur.".to_string()
    })?;
    Ok(PathBuf::from(home).join("Documents").join("Mokuro-Backups"))
}

/// Ajoute à une archive tous les fichiers d'un dossier, sous `prefix` (vide ou finissant par
/// `/`). Liens symboliques, points d'analyse et placeholders cloud sont ignorés.
pub(crate) fn write_dir_into_zip<W: std::io::Write + std::io::Seek>(
    zip_writer: &mut zip::ZipWriter<W>,
    root: &Path,
    prefix: &str,
    options: zip::write::SimpleFileOptions,
) -> Result<usize, String> {
    let mut queue = VecDeque::new();
    queue.push_back((root.to_path_buf(), 0usize));
    let mut files_archived = 0usize;

    while let Some((dir, depth)) = queue.pop_front() {
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if should_skip_entry_metadata(&meta) {
                continue;
            }
            if meta.is_dir() && depth < ORPHAN_MAX_DEPTH {
                queue.push_back((path, depth + 1));
            } else if meta.is_file() {
                let Ok(rel) = path.strip_prefix(root) else {
                    continue;
                };
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                if rel_str.is_empty() || rel_str.split('/').any(|seg| seg == "..") {
                    continue;
                }
                zip_writer
                    .start_file(format!("{prefix}{rel_str}"), options)
                    .map_err(|e| format!("Erreur d'écriture dans l'archive .zip : {e}"))?;
                let mut src = fs::File::open(&path)
                    .map_err(|e| format!("Impossible de lire le fichier à archiver : {e}"))?;
                std::io::copy(&mut src, zip_writer)
                    .map_err(|e| format!("Erreur de copie dans l'archive .zip : {e}"))?;
                files_archived += 1;
            }
        }
    }
    Ok(files_archived)
}

pub const ORPHAN_ARCHIVE_FORMAT: &str = "mokuro-orphan-backup";
const ORPHAN_MANIFEST_NAME: &str = "mokuro-orphan.json";
const MAX_ORPHAN_RESTORE_ENTRIES: usize = 100_000;
const MAX_ORPHAN_MANIFEST_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct OrphanArchiveManifest {
    format: String,
    version: u32,
    name: String,
    original_path: String,
    is_file: bool,
    created_at_secs: u64,
    files_archived: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OrphanArchiveInfo {
    pub file_name: String,
    pub path: String,
    pub size_bytes: u64,
    pub created_at: Option<String>,
    pub name: String,
    pub original_path: Option<String>,
    pub files_archived: Option<usize>,
    pub can_restore: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OrphanRestoreResult {
    pub restored_path: String,
    pub files_restored: usize,
    /// Dossier ou fichier déjà présent, renommé à côté plutôt qu'écrasé.
    pub set_aside: Option<String>,
}

/// Vérifie qu'un nom de fichier d'archive de résidu `.zip` est sûr (un seul segment).
pub fn is_safe_orphan_archive_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 160
        && name.ends_with(".zip")
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn format_unix_secs_iso_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;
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
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{min:02}:{sec:02} UTC")
}

/// Archive un dossier orphelin validé dans une archive `.zip` sûre (hors liens symboliques et
/// plafonnée à 2 Go) avec manifeste `mokuro-orphan.json` pour la restauration (MOK-124).
pub fn archive_orphan_to_zip(
    target_path: &str,
    roots: &FootprintRoots,
    backups_dir: &Path,
) -> Result<OrphanArchiveResult, String> {
    let canonical = validate_orphan_target_path(target_path, roots)?;
    let cancel = AtomicBool::new(false);
    let total_bytes = if canonical.is_file() {
        fs::metadata(&canonical).map(|m| m.len()).unwrap_or(0)
    } else {
        compute_dir_size_bytes(&canonical, &cancel).unwrap_or(0)
    };
    if total_bytes > MAX_ARCHIVE_SOURCE_BYTES {
        return Err(format!(
            "Archivage refusé : le dossier dépasse le plafond de sécurité de {} Go.",
            MAX_ARCHIVE_SOURCE_BYTES / (1024 * 1024 * 1024)
        ));
    }

    fs::create_dir_all(backups_dir)
        .map_err(|e| format!("Impossible de créer le dossier de sauvegarde : {e}"))?;

    let raw_name = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("archive");
    let safe_name: String = raw_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe_name = safe_name.trim_matches('_');
    let safe_name = if safe_name.is_empty() {
        "archive"
    } else {
        safe_name
    };

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut final_path = backups_dir.join(format!("{safe_name}-{stamp}.zip"));
    let mut suffix = 2u32;
    while final_path.exists() && suffix <= 1000 {
        final_path = backups_dir.join(format!("{safe_name}-{stamp}-{suffix}.zip"));
        suffix += 1;
    }
    let tmp_path = final_path.with_extension("zip.tmp");

    let clean_original = canonical
        .to_string_lossy()
        .strip_prefix("\\\\?\\")
        .map(ToString::to_string)
        .unwrap_or_else(|| canonical.to_string_lossy().to_string());
    let is_file = canonical.is_file();

    let write_res = (|| -> Result<usize, String> {
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|e| format!("Impossible de créer l'archive temporaire : {e}"))?;
        let mut zip_writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        let files_archived = if is_file {
            // Fichier isolé (préférences macOS).
            zip_writer
                .start_file(format!("data/{raw_name}"), options)
                .map_err(|e| format!("Erreur d'écriture dans l'archive .zip : {e}"))?;
            let mut src = fs::File::open(&canonical)
                .map_err(|e| format!("Impossible de lire le fichier à archiver : {e}"))?;
            std::io::copy(&mut src, &mut zip_writer)
                .map_err(|e| format!("Erreur de copie dans l'archive .zip : {e}"))?;
            1
        } else {
            write_dir_into_zip(&mut zip_writer, &canonical, "data/", options)?
        };

        let manifest = OrphanArchiveManifest {
            format: ORPHAN_ARCHIVE_FORMAT.to_string(),
            version: 1,
            name: raw_name.to_string(),
            original_path: clean_original,
            is_file,
            created_at_secs: stamp,
            files_archived,
        };
        zip_writer
            .start_file(ORPHAN_MANIFEST_NAME, options)
            .map_err(|e| format!("Erreur d'écriture du manifeste .zip : {e}"))?;
        let json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
        zip_writer
            .write_all(&json)
            .map_err(|e| format!("Erreur d'écriture du manifeste .zip : {e}"))?;

        let mut finished = zip_writer
            .finish()
            .map_err(|e| format!("Impossible de finaliser l'archive .zip : {e}"))?;
        let _ = finished.flush();
        Ok(files_archived)
    })();

    let files_archived = match write_res {
        Ok(count) => count,
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    };

    fs::rename(&tmp_path, &final_path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("Impossible de finaliser le fichier d'archive : {e}")
    })?;
    let archive_bytes = fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);

    Ok(OrphanArchiveResult {
        archive_path: final_path.to_string_lossy().to_string(),
        files_archived,
        archive_bytes,
    })
}

fn read_orphan_manifest(zip_path: &Path) -> Option<OrphanArchiveManifest> {
    let file = fs::File::open(zip_path).ok()?;
    let mut zip = zip::ZipArchive::new(file).ok()?;
    let entry = zip.by_name(ORPHAN_MANIFEST_NAME).ok()?;
    if entry.size() > MAX_ORPHAN_MANIFEST_BYTES {
        return None;
    }
    let manifest: OrphanArchiveManifest =
        serde_json::from_reader(entry.take(MAX_ORPHAN_MANIFEST_BYTES)).ok()?;
    if manifest.format == ORPHAN_ARCHIVE_FORMAT && manifest.version == 1 {
        Some(manifest)
    } else {
        None
    }
}

/// Liste les archives `.zip` de résidus dans `Documents/Mokuro-Backups`, du plus récent au plus ancien.
pub fn list_orphan_archives(backups_dir: &Path) -> Vec<OrphanArchiveInfo> {
    let Ok(entries) = fs::read_dir(backups_dir) else {
        return Vec::new();
    };
    let mut items: Vec<(u64, OrphanArchiveInfo)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || should_skip_entry_metadata(&meta) {
            continue;
        }
        let Some(file_name) = entry.file_name().to_str().map(ToString::to_string) else {
            continue;
        };
        if !is_safe_orphan_archive_filename(&file_name) {
            continue;
        }
        let manifest = read_orphan_manifest(&path);
        let mtime_secs = manifest
            .as_ref()
            .map(|m| m.created_at_secs)
            .filter(|&ts| ts > 0)
            .or_else(|| {
                meta.modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
            })
            .unwrap_or(0);
        let created_at = (mtime_secs > 0).then(|| format_unix_secs_iso_utc(mtime_secs));
        let display_name = manifest
            .as_ref()
            .map(|m| m.name.clone())
            .unwrap_or_else(|| {
                file_name
                    .strip_suffix(".zip")
                    .unwrap_or(&file_name)
                    .to_string()
            });
        let can_restore = manifest.is_some();
        items.push((
            mtime_secs,
            OrphanArchiveInfo {
                file_name,
                path: path.to_string_lossy().to_string(),
                size_bytes: meta.len(),
                created_at,
                name: display_name,
                original_path: manifest.as_ref().map(|m| m.original_path.clone()),
                files_archived: manifest.as_ref().map(|m| m.files_archived),
                can_restore,
            },
        ));
    }
    items.sort_by_key(|(ts, _)| std::cmp::Reverse(*ts));
    items.into_iter().take(100).map(|(_, info)| info).collect()
}

fn allowed_orphan_restore_parents(roots: &FootprintRoots) -> Vec<PathBuf> {
    let mut parents: Vec<PathBuf> = roots
        .scan_zones()
        .into_iter()
        .filter_map(|(_, _, p)| fs::canonicalize(p).ok())
        .collect();
    if let Some(lib) = roots.mac_library.as_deref() {
        for sub in [
            "Application Support",
            "Caches",
            "Preferences",
            "Containers",
            "Group Containers",
            "Saved Application State",
            "Logs",
            "HTTPStorages",
            "WebKit",
        ] {
            if let Ok(canon) = fs::canonicalize(lib.join(sub)) {
                parents.push(canon);
            }
        }
    }
    parents
}

fn resolve_orphan_restore_target(
    original: &str,
    is_file: bool,
    roots: &FootprintRoots,
) -> Result<PathBuf, String> {
    let refused = || format!("Emplacement refusé pour la restauration du résidu : {original}");
    let target = PathBuf::from(original);
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(refused)?;
    if name.is_empty()
        || name == "."
        || name == ".."
        || is_protected_folder_name(name)
        || target
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(refused());
    }
    let parent = target.parent().ok_or_else(refused)?;
    let parent_meta = fs::symlink_metadata(parent).map_err(|_| refused())?;
    if !parent_meta.is_dir() || should_skip_entry_metadata(&parent_meta) {
        return Err(refused());
    }
    let canonical_parent = fs::canonicalize(parent).map_err(|_| refused())?;
    let allowed = allowed_orphan_restore_parents(roots);
    if !allowed.contains(&canonical_parent) {
        return Err(refused());
    }
    let resolved = canonical_parent.join(name);
    if let Ok(meta) = fs::symlink_metadata(&resolved) {
        if should_skip_entry_metadata(&meta) {
            return Err(refused());
        }
        if is_file && !meta.is_file() {
            return Err(refused());
        }
        if !is_file && !meta.is_dir() {
            return Err(refused());
        }
    }
    if !is_file && !is_safe_scannable_dir(&resolved.to_string_lossy()) {
        return Err(refused());
    }
    Ok(resolved)
}

fn dir_is_non_empty(dir: &Path) -> bool {
    fs::read_dir(dir)
        .map(|mut it| it.next().is_some())
        .unwrap_or(false)
}

/// Restaure une archive `.zip` de résidu à son emplacement d'origine validé, sans jamais écraser
/// un dossier/fichier déjà présent (renommé `… avant restauration <date>` à côté, MOK-124).
pub fn restore_orphan_archive(
    backups_dir: &Path,
    file_name: &str,
    roots: &FootprintRoots,
    now_secs: u64,
) -> Result<OrphanRestoreResult, String> {
    if !is_safe_orphan_archive_filename(file_name) {
        return Err("Nom d'archive de résidu invalide.".to_string());
    }
    let archive_path = backups_dir.join(file_name);
    let meta = fs::symlink_metadata(&archive_path)
        .map_err(|_| "Archive de résidu introuvable.".to_string())?;
    if !meta.is_file() || should_skip_entry_metadata(&meta) {
        return Err("Archive de résidu invalide ou lien symbolique refusé.".to_string());
    }

    let file = fs::File::open(&archive_path)
        .map_err(|e| format!("Impossible d'ouvrir l'archive : {e}"))?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|_| "Ce fichier n'est pas une archive .zip valide.".to_string())?;
    if zip.len() > MAX_ORPHAN_RESTORE_ENTRIES {
        return Err("Archive refusée : trop de fichiers.".to_string());
    }

    let manifest: OrphanArchiveManifest = {
        let entry = zip.by_name(ORPHAN_MANIFEST_NAME).map_err(|_| {
            "Cette archive ne contient pas d'emplacement d'origine : ouvrez le dossier pour la restaurer manuellement."
                .to_string()
        })?;
        if entry.size() > MAX_ORPHAN_MANIFEST_BYTES {
            return Err("Archive refusée : manifeste invalide.".to_string());
        }
        serde_json::from_reader(entry.take(MAX_ORPHAN_MANIFEST_BYTES))
            .map_err(|_| "Archive refusée : manifeste illisible.".to_string())?
    };
    if manifest.format != ORPHAN_ARCHIVE_FORMAT || manifest.version != 1 {
        return Err("Version d'archive de résidu non prise en charge.".to_string());
    }

    let mut declared = 0u64;
    for idx in 0..zip.len() {
        declared = declared.saturating_add(zip.by_index(idx).map(|e| e.size()).unwrap_or(u64::MAX));
    }
    if declared > MAX_ARCHIVE_SOURCE_BYTES {
        return Err("Archive refusée : son contenu dépasse le plafond de sécurité.".to_string());
    }

    let target = resolve_orphan_restore_target(&manifest.original_path, manifest.is_file, roots)?;

    let mut set_aside = None;
    let needs_aside = if manifest.is_file {
        target.exists()
    } else {
        dir_is_non_empty(&target)
    };
    if needs_aside {
        let base_name = target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("residu");
        let date = unix_secs_to_iso_date(now_secs).unwrap_or_else(|| now_secs.to_string());
        let mut aside = target.with_file_name(format!("{base_name} avant restauration {date}"));
        let mut n = 2u32;
        while aside.exists() {
            aside = target.with_file_name(format!("{base_name} avant restauration {date} ({n})"));
            n += 1;
        }
        fs::rename(&target, &aside)
            .map_err(|e| format!("Impossible de mettre de côté l'existant : {e}"))?;
        set_aside = Some(aside.to_string_lossy().into_owned());
    }

    let mut files_restored = 0usize;
    let mut written = 0u64;
    if manifest.is_file {
        let expected = format!("data/{}", manifest.name);
        let mut entry = zip
            .by_name(&expected)
            .map_err(|_| "Fichier manquant dans l'archive de résidu.".to_string())?;
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|e| format!("Impossible d'écrire le fichier restauré : {e}"))?;
        let copied = std::io::copy(
            &mut (&mut entry).take(MAX_ARCHIVE_SOURCE_BYTES.saturating_add(1)),
            &mut out,
        )
        .map_err(|e| format!("Erreur pendant la restauration : {e}"))?;
        if copied > MAX_ARCHIVE_SOURCE_BYTES {
            return Err(
                "Restauration interrompue : le contenu dépasse le plafond de sécurité.".to_string(),
            );
        }
        files_restored = 1;
    } else {
        fs::create_dir_all(&target)
            .map_err(|e| format!("Impossible de créer le dossier de destination : {e}"))?;
        for idx in 0..zip.len() {
            let mut entry = zip
                .by_index(idx)
                .map_err(|e| format!("Archive illisible : {e}"))?;
            if entry.is_dir() {
                continue;
            }
            let Some(relative) = entry
                .enclosed_name()
                .and_then(|p| p.strip_prefix("data/").ok().map(Path::to_path_buf))
            else {
                continue;
            };
            if relative.as_os_str().is_empty() {
                continue;
            }
            let destination = target.join(&relative);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Impossible de créer un sous-dossier : {e}"))?;
            }
            let mut out = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&destination)
                .map_err(|e| format!("Impossible d'écrire un fichier restauré : {e}"))?;
            let remaining = MAX_ARCHIVE_SOURCE_BYTES.saturating_sub(written);
            let copied = std::io::copy(
                &mut (&mut entry).take(remaining.saturating_add(1)),
                &mut out,
            )
            .map_err(|e| format!("Erreur pendant la restauration : {e}"))?;
            written = written.saturating_add(copied);
            if written > MAX_ARCHIVE_SOURCE_BYTES {
                return Err(
                    "Restauration interrompue : le contenu dépasse le plafond de sécurité."
                        .to_string(),
                );
            }
            files_restored += 1;
        }
    }

    Ok(OrphanRestoreResult {
        restored_path: target.to_string_lossy().into_owned(),
        files_restored,
        set_aside,
    })
}

/// Ouvre le dossier des archives de résidus (`Documents/Mokuro-Backups`) dans l'explorateur système.
pub fn open_orphan_backups_dir(backups_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(backups_dir)
        .map_err(|e| format!("Impossible de créer le dossier des archives : {e}"))?;

    #[cfg(windows)]
    {
        let explorer = format!("{}\\explorer.exe", crate::actions::windows_dir());
        std::process::Command::new(explorer)
            .arg(backups_dir)
            .spawn()
            .map_err(|e| format!("Impossible d'ouvrir l'Explorateur : {e}"))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open")
            .arg(backups_dir)
            .spawn()
            .map_err(|e| format!("Impossible d'ouvrir le Finder : {e}"))?;
        Ok(())
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err("Ouverture du dossier non prise en charge sur ce système.".to_string())
    }
}

/// Ouvre un dossier résiduel validé dans `C:\Windows\explorer.exe` sans shell.
#[cfg(windows)]
pub fn open_orphan_directory(target_path: &str, roots: &FootprintRoots) -> Result<(), String> {
    use std::process::Command;

    let canonical = validate_orphan_target_path(target_path, roots)?;
    let raw_str = canonical
        .to_str()
        .ok_or_else(|| "Chemin canonique non UTF-8.".to_string())?;
    let clean_win_path = raw_str.strip_prefix("\\\\?\\").unwrap_or(raw_str);

    Command::new("C:\\Windows\\explorer.exe")
        .arg(clean_win_path)
        .current_dir("C:\\Windows\\System32")
        .spawn()
        .map_err(|e| format!("Impossible d'ouvrir l'Explorateur Windows : {e}"))?;

    Ok(())
}

/// Révèle un dossier résiduel validé dans le Finder (MOK-58).
#[cfg(target_os = "macos")]
pub fn open_orphan_directory(target_path: &str, roots: &FootprintRoots) -> Result<(), String> {
    let canonical = validate_orphan_target_path(target_path, roots)?;
    crate::actions::reveal_in_finder(&canonical)
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn open_orphan_directory(_target_path: &str, _roots: &FootprintRoots) -> Result<(), String> {
    Err("L'ouverture de dossier n'est pas prise en charge sur ce système.".to_string())
}

/// Index autoritaire en mémoire des résidus détectés (`orphan_id` -> `OrphanLeftover`).
#[derive(Default)]
pub struct OrphanStore {
    by_id: std::sync::RwLock<HashMap<String, OrphanLeftover>>,
}

impl OrphanStore {
    pub fn replace_all(&self, items: &[OrphanLeftover]) {
        if let Ok(mut map) = self.by_id.write() {
            map.clear();
            for item in items {
                map.insert(item.id.clone(), item.clone());
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<OrphanLeftover> {
        self.by_id.read().ok().and_then(|map| map.get(id).cloned())
    }

    pub fn remove(&self, id: &str) {
        if let Ok(mut map) = self.by_id.write() {
            map.remove(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ItemKind, ItemSource, SizeSource};

    fn unique_temp_dir(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mokuro_{prefix}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    #[cfg_attr(
        not(windows),
        ignore = "normalize_path suppose des chemins Windows (MOK-44)"
    )]
    fn computes_companion_footprint_for_appdata_mygames_and_steam_shaders() {
        let temp = unique_temp_dir("footprint");
        let roaming = temp.join("AppDataRoaming");
        let local = temp.join("AppDataLocal");
        let my_games = temp.join("MyGames");
        let steam_lib = temp.join("SteamLib");

        let game_saves = my_games.join("Nebula Drift");
        let steam_shaders = steam_lib
            .join("steamapps")
            .join("shadercache")
            .join("900100");
        let app_roaming = roaming.join("SynthEditor");

        fs::create_dir_all(&game_saves).unwrap();
        fs::create_dir_all(&steam_shaders).unwrap();
        fs::create_dir_all(&app_roaming).unwrap();
        fs::create_dir_all(&local).unwrap();

        fs::write(game_saves.join("save.dat"), vec![0u8; 4096]).unwrap();
        fs::write(steam_shaders.join("pipeline.bin"), vec![1u8; 8192]).unwrap();
        fs::write(app_roaming.join("config.json"), vec![2u8; 2048]).unwrap();

        let roots = FootprintRoots {
            appdata_roaming: Some(roaming),
            appdata_local: Some(local),
            program_data: None,
            my_games: Some(my_games),
            steam_libraries: vec![steam_lib],
            mac_library: None,
        };

        let game = InstalledItem {
            id: "steam:900100".to_string(),
            name: "Nebula Drift".to_string(),
            kind: ItemKind::Game,
            source: ItemSource::Steam,
            publisher: Some("Starlight".to_string()),
            version: None,
            install_location: Some(
                temp.join("Games")
                    .join("Nebula Drift")
                    .to_string_lossy()
                    .to_string(),
            ),
            drive: Some("C:".to_string()),
            size_bytes: Some(50_000),
            size_source: SizeSource::SteamManifest,
            install_date: None,
            version_date: None,
            last_used_at: None,
            uninstall_string: None,
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: Some(900_100),
            startup_impact: Default::default(),
            startup_entries: Vec::new(),
        };

        let cancel = AtomicBool::new(false);
        let fp = compute_item_footprint(&game, &roots, &cancel);
        assert_eq!(fp.companion_dirs.len(), 2);
        assert_eq!(fp.companion_total_bytes, 4096 + 8192);
        assert_eq!(fp.combined_total_bytes, 50_000 + 4096 + 8192);

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    #[cfg_attr(
        not(windows),
        ignore = "normalize_path suppose des chemins Windows (MOK-44)"
    )]
    fn detects_orphan_leftovers_and_excludes_protected_and_installed_dirs() {
        let temp = unique_temp_dir("orphans");
        let local = temp.join("AppDataLocal");
        let roaming = temp.join("AppDataRoaming");

        // 1. Dossier protégé système -> doit être exclu
        let protected = local.join("Microsoft");
        // 2. Dossier d'un programme installé -> doit être exclu
        let installed_dir = roaming.join("SynthEditor");
        // 3. Vrai résidu orphelin d'un ancien logiciel désinstallé
        let orphan_dir = local.join("OldRemovedSuite");

        fs::create_dir_all(&protected).unwrap();
        fs::create_dir_all(&installed_dir).unwrap();
        fs::create_dir_all(&orphan_dir).unwrap();

        fs::write(protected.join("sys.dat"), vec![0u8; 4096]).unwrap();
        fs::write(installed_dir.join("cfg.dat"), vec![0u8; 4096]).unwrap();
        fs::write(orphan_dir.join("cache.bin"), vec![0u8; 8192]).unwrap();

        let roots = FootprintRoots {
            appdata_roaming: Some(roaming),
            appdata_local: Some(local.clone()),
            program_data: None,
            my_games: None,
            steam_libraries: Vec::new(),
            mac_library: None,
        };

        let installed = vec![InstalledItem {
            id: "reg:hklm64:SynthEditor".to_string(),
            name: "SynthEditor".to_string(),
            kind: ItemKind::Program,
            source: ItemSource::RegistryHklm64,
            publisher: Some("Acme".to_string()),
            version: None,
            install_location: Some("C:\\Program Files\\SynthEditor".to_string()),
            drive: Some("C:".to_string()),
            size_bytes: Some(10_000),
            size_source: SizeSource::DiskExact,
            install_date: None,
            version_date: None,
            last_used_at: None,
            uninstall_string: None,
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: None,
            startup_impact: Default::default(),
            startup_entries: Vec::new(),
        }];

        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let cancel = AtomicBool::new(false);
        let report = scan_orphan_leftovers(&installed, &roots, 1024, now_secs, &cancel);

        assert_eq!(report.items.len(), 1);
        assert_eq!(report.items[0].name, "OldRemovedSuite");
        assert_eq!(report.items[0].size_bytes, 8192);
        assert_eq!(report.total_bytes, 8192);

        // Validation sécurité : la cible orpheline est autorisée, la racine et le dossier protégé sont rejetés
        assert!(validate_orphan_target_path(&report.items[0].path, &roots).is_ok());
        assert!(validate_orphan_target_path(local.to_str().unwrap(), &roots).is_err());
        assert!(validate_orphan_target_path(protected.to_str().unwrap(), &roots).is_err());

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn rejects_recycle_bin_when_folder_exceeds_capacity_or_bin_disabled() {
        let too_small = RecycleBinPolicy {
            disabled: false,
            max_capacity_bytes: Some(50 * 1024 * 1024),
        };
        assert!(ensure_fits_recycle_bin(100 * 1024 * 1024, &too_small).is_err());
        assert!(ensure_fits_recycle_bin(10 * 1024 * 1024, &too_small).is_ok());

        let disabled = RecycleBinPolicy {
            disabled: true,
            max_capacity_bytes: Some(1024 * 1024 * 1024),
        };
        assert!(ensure_fits_recycle_bin(1024, &disabled).is_err());
    }

    #[test]
    fn caps_my_games_at_medium_and_sensitive_files_at_low() {
        // My Games inactif depuis 400 jours et 100 Mo -> jamais High
        let (conf_mg, reason_mg) = classify_orphan_confidence(
            FootprintCategory::MyGames,
            100 * 1024 * 1024,
            Some(400),
            false,
        );
        assert_eq!(conf_mg, OrphanConfidence::Medium);
        assert!(reason_mg.to_lowercase().contains("sauvegardes probables"));

        // Dossier AppData ancien et volumineux mais avec fichier sensible -> Low
        let (conf_sens, _) = classify_orphan_confidence(
            FootprintCategory::AppdataRoaming,
            200 * 1024 * 1024,
            Some(400),
            true,
        );
        assert_eq!(conf_sens, OrphanConfidence::Low);
        assert!(is_sensitive_file_name("wallet.dat"));
        assert!(is_sensitive_file_name("passwords.kdbx"));
        assert!(is_sensitive_file_name("client.pfx"));
        assert!(is_sensitive_file_name("data.sqlite3"));
        assert!(!is_sensitive_file_name("shader_cache.bin"));
    }

    #[test]
    #[cfg_attr(
        not(windows),
        ignore = "normalize_path suppose des chemins Windows (MOK-44)"
    )]
    fn uses_newest_internal_file_mtime_and_archives_to_zip() {
        let temp = unique_temp_dir("mok26_mtime_zip");
        let local = temp.join("AppDataLocal");
        let my_games = temp.join("MyGames");
        let backups = temp.join("Backups");

        let nested_dir = local.join("OldLookApp").join("sub").join("deep");
        let save_dir = my_games.join("AncientRPG");
        fs::create_dir_all(&nested_dir).unwrap();
        fs::create_dir_all(&save_dir).unwrap();

        // Fichier interne récent (maintenant) dans un sous-dossier profond
        fs::write(nested_dir.join("active.dat"), vec![1u8; 4096]).unwrap();
        // Sauvegarde dans My Games
        fs::write(save_dir.join("slot1.sav"), vec![2u8; 4096]).unwrap();
        // Dossier avec fichier sensible
        let wallet_dir = local.join("CryptoTool");
        fs::create_dir_all(&wallet_dir).unwrap();
        fs::write(wallet_dir.join("wallet.dat"), vec![3u8; 4096]).unwrap();

        let roots = FootprintRoots {
            appdata_roaming: None,
            appdata_local: Some(local),
            program_data: None,
            my_games: Some(my_games),
            steam_libraries: Vec::new(),
            mac_library: None,
        };

        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let cancel = AtomicBool::new(false);
        let report = scan_orphan_leftovers(&[], &roots, 1024, now_secs, &cancel);
        assert!(!report.cancelled);

        let active_item = report
            .items
            .iter()
            .find(|i| i.name == "OldLookApp")
            .expect("OldLookApp détecté");
        // Le fichier interne vient d'être écrit -> inactivité = 0 j -> jamais High
        assert_eq!(active_item.inactive_days, Some(0));
        assert_eq!(active_item.confidence, OrphanConfidence::Low);

        let save_item = report
            .items
            .iter()
            .find(|i| i.name == "AncientRPG")
            .expect("AncientRPG détecté");
        assert!(save_item.probable_saves);
        assert_ne!(save_item.confidence, OrphanConfidence::High);

        let wallet_item = report
            .items
            .iter()
            .find(|i| i.name == "CryptoTool")
            .expect("CryptoTool détecté");
        assert!(wallet_item.contains_sensitive_files);
        assert_eq!(wallet_item.confidence, OrphanConfidence::Low);

        // Archivage .zip fonctionnel + listage + restauration sans écraser (MOK-124)
        let archived =
            archive_orphan_to_zip(&save_item.path, &roots, &backups).expect("archive zip réussie");
        assert_eq!(archived.files_archived, 1);
        assert!(archived.archive_bytes > 0);
        assert!(Path::new(&archived.archive_path).is_file());

        let listed = list_orphan_archives(&backups);
        assert_eq!(listed.len(), 1);
        assert!(listed[0].can_restore);
        assert_eq!(listed[0].name, "AncientRPG");

        // Restauration sur un dossier existant non vide -> mis de côté, jamais écrasé.
        let save_file = Path::new(&save_item.path).join("slot1.sav");
        fs::write(&save_file, b"modified").unwrap();
        let restored =
            restore_orphan_archive(&backups, &listed[0].file_name, &roots, 1_766_100_000)
                .expect("restauration résidu réussie");
        assert_eq!(restored.files_restored, 1);
        let aside = restored.set_aside.expect("ancien dossier mis de côté");
        assert_eq!(
            fs::read(Path::new(&aside).join("slot1.sav")).unwrap(),
            b"modified"
        );
        assert_eq!(fs::read(&save_file).unwrap().len(), 4096);

        // Archive forgée visant un chemin hors racines -> refusée avant toute écriture.
        let forged_name = "forged-evil.zip";
        let outside = temp.join("OutsideTarget");
        let manifest_json = serde_json::json!({
            "format": ORPHAN_ARCHIVE_FORMAT,
            "version": 1,
            "name": "OutsideTarget",
            "originalPath": outside.to_string_lossy(),
            "isFile": false,
            "createdAtSecs": 1,
            "filesArchived": 1
        })
        .to_string();
        {
            let mut zw = zip::ZipWriter::new(fs::File::create(backups.join(forged_name)).unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file(ORPHAN_MANIFEST_NAME, opts).unwrap();
            zw.write_all(manifest_json.as_bytes()).unwrap();
            zw.start_file("data/x.txt", opts).unwrap();
            zw.write_all(b"evil").unwrap();
            zw.finish().unwrap();
        }
        assert!(restore_orphan_archive(&backups, forged_name, &roots, 1_766_100_000).is_err());
        assert!(!outside.exists());

        // Annulation immédiate via drapeau partagé
        let cancelled_flag = AtomicBool::new(true);
        let cancelled_report = scan_orphan_leftovers(&[], &roots, 1024, now_secs, &cancelled_flag);
        assert!(cancelled_report.cancelled);
        assert!(cancelled_report.items.is_empty());

        let _ = fs::remove_dir_all(&temp);
    }
}
