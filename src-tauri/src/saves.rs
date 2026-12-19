//! Sauvegardes de jeux (MOK-42) : repère les dossiers de sauvegardes associés à un jeu
//! installé, avec leur taille, leur date et un niveau de confiance sur la correspondance.
//!
//! Lecture seule : aucun fichier n'est modifié ici. Les dossiers suivent les mêmes règles
//! que l'empreinte disque (pas de liens symboliques ni de points d'analyse, dossiers
//! système exclus) et ne sont jamais proposés comme résidus de confiance haute.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use crate::footprint::{
    GENERIC_TOKENS, OrphanConfidence, inspect_orphan_dir, is_protected_folder_name,
    normalize_match_key,
};
use crate::fs_guard::should_skip_entry_metadata;
use crate::models::{InstalledItem, ItemKind};
use crate::scanners::steam::{detect_steam_root_paths, unix_secs_to_iso_date};

/// Au-delà, une correspondance par nom proche n'est plus vraisemblable.
const MAX_FOLDERS: usize = 24;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SaveLocation {
    MyGames,
    SavedGames,
    AppdataLocalLow,
    AppdataRoaming,
    SteamUserdata,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SaveFolder {
    pub location: SaveLocation,
    pub label: String,
    pub path: String,
    pub size_bytes: u64,
    pub last_modified_date: Option<String>,
    pub confidence: OrphanConfidence,
    pub reason: String,
    pub contains_sensitive_files: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GameSaves {
    pub item_id: String,
    pub folders: Vec<SaveFolder>,
    pub total_bytes: u64,
    /// `Some(true)` si Steam garde un cache de synchronisation en ligne pour ce jeu ;
    /// `None` si l'information n'est pas disponible (jamais `Some(false)` deviné).
    pub steam_cloud: Option<bool>,
}

/// Dossiers parcourus (injectables dans les tests).
#[derive(Debug, Clone, Default)]
pub struct SaveRoots {
    pub my_games: Option<PathBuf>,
    pub saved_games: Option<PathBuf>,
    pub appdata_locallow: Option<PathBuf>,
    pub appdata_roaming: Option<PathBuf>,
    /// Racines d'installation de Steam (celles qui contiennent `userdata`).
    pub steam_roots: Vec<PathBuf>,
}

impl SaveRoots {
    pub fn detect_system() -> Self {
        let profile = env::var("USERPROFILE").ok().map(PathBuf::from);
        Self {
            my_games: profile
                .as_ref()
                .map(|p| p.join("Documents").join("My Games")),
            saved_games: profile.as_ref().map(|p| p.join("Saved Games")),
            appdata_locallow: profile.as_ref().map(|p| p.join("AppData").join("LocalLow")),
            appdata_roaming: env::var("APPDATA").ok().map(PathBuf::from),
            steam_roots: detect_steam_root_paths(),
        }
    }

    fn zones(&self) -> Vec<(SaveLocation, &'static str, &Path)> {
        [
            (
                SaveLocation::MyGames,
                "Documents\\My Games",
                self.my_games.as_deref(),
            ),
            (
                SaveLocation::SavedGames,
                "Saved Games",
                self.saved_games.as_deref(),
            ),
            (
                SaveLocation::AppdataLocalLow,
                "AppData LocalLow",
                self.appdata_locallow.as_deref(),
            ),
            (
                SaveLocation::AppdataRoaming,
                "AppData Roaming",
                self.appdata_roaming.as_deref(),
            ),
        ]
        .into_iter()
        .filter_map(|(location, label, path)| path.map(|p| (location, label, p)))
        .collect()
    }
}

fn useful_key(raw: &str) -> Option<String> {
    let key = normalize_match_key(raw);
    (key.len() >= 4 && !GENERIC_TOKENS.contains(&key.as_str())).then_some(key)
}

/// Clés du jeu : son nom et le dossier feuille de son installation.
fn game_keys(item: &InstalledItem) -> Vec<String> {
    let mut keys = Vec::new();
    let leaf = item.install_location.as_deref().and_then(|loc| {
        Path::new(&loc.replace('\\', "/"))
            .file_name()?
            .to_str()
            .map(String::from)
    });
    for raw in std::iter::once(item.name.as_str()).chain(leaf.as_deref()) {
        if let Some(key) = useful_key(raw)
            && !keys.contains(&key)
        {
            keys.push(key);
        }
    }
    keys
}

/// Proche sans être identique : l'un commence par l'autre, sur au moins 6 caractères.
fn is_close(a: &str, b: &str) -> bool {
    a.len().min(b.len()) >= 6 && (a.starts_with(b) || b.starts_with(a))
}

fn plain_subdirs(dir: &Path) -> Vec<(PathBuf, String)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).ok()?;
            if !meta.is_dir() || should_skip_entry_metadata(&meta) {
                return None;
            }
            let name = entry.file_name().to_str()?.to_string();
            (!is_protected_folder_name(&name)).then_some((path, name))
        })
        .collect()
}

