//! Jeux des launchers sur macOS (MOK-50) : GOG, Battle.net, et fusion avec les `.app`.
//!
//! Steam et Epic se lisent comme sous Windows (`steam.rs`, `launchers.rs`), seul leur
//! emplacement change. GOG et Battle.net n'ont pas de Registre ici : leurs jeux se
//! reconnaissent au fichier que le launcher laisse dans le jeu.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::fs_guard::{
    MAX_MANIFEST_READ_BYTES, is_safe_scannable_dir, read_bounded_string, should_skip_entry_metadata,
};
use crate::models::{
    InstalledItem, ItemKind, ItemSource, SizeSource, clean_opt_string, extract_drive,
    normalize_path,
};
use crate::scanners::launchers::{RawGogGame, parse_gog_game_record};
use crate::scanners::mac_apps::application_bundles;

/// Dossier des manifestes Epic Games (`*.item`), sous `~/Library/Application Support`.
pub fn epic_manifests_dir(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Epic/EpicGamesLauncher/Data/Manifests")
}

fn json_text(json: &Value, key: &str) -> Option<String> {
    match json.get(key)? {
        Value::String(text) => clean_opt_string(Some(text)),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// Jeux GOG : `<jeu>.app/Contents/Resources/goggame-<id>.info` (JSON). Un contenu additionnel
/// a son propre fichier, dont `rootGameId` désigne le jeu principal.
pub fn scan_gog_games(application_roots: &[PathBuf]) -> Vec<InstalledItem> {
    application_bundles(application_roots)
        .iter()
        .filter_map(|bundle| read_gog_bundle(bundle))
        .collect()
}

fn read_gog_bundle(bundle: &Path) -> Option<InstalledItem> {
    let mut infos: Vec<PathBuf> = fs::read_dir(bundle.join("Contents/Resources"))
        .ok()?
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.starts_with("goggame-") && n.ends_with(".info"))
        })
        .map(|entry| entry.path())
        .collect();
    infos.sort();
    infos.iter().find_map(|path| {
        let content = read_bounded_string(path, MAX_MANIFEST_READ_BYTES)?;
        let json: Value = serde_json::from_str(content.trim_start_matches('\u{feff}')).ok()?;
        let game_id = json_text(&json, "gameId")?;
        let depends_on = json_text(&json, "rootGameId").filter(|root| *root != game_id);
        parse_gog_game_record(
            RawGogGame {
                game_id,
                game_name: json_text(&json, "name"),
                path: Some(bundle.to_str()?.to_string()),
                version: None,
                exe: None,
                uninstall_command: None,
                depends_on,
            },
            true,
        )
    })
}

/// Jeux Battle.net : dossiers rangés dans `Applications` et contenant `.build.info`.
pub fn scan_battlenet_games(application_roots: &[PathBuf]) -> Vec<InstalledItem> {
    let mut items: Vec<InstalledItem> = Vec::new();
    for root in application_roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_real_dir = fs::symlink_metadata(&path)
                .is_ok_and(|meta| meta.is_dir() && !should_skip_entry_metadata(&meta));
            if !is_real_dir {
                continue;
            }
            let Some(build_info) =
                read_bounded_string(&path.join(".build.info"), MAX_MANIFEST_READ_BYTES)
            else {
                continue;
            };
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Some(location) = path.to_str().and_then(normalize_path) else {
                continue;
            };
            let id = format!("launcher:battlenet:{}", name.to_lowercase());
            if items.iter().any(|item| item.id == id) {
                continue;
            }
            items.push(InstalledItem {
                id,
                name,
                kind: ItemKind::Game,
                source: ItemSource::Launcher,
                publisher: Some("Blizzard Entertainment".to_string()),
                version: build_info_version(&build_info),
                drive: extract_drive(&location),
                install_location: Some(location),
                size_bytes: None,
                size_source: SizeSource::Unknown,
                install_date: None,
                version_date: None,
                last_used_at: None,
                uninstall_string: None,
                display_icon: None,
                icon_cache_path: None,
                steam_app_id: None,
                startup_impact: Default::default(),
                startup_entries: Vec::new(),
            });
        }
    }
    items
}

