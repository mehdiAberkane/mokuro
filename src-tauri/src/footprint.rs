//! Empreinte disque complète (AppData / ProgramData / My Games / Steam Shaders)
//! & Détecteur de résidus orphelins avec envoi réversible vers la Corbeille Windows (MOK-18 / F-01).
//!
//! Garanties de sécurité :
//! - résolution autoritaire par ID côté Rust (jamais de chemin libre depuis le frontend) ;
//! - respect strict de `fs_guard` (rejet racines, dossiers système, symlinks, Reparse Points, OneDrive) ;
//! - liste d'exclusion complète des dossiers OS, pilotes, navigateurs, runtimes et dossiers critiques ;
//! - nettoyage exclusivement via la **Corbeille Windows** (`SHFileOperationW` + `FOF_ALLOWUNDO`),
//!   jamais de suppression définitive directe.

use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::disk_size::compute_dir_size_bytes;
use crate::fs_guard::{is_safe_scannable_dir, should_skip_entry_metadata};
use crate::icons::icon_cache_stem;
use crate::models::{InstalledItem, normalize_path};
use crate::scanners::steam::{
    detect_steam_root_paths, parse_library_folders_vdf, unix_secs_to_iso_date,
};

/// Seuil minimal par défaut (1 Mo) pour signaler un résidu orphelin pertinent.
pub const DEFAULT_MIN_ORPHAN_BYTES: u64 = 1024 * 1024;
const HIGH_CONFIDENCE_MIN_BYTES: u64 = 10 * 1024 * 1024;
const SECONDS_PER_DAY: u64 = 86_400;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FootprintCategory {
    AppdataRoaming,
    AppdataLocal,
    ProgramData,
    MyGames,
    SteamShadercache,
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
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OrphanScanReport {
    pub items: Vec<OrphanLeftover>,
    pub total_bytes: u64,
    pub high_confidence_count: usize,
    pub scanned_at_ms: u64,
}

/// Racines système locales explorées (injectables dans les tests unitaires).
#[derive(Debug, Clone, Default)]
pub struct FootprintRoots {
    pub appdata_roaming: Option<PathBuf>,
    pub appdata_local: Option<PathBuf>,
    pub program_data: Option<PathBuf>,
    pub my_games: Option<PathBuf>,
    pub steam_libraries: Vec<PathBuf>,
}

impl FootprintRoots {
    pub fn detect_system() -> Self {
        let appdata_roaming = env::var("APPDATA").ok().map(PathBuf::from);
        let appdata_local = env::var("LOCALAPPDATA").ok().map(PathBuf::from);
        let program_data = env::var("PROGRAMDATA")
            .ok()
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from("C:\\ProgramData")));
        let my_games = env::var("USERPROFILE")
            .ok()
            .map(|p| PathBuf::from(p).join("Documents").join("My Games"));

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

const GENERIC_TOKENS: &[&str] = &[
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

fn is_protected_folder_name(folder_name: &str) -> bool {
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
fn extract_item_match_keys(item: &InstalledItem) -> Vec<String> {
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
    }
}

/// Construit l'index des clés et chemins des programmes actuellement installés pour exclure tout faux positif.
struct InstalledIndex {
    exact_keys: HashSet<String>,
    word_tokens: HashSet<String>,
    install_locations: Vec<String>,
}

impl InstalledIndex {
    fn from_items(items: &[InstalledItem]) -> Self {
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

    for (category, _, zone_root) in roots.scan_zones() {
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

            let Some(size_bytes) = compute_dir_size_bytes(Path::new(&norm_path), cancel) else {
                continue;
            };
            if size_bytes < min_size_bytes {
                continue;
            }

            let mtime_secs = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs());
            let last_modified_date = mtime_secs.and_then(unix_secs_to_iso_date);
            let inactive_days = mtime_secs.map(|m| now_secs.saturating_sub(m) / SECONDS_PER_DAY);

            let (confidence, reason) = match inactive_days {
                Some(days)
                    if days >= 90
                        && (size_bytes >= HIGH_CONFIDENCE_MIN_BYTES
                            || category == FootprintCategory::MyGames) =>
                {
                    (
                        OrphanConfidence::High,
                        format!(
                            "Aucun programme correspondant détecté et inactif depuis {days} jours."
                        ),
                    )
                }
                Some(days) if days >= 30 => (
                    OrphanConfidence::Medium,
                    format!(
                        "Aucun programme correspondant détecté ; dernière modification il y a {days} jours."
                    ),
                ),
                Some(days) => (
                    OrphanConfidence::Low,
                    format!(
                        "Modifié récemment (il y a {days} j) — vérifier qu'il ne s'agit pas d'un outil portable."
                    ),
                ),
                None => (
                    OrphanConfidence::Low,
                    "Aucun programme correspondant détecté (date de modification indisponible)."
                        .to_string(),
                ),
            };

            let id = format!(
                "orphan:{}",
                icon_cache_stem(&norm_path.to_ascii_lowercase())
            );
            found.push(OrphanLeftover {
                id,
                name: folder_name,
                category,
                path: norm_path,
                size_bytes,
                last_modified_date,
                inactive_days,
                confidence,
                reason,
            });
        }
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
        scanned_at_ms,
    }
}

/// Valide qu'un dossier orphelin est strictement un sous-dossier réel d'une racine autorisée
/// (et ni protégé, ni lien symbolique, ni dossier système) avant toute opération Corbeille ou Explorateur.
pub fn validate_orphan_target_path(
    target_path: &str,
    roots: &FootprintRoots,
) -> Result<PathBuf, String> {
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

/// Envoie un dossier validé vers la **Corbeille Windows** via `SHFileOperationW` (`FOF_ALLOWUNDO`).
/// Jamais de suppression définitive directe.
#[cfg(windows)]
pub fn send_orphan_to_recycle_bin(target_path: &str, roots: &FootprintRoots) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW,
        SHFileOperationW,
    };

    let canonical = validate_orphan_target_path(target_path, roots)?;
    let raw_str = canonical
        .to_str()
        .ok_or_else(|| "Chemin canonique non UTF-8.".to_string())?;
    let clean_win_path = raw_str.strip_prefix("\\\\?\\").unwrap_or(raw_str);

    // SHFileOperationW exige une liste de chaînes UTF-16 doublement terminée par NUL (\0\0)
    let wide: Vec<u16> = OsStr::new(clean_win_path)
        .encode_wide()
        .chain([0u16, 0u16])
        .collect();

    let mut op = SHFILEOPSTRUCTW {
        hwnd: null_mut(),
        wFunc: FO_DELETE,
        pFrom: wide.as_ptr(),
        pTo: null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: null_mut(),
        lpszProgressTitle: null(),
    };

    // SAFETY: `wide` reste vivant pendant tout l'appel et se termine par `\0\0`.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.fAnyOperationsAborted != 0 {
        return Err(format!(
            "Impossible d'envoyer le dossier vers la Corbeille Windows (code {code})."
        ));
    }

    Ok(())
}

#[cfg(not(windows))]
pub fn send_orphan_to_recycle_bin(
    _target_path: &str,
    _roots: &FootprintRoots,
) -> Result<(), String> {
    Err("L'envoi vers la Corbeille Windows est uniquement pris en charge sous Windows.".to_string())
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

#[cfg(not(windows))]
pub fn open_orphan_directory(_target_path: &str, _roots: &FootprintRoots) -> Result<(), String> {
    Err("L'ouverture de dossier est uniquement prise en charge sous Windows.".to_string())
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
}