struct Candidate {
    location: SaveLocation,
    label: String,
    path: PathBuf,
    confidence: OrphanConfidence,
    reason: String,
}

fn collect_candidates(item: &InstalledItem, roots: &SaveRoots) -> (Vec<Candidate>, Option<bool>) {
    let mut found = Vec::new();
    let mut steam_cloud = None;

    // 1. Steam : `userdata/<compte>/<AppID>` ne peut appartenir qu'à ce jeu.
    if let Some(app_id) = item.steam_app_id {
        for root in &roots.steam_roots {
            for (account_dir, _) in plain_subdirs(&root.join("userdata")) {
                let game_dir = account_dir.join(app_id.to_string());
                if game_dir.is_dir() {
                    if game_dir.join("remotecache.vdf").is_file() {
                        steam_cloud = Some(true);
                    }
                    found.push(Candidate {
                        location: SaveLocation::SteamUserdata,
                        label: "Steam userdata".to_string(),
                        path: game_dir,
                        confidence: OrphanConfidence::High,
                        reason: format!("Dossier Steam du jeu (AppID {app_id})."),
                    });
                }
            }
        }
    }

    // 2. Dossiers nommés d'après le jeu, ou `<Éditeur>\<Jeu>`.
    let keys = game_keys(item);
    if keys.is_empty() {
        return (found, steam_cloud);
    }
    let publisher_key = item.publisher.as_deref().and_then(useful_key);
    for (location, label, zone) in roots.zones() {
        for (path, name) in plain_subdirs(zone) {
            let Some(dir_key) = useful_key(&name) else {
                continue;
            };
            let mut push = |path: PathBuf, confidence, reason: &str| {
                found.push(Candidate {
                    location,
                    label: label.to_string(),
                    path,
                    confidence,
                    reason: reason.to_string(),
                })
            };
            if keys.contains(&dir_key) {
                push(path, OrphanConfidence::High, "Dossier au nom du jeu.");
            } else if publisher_key.as_deref() == Some(dir_key.as_str()) {
                for (sub_path, sub_name) in plain_subdirs(&path) {
                    let Some(sub_key) = useful_key(&sub_name) else {
                        continue;
                    };
                    if keys.contains(&sub_key) {
                        push(
                            sub_path,
                            OrphanConfidence::High,
                            "Dossier de l'éditeur, puis au nom du jeu.",
                        );
                    } else if keys.iter().any(|k| is_close(k, &sub_key)) {
                        push(
                            sub_path,
                            OrphanConfidence::Medium,
                            "Dossier de l'éditeur, puis au nom proche du jeu.",
                        );
                    }
                }
            } else if location != SaveLocation::AppdataRoaming
                && keys.iter().any(|k| is_close(k, &dir_key))
            {
                // Roaming contient surtout des réglages d'applications : pas de nom approché.
                push(
                    path,
                    OrphanConfidence::Medium,
                    "Dossier au nom proche du jeu.",
                );
            }
        }
    }
    (found, steam_cloud)
}

