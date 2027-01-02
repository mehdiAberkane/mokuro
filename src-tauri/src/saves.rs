//! Sauvegardes de jeux (MOK-42) : repère les dossiers de sauvegardes associés à un jeu
//! installé, avec leur taille, leur date et un niveau de confiance sur la correspondance.
//!
//! Lecture seule : aucun fichier n'est modifié ici. Les dossiers suivent les mêmes règles
//! que l'empreinte disque (pas de liens symboliques ni de points d'analyse, dossiers
//! système exclus) et ne sont jamais proposés comme résidus de confiance haute.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use std::io::{Read, Write};

use serde::{Deserialize, Serialize};

use crate::footprint::{
    GENERIC_TOKENS, MAX_ARCHIVE_SOURCE_BYTES, OrphanConfidence, inspect_orphan_dir,
    is_protected_folder_name, normalize_match_key, write_dir_into_zip,
};
use crate::fs_guard::{is_safe_scannable_dir, should_skip_entry_metadata};
use crate::models::{InstalledItem, ItemKind};
use crate::scanners::steam::{detect_steam_root_paths, unix_secs_to_iso_date};

/// Au-delà, une correspondance par nom proche n'est plus vraisemblable.
const MAX_FOLDERS: usize = 24;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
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
        #[cfg(windows)]
        {
            let profile = std::env::var("USERPROFILE").ok().map(PathBuf::from);
            Self {
                my_games: profile
                    .as_ref()
                    .map(|p| p.join("Documents").join("My Games")),
                saved_games: profile.as_ref().map(|p| p.join("Saved Games")),
                appdata_locallow: profile.as_ref().map(|p| p.join("AppData").join("LocalLow")),
                appdata_roaming: std::env::var("APPDATA").ok().map(PathBuf::from),
                steam_roots: detect_steam_root_paths(),
            }
        }
        #[cfg(not(windows))]
        {
            Self {
                my_games: None,
                saved_games: None,
                appdata_locallow: None,
                appdata_roaming: None,
                steam_roots: detect_steam_root_paths(),
            }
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

// ---------------------------------------------------------------------------
// Archivage et restauration (copie seulement, jamais de déplacement ni de suppression)
// ---------------------------------------------------------------------------

pub const SAVES_ARCHIVE_FORMAT: &str = "mokuro-game-saves";
const MANIFEST_NAME: &str = "mokuro-saves.json";
/// Plafonds de restauration contre une archive piégée (bombe de décompression).
const MAX_RESTORE_BYTES: u64 = MAX_ARCHIVE_SOURCE_BYTES;
const MAX_RESTORE_ENTRIES: usize = 100_000;
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct ManifestFolder {
    location: SaveLocation,
    original_path: String,
    size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct SavesManifest {
    format: String,
    version: u32,
    item_id: String,
    game_name: String,
    created_at_secs: u64,
    folders: Vec<ManifestFolder>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavesArchiveResult {
    pub archive_path: String,
    pub folders_archived: usize,
    pub files_archived: usize,
    pub archive_bytes: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavesRestoreTargetPreview {
    pub location: SaveLocation,
    pub target_path: String,
    pub files_count: usize,
    pub size_bytes: u64,
    pub will_set_aside_existing: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavesRestorePlan {
    pub token: String,
    pub item_id: String,
    pub game_name: String,
    pub archive_path: String,
    pub folders: Vec<SavesRestoreTargetPreview>,
    pub total_files: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavesRestoreResult {
    pub folders_restored: usize,
    pub files_restored: usize,
    /// Dossiers qui existaient déjà : renommés à côté, jamais écrasés ni supprimés.
    pub set_aside: Vec<String>,
}

fn safe_file_stem(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "jeu".to_string()
    } else {
        trimmed.chars().take(60).collect()
    }
}

/// Dossier de destination choisi par l'utilisateur : existant, réel (pas un lien) et hors
/// des racines système, comme les dossiers portables.
fn validate_destination(dir: &Path) -> Result<(), String> {
    let meta =
        fs::symlink_metadata(dir).map_err(|_| "Dossier de destination introuvable.".to_string())?;
    if !meta.is_dir()
        || should_skip_entry_metadata(&meta)
        || !is_safe_scannable_dir(&dir.to_string_lossy())
    {
        return Err(
            "Ce dossier ne peut pas recevoir d'archive : choisissez un sous-dossier personnel."
                .to_string(),
        );
    }
    Ok(())
}

/// Copie toutes les sauvegardes repérées d'un jeu dans une archive `.zip` du dossier choisi.
/// Les dossiers d'origine restent en place.
pub fn archive_game_saves(
    item: &InstalledItem,
    roots: &SaveRoots,
    destination: &Path,
    now_secs: u64,
) -> Result<SavesArchiveResult, String> {
    validate_destination(destination)?;
    let saves = find_game_saves(item, roots, &AtomicBool::new(false));
    if saves.folders.is_empty() {
        return Err("Aucune sauvegarde repérée pour ce jeu.".to_string());
    }
    if saves.total_bytes > MAX_ARCHIVE_SOURCE_BYTES {
        return Err(format!(
            "Archivage refusé : les sauvegardes dépassent le plafond de sécurité de {} Go.",
            MAX_ARCHIVE_SOURCE_BYTES / (1024 * 1024 * 1024)
        ));
    }

    let stem = format!("{}-sauvegardes-{now_secs}", safe_file_stem(&item.name));
    let final_path = destination.join(format!("{stem}.zip"));
    let tmp_path = destination.join(format!("{stem}.zip.tmp"));
    if final_path.exists() {
        return Err(
            "Une archive du même nom existe déjà : réessayez dans une seconde.".to_string(),
        );
    }

    let manifest = SavesManifest {
        format: SAVES_ARCHIVE_FORMAT.to_string(),
        version: 1,
        item_id: item.id.clone(),
        game_name: item.name.clone(),
        created_at_secs: now_secs,
        folders: saves
            .folders
            .iter()
            .map(|f| ManifestFolder {
                location: f.location,
                original_path: f.path.clone(),
                size_bytes: f.size_bytes,
            })
            .collect(),
    };

    let written = (|| -> Result<usize, String> {
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|e| format!("Impossible de créer l'archive : {e}"))?;
        let mut zip_writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip_writer
            .start_file(MANIFEST_NAME, options)
            .map_err(|e| format!("Erreur d'écriture dans l'archive .zip : {e}"))?;
        let json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
        zip_writer
            .write_all(&json)
            .map_err(|e| format!("Erreur d'écriture dans l'archive .zip : {e}"))?;
        let mut files = 0;
        for (index, folder) in saves.folders.iter().enumerate() {
            files += write_dir_into_zip(
                &mut zip_writer,
                Path::new(&folder.path),
                &format!("saves/{index}/"),
                options,
            )?;
        }
        zip_writer
            .finish()
            .map_err(|e| format!("Impossible de finaliser l'archive .zip : {e}"))?;
        Ok(files)
    })();

    let files_archived = match written {
        Ok(files) => files,
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    };
    fs::rename(&tmp_path, &final_path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("Impossible de finaliser le fichier d'archive : {e}")
    })?;
    Ok(SavesArchiveResult {
        archive_bytes: fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0),
        archive_path: final_path.to_string_lossy().into_owned(),
        folders_archived: saves.folders.len(),
        files_archived,
    })
}

fn comparable_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn overlaps_install_location(candidate: &Path, install_location: Option<&str>) -> bool {
    let Some(install) = install_location.map(|loc| loc.replace('\\', "/").to_lowercase()) else {
        return false;
    };
    let comp = comparable_path(candidate);
    comp == install
        || comp.starts_with(&format!("{install}/"))
        || install.starts_with(&format!("{comp}/"))
}

fn is_valid_dir_no_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|meta| meta.is_dir() && !should_skip_entry_metadata(&meta))
        .unwrap_or(false)
}