/// Version active d'un `.build.info` : tableau dont les colonnes, séparées par `|`, sont
/// nommées sur la première ligne (`Active!DEC:1|…|Version!STRING:0`).
fn build_info_version(content: &str) -> Option<String> {
    let mut lines = content.lines();
    let columns: Vec<&str> = lines
        .next()?
        .split('|')
        .map(|column| column.split('!').next().unwrap_or(column).trim())
        .collect();
    let version = columns.iter().position(|c| *c == "Version")?;
    let active = columns.iter().position(|c| *c == "Active");
    lines
        .map(|line| line.split('|').collect::<Vec<_>>())
        .find(|row| active.is_none_or(|i| row.get(i).is_some_and(|v| v.trim() == "1")))
        .and_then(|row| clean_opt_string(row.get(version).copied()))
}

/// Un jeu de launcher rangé dans `Applications` est aussi vu comme une application ordinaire :
/// on ne garde que le jeu, complété par ce que l'application apprend.
pub fn absorb_game_bundles(mut items: Vec<InstalledItem>) -> Vec<InstalledItem> {
    let games: Vec<(PathBuf, usize)> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| matches!(item.source, ItemSource::Steam | ItemSource::Launcher))
        .filter_map(|(index, item)| {
            let location = item.install_location.as_deref()?;
            // Un dossier partagé comme `/Applications` absorberait tout l'inventaire.
            is_safe_scannable_dir(location).then(|| (PathBuf::from(location.to_lowercase()), index))
        })
        .collect();

    let mut absorbed = Vec::new();
    for index in 0..items.len() {
        if items[index].source != ItemSource::MacApp {
            continue;
        }
        let Some(location) = items[index].install_location.as_deref() else {
            continue;
        };
        let location = PathBuf::from(location.to_lowercase());
        let Some((game_location, game_index)) =
            games.iter().find(|(game, _)| location.starts_with(game))
        else {
            continue;
        };
        absorbed.push(index);
        if *game_location == location {
            let app = items[index].clone();
            complete_from_bundle(&mut items[*game_index], app);
        }
    }

    let mut index = 0;
    items.retain(|_| {
        let keep = !absorbed.contains(&index);
        index += 1;
        keep
    });
    items
}