/// Sauvegardes probables d'un jeu, les plus sûres puis les plus lourdes d'abord.
/// Un élément qui n'est pas un jeu n'a pas de sauvegardes repérées.
pub fn find_game_saves(item: &InstalledItem, roots: &SaveRoots, cancel: &AtomicBool) -> GameSaves {
    let (candidates, steam_cloud) = if item.kind == ItemKind::Game {
        collect_candidates(item, roots)
    } else {
        (Vec::new(), None)
    };
    let install = item
        .install_location
        .as_deref()
        .map(|loc| loc.replace('\\', "/").to_lowercase());

    let mut seen = HashSet::new();
    let mut folders = Vec::new();
    for candidate in candidates {
        if cancel.load(Ordering::Relaxed) || folders.len() >= MAX_FOLDERS {
            break;
        }
        let path = candidate.path.to_string_lossy().into_owned();
        let comparable = path.replace('\\', "/").to_lowercase();
        // Le dossier d'installation n'est pas une sauvegarde, même s'il porte le nom du jeu.
        if install.as_deref().is_some_and(|loc| {
            comparable == loc
                || comparable.starts_with(&format!("{loc}/"))
                || loc.starts_with(&format!("{comparable}/"))
        }) || !seen.insert(comparable)
        {
            continue;
        }
        let Some(stats) = inspect_orphan_dir(&candidate.path, cancel) else {
            continue;
        };
        if stats.size_bytes == 0 {
            continue;
        }
        folders.push(SaveFolder {
            location: candidate.location,
            label: candidate.label,
            path,
            size_bytes: stats.size_bytes,
            last_modified_date: stats.newest_mtime_secs.and_then(unix_secs_to_iso_date),
            confidence: candidate.confidence,
            reason: candidate.reason,
            contains_sensitive_files: stats.contains_sensitive_files,
        });
    }

    folders.sort_by_key(|f| {
        (
            f.confidence != OrphanConfidence::High,
            std::cmp::Reverse(f.size_bytes),
        )
    });
    let total_bytes = folders.iter().map(|f| f.size_bytes).sum();
    GameSaves {
        item_id: item.id.clone(),
        folders,
        total_bytes,
        steam_cloud,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ItemSource, SizeSource};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!("mokuro_saves_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, bytes: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![7u8; bytes]).unwrap();
    }

    fn game(install: &Path) -> InstalledItem {
        InstalledItem {
            id: "steam:900100".to_string(),
            name: "Nebula Drift".to_string(),
            kind: ItemKind::Game,
            source: ItemSource::Steam,
            publisher: Some("Starlight Studio".to_string()),
            version: None,
            install_location: Some(install.to_string_lossy().into_owned()),
            drive: None,
            size_bytes: None,
            size_source: SizeSource::Unknown,
            install_date: None,
            last_used_at: None,
            uninstall_string: None,
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: Some(900_100),
            startup_impact: Default::default(),
            startup_entries: Vec::new(),
        }
    }

    #[test]
    fn finds_steam_named_publisher_and_close_folders_with_confidence() {
        let temp = temp_dir();
        let steam = temp.join("Steam");
        let my_games = temp.join("MyGames");
        let saved = temp.join("SavedGames");
        let locallow = temp.join("LocalLow");
        let roaming = temp.join("Roaming");
        let install = temp.join("steamapps").join("common").join("Nebula Drift");

        write(&steam.join("userdata/123/900100/remote/slot1.sav"), 4096);
        write(&steam.join("userdata/123/900100/remotecache.vdf"), 128);
        write(&steam.join("userdata/123/111/remote/other.sav"), 4096);
        write(&my_games.join("Nebula Drift/profile.sav"), 2048);
        write(
            &locallow.join("StarlightStudio/NebulaDrift/save.json"),
            1024,
        );
        write(&saved.join("NebulaDriftRemastered/s.sav"), 512);
        write(&roaming.join("NebulaDriftTools/cfg.ini"), 512);
        write(&locallow.join("Microsoft/NebulaDrift/x.bin"), 512);
        write(&my_games.join("Empty Nebula Drift/.keep"), 0);
        write(&install.join("game.exe"), 9000);
        // Le dossier d'installation lui-même est dans une zone parcourue : il est écarté.
        let roots = SaveRoots {
            my_games: Some(my_games),
            saved_games: Some(saved),
            appdata_locallow: Some(locallow),
            appdata_roaming: Some(roaming),
            steam_roots: vec![steam],
        };

        let saves = find_game_saves(&game(&install), &roots, &AtomicBool::new(false));
        let summary: Vec<_> = saves
            .folders
            .iter()
            .map(|f| {
                (
                    f.location,
                    f.confidence,
                    Path::new(&f.path)
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (
                    SaveLocation::SteamUserdata,
                    OrphanConfidence::High,
                    "900100".to_string()
                ),
                (
                    SaveLocation::MyGames,
                    OrphanConfidence::High,
                    "Nebula Drift".to_string()
                ),
                (
                    SaveLocation::AppdataLocalLow,
                    OrphanConfidence::High,
                    "NebulaDrift".to_string()
                ),
                (
                    SaveLocation::SavedGames,
                    OrphanConfidence::Medium,
                    "NebulaDriftRemastered".to_string()
                ),
            ]
        );
        assert_eq!(saves.steam_cloud, Some(true));
        assert!(saves.folders[0].last_modified_date.is_some());
        assert_eq!(
            saves.total_bytes,
            saves.folders.iter().map(|f| f.size_bytes).sum::<u64>()
        );

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn programs_and_unmatched_games_have_no_saves() {
        let temp = temp_dir();
        let my_games = temp.join("MyGames");
        write(&my_games.join("Nebula Drift/profile.sav"), 2048);
        let roots = SaveRoots {
            my_games: Some(my_games),
            ..Default::default()
        };

        let mut program = game(&temp.join("x"));
        program.kind = ItemKind::Program;
        program.steam_app_id = None;
        assert!(
            find_game_saves(&program, &roots, &AtomicBool::new(false))
                .folders
                .is_empty()
        );

        let mut other = game(&temp.join("x"));
        other.name = "Completely Different".to_string();
        other.steam_app_id = None;
        let saves = find_game_saves(&other, &roots, &AtomicBool::new(false));
        assert!(saves.folders.is_empty());
        assert_eq!(saves.steam_cloud, None);

        let _ = fs::remove_dir_all(&temp);
    }
}