fn matches_game_name_in_zone(
    location: SaveLocation,
    name: &str,
    keys: &[String],
    under_publisher: bool,
) -> bool {
    let Some(dir_key) = useful_key(name) else {
        return false;
    };
    if keys.contains(&dir_key) {
        return true;
    }
    if under_publisher || location != SaveLocation::AppdataRoaming {
        return keys.iter().any(|k| is_close(k, &dir_key));
    }
    false
}

/// Valide strictement une destination de restauration lue dans le manifeste d'une archive (MOK-97).
///
/// N'accepte la cible que si :
/// - aucun composant n'est `..`, aucun nom (cible ou dossier éditeur) n'est protégé, aucun
///   maillon existant n'est un lien symbolique / point d'analyse, et la cible passe `is_safe_scannable_dir` ;
/// - elle ne chevauche pas le dossier d'installation du jeu ;
/// - elle est soit égale à un dossier actuellement repéré par `find_game_saves` pour ce jeu,
///   soit un emplacement légitime pour ce jeu :
///   - Steam : exactement `<steam_root>/userdata/<compte>/<AppID du jeu>`,
///   - zone Windows : enfant direct `<zone>/<jeu>` ou `<zone>/<éditeur>/<jeu>` correspondant aux clés du jeu
///     (sans nom approché à la racine de `AppData\Roaming`).
fn resolve_restore_target(
    original: &str,
    item: &InstalledItem,
    roots: &SaveRoots,
    known_now: &HashSet<PathBuf>,
) -> Result<(SaveLocation, PathBuf), String> {
    let refused = || format!("Emplacement refusé pour la restauration : {original}");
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

    // Résout `parent` (ou `grandparent` si `<zone>/<éditeur>/<jeu>` et `<éditeur>` n'existe pas encore)
    // en refusant tout lien symbolique ou point d'analyse.
    let (resolved, parent_exists, parent_canonical) = if parent.exists() {
        if !is_valid_dir_no_symlink(parent) {
            return Err(refused());
        }
        let cp = fs::canonicalize(parent).map_err(|_| refused())?;
        (cp.join(name), true, Some(cp))
    } else {
        let parent_name = parent
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(refused)?;
        if parent_name.is_empty()
            || parent_name == "."
            || parent_name == ".."
            || is_protected_folder_name(parent_name)
        {
            return Err(refused());
        }
        let gp = parent.parent().ok_or_else(refused)?;
        if !is_valid_dir_no_symlink(gp) {
            return Err(refused());
        }
        let cgp = fs::canonicalize(gp).map_err(|_| refused())?;
        (cgp.join(parent_name).join(name), false, None)
    };

    if let Ok(meta) = fs::symlink_metadata(&resolved)
        && (!meta.is_dir() || should_skip_entry_metadata(&meta))
    {
        return Err(refused());
    }
    if !is_safe_scannable_dir(&resolved.to_string_lossy())
        || overlaps_install_location(&resolved, item.install_location.as_deref())
    {
        return Err(refused());
    }

    // 1. Dossier actuellement repéré par `find_game_saves` pour ce jeu.
    if let Ok(canon_resolved) = fs::canonicalize(&resolved)
        && known_now.contains(&canon_resolved)
    {
        let location = infer_location(&canon_resolved, roots).ok_or_else(refused)?;
        return Ok((location, resolved));
    }

    // 2. Steam : exactement `<steam_root>/userdata/<compte>/<AppID du jeu>`.
    if let (Some(app_id), Some(cp)) = (item.steam_app_id, parent_canonical.as_deref())
        && name == app_id.to_string()
    {
        let account_name = cp.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !account_name.is_empty() && !is_protected_folder_name(account_name) {
            for steam_root in &roots.steam_roots {
                let userdata = steam_root.join("userdata");
                if !is_valid_dir_no_symlink(&userdata) {
                    continue;
                }
                if let Ok(canon_userdata) = fs::canonicalize(&userdata)
                    && cp.parent() == Some(canon_userdata.as_path())
                {
                    return Ok((SaveLocation::SteamUserdata, resolved));
                }
            }
        }
    }

    // 3. Zones Windows : enfant direct `<zone>/<jeu>` ou `<zone>/<éditeur>/<jeu>`.
    let keys = game_keys(item);
    if keys.is_empty() {
        return Err(refused());
    }
    let publisher_key = item.publisher.as_deref().and_then(useful_key);

    for (location, _, zone_path) in roots.zones() {
        if !is_valid_dir_no_symlink(zone_path) {
            continue;
        }
        let Ok(canon_zone) = fs::canonicalize(zone_path) else {
            continue;
        };

        // Enfant direct `<zone>/<jeu>`
        if parent_exists
            && parent_canonical.as_deref() == Some(canon_zone.as_path())
            && matches_game_name_in_zone(location, name, &keys, false)
        {
            return Ok((location, resolved));
        }

        // Petit-enfant `<zone>/<éditeur>/<jeu>`
        let Some(expected_pub) = publisher_key.as_deref() else {
            continue;
        };
        let parent_dir = resolved.parent();
        let grandparent_dir = parent_dir.and_then(|p| p.parent());
        if grandparent_dir == Some(canon_zone.as_path())
            && let Some(pub_name) = parent_dir
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
            && !is_protected_folder_name(pub_name)
            && useful_key(pub_name).as_deref() == Some(expected_pub)
            && matches_game_name_in_zone(location, name, &keys, true)
        {
            return Ok((location, resolved));
        }
    }

    Err(refused())
}