/// Le jeu et l'application sont le même `.app`.
fn complete_from_bundle(game: &mut InstalledItem, app: InstalledItem) {
    if game.publisher.is_none() || game.publisher.as_deref() == Some("GOG") {
        game.publisher = app.publisher.or(game.publisher.take());
    }
    game.version = game.version.take().or(app.version);
    game.display_icon = game.display_icon.take().or(app.display_icon);
    game.install_date = game.install_date.take().or(app.install_date);
    game.version_date = game.version_date.take().or(app.version_date);
    // Un jeu GOG tient entièrement dans son `.app` ; les autres se retirent par leur launcher.
    if game.id.starts_with("launcher:gog:") {
        game.uninstall_string = app.uninstall_string;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanners::launchers::scan_epic_manifests_dir;
    use crate::scanners::mac_apps::scan_application_roots;

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("mokuro_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn write(path: &Path, content: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn put_app(path: &Path, bundle_id: &str) {
        write(
            &path.join("Contents/Info.plist"),
            &format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>{bundle_id}</string><key>CFBundleShortVersionString</key><string>1.2</string></dict></plist>"#
            ),
        );
    }

    #[test]
    fn gog_and_battlenet_games_replace_their_bundles() {
        let apps = temp_root("mac_launchers");
        let gog = apps.join("Nebula Drift.app");
        put_app(&gog, "com.nebula.drift");
        let resources = gog.join("Contents/Resources");
        // Le contenu additionnel (premier dans l'ordre des noms) ne doit pas être pris pour le jeu.
        write(
            &resources.join("goggame-100.info"),
            r#"{"gameId":"100","rootGameId":"200","name":"Nebula Drift - Bonus"}"#,
        );
        write(
            &resources.join("goggame-200.info"),
            r#"{"gameId":"200","rootGameId":"200","name":"Nebula Drift"}"#,
        );
        let card_game = apps.join("Card Game");
        put_app(&card_game.join("Card Game.app"), "com.example.cards");
        write(
            &card_game.join(".build.info"),
            "Branch!STRING:0|Active!DEC:1|Version!STRING:0\neu|0|1.0\nus|1|31.2.4\n",
        );
        put_app(&apps.join("Editor.app"), "com.example.editor");

        let roots = [apps.clone()];
        let mut items = scan_gog_games(&roots);
        items.extend(scan_battlenet_games(&roots));
        assert_eq!(items.len(), 2);
        items.extend(scan_application_roots(&roots));
        assert_eq!(items.len(), 5);
        let items = absorb_game_bundles(items);
        let _ = fs::remove_dir_all(&apps);

        let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "launcher:gog:200",
                "launcher:battlenet:card game",
                "mac:com.example.editor"
            ]
        );
        assert_eq!(items[0].name, "Nebula Drift");
        assert_eq!(items[0].kind, ItemKind::Game);
        assert_eq!(items[0].version.as_deref(), Some("1.2"));
        assert!(
            items[0]
                .uninstall_string
                .as_deref()
                .is_some_and(|u| u.starts_with("trash:"))
        );
        assert_eq!(items[1].version.as_deref(), Some("31.2.4"));
        assert_eq!(items[1].uninstall_string, None);
    }

    #[test]
    fn a_game_located_in_a_shared_root_absorbs_nothing() {
        let app = |id: &str, source, location: &str| InstalledItem {
            id: id.to_string(),
            name: id.to_string(),
            kind: ItemKind::Program,
            source,
            publisher: None,
            version: None,
            install_location: Some(location.to_string()),
            drive: None,
            size_bytes: None,
            size_source: SizeSource::Unknown,
            install_date: None,
            version_date: None,
            last_used_at: None,
            uninstall_string: None,
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: None,
            startup_impact: Default::default(),
            startup_entries: Vec::new(),
        };
        let items = vec![
            app("launcher:epic:x", ItemSource::Launcher, "/Applications"),
            app("mac:a", ItemSource::MacApp, "/Applications/A.app"),
            // Même début de nom, mais autre dossier.
            app("launcher:epic:b", ItemSource::Launcher, "/Applications/B"),
            app("mac:b", ItemSource::MacApp, "/Applications/B2/B2.app"),
        ];
        assert_eq!(absorb_game_bundles(items).len(), 4);
    }

    #[test]
    fn reads_epic_manifests_of_a_mac_home() {
        let home = temp_root("mac_epic");
        let game = home.join("Epic Games/NebulaRacer");
        fs::create_dir_all(game.join("NebulaRacer.app")).unwrap();
        write(
            &epic_manifests_dir(&home).join("A1B2.item"),
            &serde_json::json!({
                "AppName": "Racer",
                "MainGameAppName": "Racer",
                "DisplayName": "Nebula Racer",
                "InstallLocation": game,
                "InstallSize": 4096,
                "LaunchExecutable": "NebulaRacer.app/Contents/MacOS/NebulaRacer",
                "AppVersionString": "3.1"
            })
            .to_string(),
        );
        let items = scan_epic_manifests_dir(&epic_manifests_dir(&home), true);
        let _ = fs::remove_dir_all(&home);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "launcher:epic:racer");
        assert_eq!(items[0].install_location.as_deref(), game.to_str());
        assert_eq!(items[0].size_bytes, Some(4096));
    }
}