fn infer_location(canonical_target: &Path, roots: &SaveRoots) -> Option<SaveLocation> {
    for steam_root in &roots.steam_roots {
        if let Ok(canon_userdata) = fs::canonicalize(steam_root.join("userdata"))
            && canonical_target.starts_with(&canon_userdata)
        {
            return Some(SaveLocation::SteamUserdata);
        }
    }
    for (location, _, zone_path) in roots.zones() {
        if let Ok(canon_zone) = fs::canonicalize(zone_path)
            && canonical_target.starts_with(&canon_zone)
        {
            return Some(location);
        }
    }
    None
}

fn restore_plan_token(
    item_id: &str,
    canonical_archive: &Path,
    folders: &[SavesRestoreTargetPreview],
) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |part: &str| {
        for byte in part.bytes().chain(std::iter::once(0x1f)) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    feed(item_id);
    feed(&canonical_archive.to_string_lossy());
    for folder in folders {
        feed(&folder.target_path);
        feed(&folder.files_count.to_string());
        feed(&folder.size_bytes.to_string());
    }
    format!("{hash:016x}")
}

fn dir_has_entries(dir: &Path) -> bool {
    fs::read_dir(dir)
        .map(|mut entries| entries.next().is_some())
        .unwrap_or(false)
}

fn open_and_validate_archive(
    item: &InstalledItem,
    archive: &Path,
) -> Result<(zip::ZipArchive<fs::File>, SavesManifest, PathBuf), String> {
    let canonical_archive =
        fs::canonicalize(archive).map_err(|e| format!("Impossible d'ouvrir l'archive : {e}"))?;
    let file = fs::File::open(&canonical_archive)
        .map_err(|e| format!("Impossible d'ouvrir l'archive : {e}"))?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|_| "Ce fichier n'est pas une archive .zip valide.".to_string())?;
    if zip.len() > MAX_RESTORE_ENTRIES {
        return Err("Archive refusée : trop de fichiers.".to_string());
    }

    let manifest: SavesManifest = {
        let entry = zip
            .by_name(MANIFEST_NAME)
            .map_err(|_| "Ce n'est pas une archive de sauvegardes Mokuro.".to_string())?;
        if entry.size() > MAX_MANIFEST_BYTES {
            return Err("Archive refusée : description invalide.".to_string());
        }
        serde_json::from_reader(entry.take(MAX_MANIFEST_BYTES))
            .map_err(|_| "Ce n'est pas une archive de sauvegardes Mokuro.".to_string())?
    };
    if manifest.format != SAVES_ARCHIVE_FORMAT || manifest.version != 1 {
        return Err("Version d'archive de sauvegardes non prise en charge.".to_string());
    }
    if manifest.item_id != item.id {
        return Err(format!(
            "Cette archive contient les sauvegardes de « {} », pas de ce jeu.",
            manifest.game_name
        ));
    }

    let mut declared = 0u64;
    for index in 0..zip.len() {
        declared =
            declared.saturating_add(zip.by_index(index).map(|e| e.size()).unwrap_or(u64::MAX));
    }
    if declared > MAX_RESTORE_BYTES {
        return Err("Archive refusée : son contenu dépasse le plafond de sécurité.".to_string());
    }

    Ok((zip, manifest, canonical_archive))
}

/// Étape 1 (MOK-97) : inspecte une archive de sauvegardes, valide toutes les destinations
/// visées sans rien écrire et retourne le plan (dossiers + nombre de fichiers + jeton).
pub fn prepare_restore_game_saves(
    item: &InstalledItem,
    roots: &SaveRoots,
    archive: &Path,
) -> Result<SavesRestorePlan, String> {
    let (mut zip, manifest, canonical_archive) = open_and_validate_archive(item, archive)?;

    let known_now: HashSet<PathBuf> = find_game_saves(item, roots, &AtomicBool::new(false))
        .folders
        .into_iter()
        .filter_map(|f| fs::canonicalize(f.path).ok())
        .collect();

    let resolved_targets = manifest
        .folders
        .iter()
        .map(|folder| resolve_restore_target(&folder.original_path, item, roots, &known_now))
        .collect::<Result<Vec<_>, _>>()?;

    let mut previews = Vec::with_capacity(resolved_targets.len());
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;

    for (index, (location, target)) in resolved_targets.into_iter().enumerate() {
        let prefix = format!("saves/{index}/");
        let mut files_count = 0usize;
        let mut size_bytes = 0u64;
        for entry_index in 0..zip.len() {
            let entry = zip
                .by_index(entry_index)
                .map_err(|e| format!("Archive illisible : {e}"))?;
            if entry.is_dir() {
                continue;
            }
            let Some(relative) = entry
                .enclosed_name()
                .and_then(|p| p.strip_prefix(&prefix).ok().map(Path::to_path_buf))
            else {
                continue;
            };
            if relative.as_os_str().is_empty() {
                continue;
            }
            files_count += 1;
            size_bytes = size_bytes.saturating_add(entry.size());
        }
        total_files += files_count;
        total_bytes = total_bytes.saturating_add(size_bytes);
        previews.push(SavesRestoreTargetPreview {
            location,
            target_path: target.to_string_lossy().into_owned(),
            files_count,
            size_bytes,
            will_set_aside_existing: dir_has_entries(&target),
        });
    }

    let token = restore_plan_token(&item.id, &canonical_archive, &previews);
    Ok(SavesRestorePlan {
        token,
        item_id: item.id.clone(),
        game_name: manifest.game_name,
        archive_path: canonical_archive.to_string_lossy().into_owned(),
        folders: previews,
        total_files,
        total_bytes,
    })
}

/// Étape 2 (MOK-97) : re-valide le plan et son jeton, puis restaure les sauvegardes uniquement
/// vers les destinations confirmées. Un dossier déjà présent et non vide est renommé à côté.
pub fn execute_restore_game_saves(
    item: &InstalledItem,
    roots: &SaveRoots,
    archive: &Path,
    confirmed_token: &str,
    now_secs: u64,
) -> Result<SavesRestoreResult, String> {
    let plan = prepare_restore_game_saves(item, roots, archive)?;
    if plan.token != confirmed_token {
        return Err(
            "Le plan de restauration a changé depuis l'aperçu : recommencez la sélection de l'archive."
                .to_string(),
        );
    }

    let (mut zip, _, _) = open_and_validate_archive(item, archive)?;
    let mut result = SavesRestoreResult {
        folders_restored: 0,
        files_restored: 0,
        set_aside: Vec::new(),
    };
    let mut written = 0u64;
    for (index, preview) in plan.folders.iter().enumerate() {
        let target = Path::new(&preview.target_path);
        if dir_has_entries(target) {
            let name = target
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("sauvegardes");
            let date = unix_secs_to_iso_date(now_secs).unwrap_or_else(|| now_secs.to_string());
            let mut aside = target.with_file_name(format!("{name} avant restauration {date}"));
            let mut n = 2;
            while aside.exists() {
                aside = target.with_file_name(format!("{name} avant restauration {date} ({n})"));
                n += 1;
            }
            fs::rename(target, &aside)
                .map_err(|e| format!("Impossible de mettre de côté le dossier existant : {e}"))?;
            result.set_aside.push(aside.to_string_lossy().into_owned());
        }
        fs::create_dir_all(target)
            .map_err(|e| format!("Impossible de créer le dossier de sauvegardes : {e}"))?;

        let prefix = format!("saves/{index}/");
        for entry_index in 0..zip.len() {
            let mut entry = zip
                .by_index(entry_index)
                .map_err(|e| format!("Archive illisible : {e}"))?;
            if entry.is_dir() {
                continue;
            }
            // `enclosed_name` écarte les chemins absolus et les `..` (« zip slip »).
            let Some(relative) = entry
                .enclosed_name()
                .and_then(|p| p.strip_prefix(&prefix).ok().map(Path::to_path_buf))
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
            let remaining = MAX_RESTORE_BYTES.saturating_sub(written);
            let copied = std::io::copy(
                &mut (&mut entry).take(remaining.saturating_add(1)),
                &mut out,
            )
            .map_err(|e| format!("Erreur pendant la restauration : {e}"))?;
            written = written.saturating_add(copied);
            if written > MAX_RESTORE_BYTES {
                return Err(
                    "Restauration interrompue : le contenu dépasse le plafond de sécurité."
                        .to_string(),
                );
            }
            result.files_restored += 1;
        }
        result.folders_restored += 1;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ItemSource, SizeSource};
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("mokuro_saves_{}_{nanos}_{n}", std::process::id()));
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
            version_date: None,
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

    fn roots_with_saves(temp: &Path) -> SaveRoots {
        let steam = temp.join("Steam");
        let my_games = temp.join("MyGames");
        write(&steam.join("userdata/123/900100/remote/slot1.sav"), 3000);
        write(&my_games.join("Nebula Drift/profiles/p1.sav"), 2000);
        SaveRoots {
            my_games: Some(my_games),
            steam_roots: vec![steam],
            ..Default::default()
        }
    }

    #[test]
    fn archives_then_restores_saves_without_losing_the_current_ones() {
        let temp = temp_dir();
        let roots = roots_with_saves(&temp);
        let backups = temp.join("Backups");
        fs::create_dir_all(&backups).unwrap();
        let item = game(&temp.join("install"));

        let archive = archive_game_saves(&item, &roots, &backups, 1_766_000_000).unwrap();
        assert_eq!((archive.folders_archived, archive.files_archived), (2, 2));
        assert!(archive.archive_bytes > 0);
        // Copie seulement : les originaux sont toujours là.
        let my_games_save = temp.join("MyGames/Nebula Drift/profiles/p1.sav");
        assert!(my_games_save.is_file());

        // Le joueur continue : la sauvegarde change, puis il prépare et confirme la restauration.
        fs::write(&my_games_save, b"newer").unwrap();
        let plan =
            prepare_restore_game_saves(&item, &roots, Path::new(&archive.archive_path)).unwrap();
        assert_eq!((plan.folders.len(), plan.total_files), (2, 2));
        assert!(plan.folders.iter().all(|f| f.will_set_aside_existing));
        // Un jeton falsifié ou obsolète est refusé avant toute écriture.
        assert!(
            execute_restore_game_saves(
                &item,
                &roots,
                Path::new(&archive.archive_path),
                "0000000000000000",
                1_766_100_000,
            )
            .is_err()
        );
        let restored = execute_restore_game_saves(
            &item,
            &roots,
            Path::new(&archive.archive_path),
            &plan.token,
            1_766_100_000,
        )
        .unwrap();
        assert_eq!((restored.folders_restored, restored.files_restored), (2, 2));
        assert_eq!(restored.set_aside.len(), 2);
        assert_eq!(fs::read(&my_games_save).unwrap().len(), 2000);
        let aside = restored
            .set_aside
            .iter()
            .find(|p| p.contains("Nebula Drift avant restauration"))
            .unwrap();
        assert_eq!(
            fs::read(Path::new(aside).join("profiles/p1.sav")).unwrap(),
            b"newer"
        );

        // Un dossier supprimé depuis est recréé, sans rien mettre de côté.
        fs::remove_dir_all(temp.join("Steam/userdata/123/900100")).unwrap();
        fs::remove_dir_all(temp.join("MyGames/Nebula Drift")).unwrap();
        let plan_again =
            prepare_restore_game_saves(&item, &roots, Path::new(&archive.archive_path)).unwrap();
        assert!(
            plan_again
                .folders
                .iter()
                .all(|f| !f.will_set_aside_existing)
        );
        let again = execute_restore_game_saves(
            &item,
            &roots,
            Path::new(&archive.archive_path),
            &plan_again.token,
            1_766_200_000,
        )
        .unwrap();
        assert!(again.set_aside.is_empty());
        assert!(
            temp.join("Steam/userdata/123/900100/remote/slot1.sav")
                .is_file()
        );

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn refuses_unsafe_destinations_other_games_and_foreign_paths() {
        let temp = temp_dir();
        let mut roots = roots_with_saves(&temp);
        let roaming = temp.join("Roaming");
        fs::create_dir_all(&roaming).unwrap();
        roots.appdata_roaming = Some(roaming.clone());
        let item = game(&temp.join("install"));
        let backups = temp.join("Backups");
        fs::create_dir_all(&backups).unwrap();

        assert!(archive_game_saves(&item, &roots, &temp.join("missing"), 1).is_err());
        let mut nothing = game(&temp.join("install"));
        nothing.name = "Other Title".to_string();
        nothing.steam_app_id = None;
        assert!(archive_game_saves(&nothing, &roots, &backups, 1).is_err());

        let archive = archive_game_saves(&item, &roots, &backups, 2).unwrap();
        let mut other = game(&temp.join("install"));
        other.id = "steam:42".to_string();
        let err = prepare_restore_game_saves(&other, &roots, Path::new(&archive.archive_path))
            .unwrap_err();
        assert!(err.contains("Nebula Drift"), "{err}");

        // Archive forgée : helper de construction.
        let forged = backups.join("forged.zip");
        let build = |location: &str, path: &Path| {
            let manifest_json = serde_json::json!({
                "format": SAVES_ARCHIVE_FORMAT, "version": 1, "itemId": item.id,
                "gameName": item.name, "createdAtSecs": 0,
                "folders": [{ "location": location, "originalPath": path.to_string_lossy(), "sizeBytes": 1 }]
            })
            .to_string();
            let mut zip = zip::ZipWriter::new(fs::File::create(&forged).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file(MANIFEST_NAME, options).unwrap();
            zip.write_all(manifest_json.as_bytes()).unwrap();
            zip.start_file("saves/0/../../escaped.txt", options)
                .unwrap();
            zip.write_all(b"x").unwrap();
            zip.start_file("saves/0/ok.sav", options).unwrap();
            zip.write_all(b"ok").unwrap();
            zip.finish().unwrap();
        };

        // 1. Chemin hors racines de sauvegardes -> refusé.
        let outside = temp.join("Outside").join("victim");
        fs::create_dir_all(outside.parent().unwrap()).unwrap();
        build("my_games", &outside);
        assert!(
            prepare_restore_game_saves(&item, &roots, &forged)
                .unwrap_err()
                .starts_with("Emplacement refusé")
        );
        assert!(!outside.exists());

        // 2. Sous-dossier quelconque dans AppData\Roaming (ex. Roaming\AutreProgramme\Profil) -> refusé (MOK-97).
        let roaming_other = roaming.join("AutreProgramme").join("Profil");
        fs::create_dir_all(roaming_other.parent().unwrap()).unwrap();
        build("appdata_roaming", &roaming_other);
        assert!(
            prepare_restore_game_saves(&item, &roots, &forged)
                .unwrap_err()
                .starts_with("Emplacement refusé")
        );
        assert!(!roaming_other.exists());

        // 3. Dossier de nom protégé -> refusé (MOK-97).
        let protected_dir = roaming.join("Microsoft");
        build("appdata_roaming", &protected_dir);
        assert!(
            prepare_restore_game_saves(&item, &roots, &forged)
                .unwrap_err()
                .starts_with("Emplacement refusé")
        );
        assert!(!protected_dir.exists());

        // 4. Autre AppID dans Steam userdata/<compte>/<autre AppID> -> refusé (MOK-97).
        let other_appid = temp.join("Steam/userdata/123/999999");
        build("steam_userdata", &other_appid);
        assert!(
            prepare_restore_game_saves(&item, &roots, &forged)
                .unwrap_err()
                .starts_with("Emplacement refusé")
        );
        assert!(!other_appid.exists());

        // 5. Dossier non lié au jeu dans My Games -> refusé (MOK-97).
        let unrelated = temp.join("MyGames").join("Forged Target");
        build("my_games", &unrelated);
        assert!(
            prepare_restore_game_saves(&item, &roots, &forged)
                .unwrap_err()
                .starts_with("Emplacement refusé")
        );
        assert!(!unrelated.exists());

        // 6. Dossier légitime du jeu (MyGames\Nebula Drift) -> accepté, et `../../escaped.txt` ne sort pas.
        let legitimate = temp.join("MyGames").join("Nebula Drift");
        fs::remove_dir_all(&legitimate).unwrap();
        build("my_games", &legitimate);
        let plan = prepare_restore_game_saves(&item, &roots, &forged).unwrap();
        assert_eq!(plan.total_files, 1);
        let restored = execute_restore_game_saves(&item, &roots, &forged, &plan.token, 5).unwrap();
        assert_eq!(restored.files_restored, 1);
        assert!(legitimate.join("ok.sav").is_file());
        assert!(!temp.join("MyGames/escaped.txt").exists() && !temp.join("escaped.txt").exists());

        fs::write(&forged, b"not a zip").unwrap();
        assert!(prepare_restore_game_saves(&item, &roots, &forged).is_err());

        let _ = fs::remove_dir_all(&temp);
    }
}
