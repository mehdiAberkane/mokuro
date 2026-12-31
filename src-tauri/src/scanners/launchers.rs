use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::Value;

#[cfg(windows)]
use crate::fs_guard::read_bounded;
use crate::fs_guard::{
    MAX_MANIFEST_READ_BYTES, read_bounded_string, safe_join_relative, trusted_local_path,
};
use crate::models::{
    InstalledItem, ItemKind, ItemSource, SizeSource, clean_opt_string, decode_xml_entities,
    extract_drive, normalize_path,
};
use crate::scanners::steam::unix_secs_to_iso_date;

/// Détecte les jeux installés via les launchers PC additionnels :
/// Epic Games Store (`.item`), GOG Galaxy, Xbox / PC Game Pass (`XboxGames` / `.GamingRoot`),
/// Ubisoft Connect, EA App, Riot Client et itch.io. Sur macOS : Epic, GOG et Battle.net.
pub fn scan_additional_launchers() -> Vec<InstalledItem> {
    let mut items = Vec::new();
    let mut seen_locations = HashSet::new();
    let mut seen_ids = HashSet::new();

    let mut push_unique = |item: InstalledItem| {
        if !seen_ids.insert(item.id.clone()) {
            return;
        }
        if let Some(loc) = item.install_location.as_deref() {
            if seen_locations.insert(loc.to_ascii_lowercase()) {
                items.push(item);
            }
        } else {
            items.push(item);
        }
    };

    for item in scan_epic_games() {
        push_unique(item);
    }

    for item in scan_xbox_game_pass() {
        push_unique(item);
    }

    for item in scan_riot_client() {
        push_unique(item);
    }

    for item in scan_itch_apps() {
        push_unique(item);
    }

    #[cfg(target_os = "macos")]
    {
        use crate::scanners::{mac_apps::default_application_roots, mac_launchers};
        let roots = default_application_roots();
        for item in mac_launchers::scan_gog_games(&roots)
            .into_iter()
            .chain(mac_launchers::scan_battlenet_games(&roots))
        {
            push_unique(item);
        }
    }

    #[cfg(windows)]
    {
        for item in scan_windows_launcher_registries() {
            push_unique(item);
        }
    }

    items
}

fn path_mtime_iso(path: &Path) -> Option<String> {
    let secs = fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs();
    unix_secs_to_iso_date(secs)
}

/// Parse un manifeste JSON Epic Games (`*.item`).
/// Ignore les installations incomplètes et les DLC / add-ons (`MainGameAppName != AppName`).
pub fn parse_epic_manifest_item(
    content: &str,
    require_existing_dir: bool,
) -> Option<InstalledItem> {
    let json: Value = serde_json::from_str(content).ok()?;

    if json
        .get("bIsIncompleteInstall")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return None;
    }

    let app_name = clean_opt_string(json.get("AppName").and_then(Value::as_str))?;
    if let Some(main_game) = clean_opt_string(json.get("MainGameAppName").and_then(Value::as_str))
        && !main_game.eq_ignore_ascii_case(&app_name)
    {
        // DLC ou contenu additionnel rattaché à un jeu principal
        return None;
    }

    let display_name = clean_opt_string(json.get("DisplayName").and_then(Value::as_str))?;
    let raw_loc = clean_opt_string(json.get("InstallLocation").and_then(Value::as_str))?;
    let trusted_loc = trusted_local_path(&raw_loc)?;
    let install_location = trusted_loc.to_str().and_then(normalize_path)?;

    if require_existing_dir && !trusted_loc.is_dir() {
        return None;
    }

    let version = clean_opt_string(json.get("AppVersionString").and_then(Value::as_str));
    let install_size = json
        .get("InstallSize")
        .and_then(Value::as_u64)
        .filter(|&s| s > 0);
    let (size_bytes, size_source) = match install_size {
        Some(bytes) => (Some(bytes), SizeSource::DiskExact),
        None => (None, SizeSource::Unknown),
    };

    let display_icon = clean_opt_string(json.get("LaunchExecutable").and_then(Value::as_str))
        .and_then(|rel| safe_join_relative(Path::new(&install_location), &rel))
        .and_then(|full| full.to_str().and_then(normalize_path));

    let drive = extract_drive(&install_location);
    let install_date = path_mtime_iso(Path::new(&install_location));

    Some(InstalledItem {
        id: format!("launcher:epic:{}", app_name.to_ascii_lowercase()),
        name: display_name,
        kind: ItemKind::Game,
        source: ItemSource::Launcher,
        publisher: Some("Epic Games".to_string()),
        version,
        install_location: Some(install_location),
        drive,
        size_bytes,
        size_source,
        install_date,
        version_date: None,
        last_used_at: None,
        uninstall_string: None,
        display_icon,
        icon_cache_path: None,
        steam_app_id: None,
        startup_impact: Default::default(),
        startup_entries: Vec::new(),
    })
}

/// Scanne un dossier de manifestes Epic Games (`*.item`).
pub fn scan_epic_manifests_dir(
    manifests_dir: &Path,
    require_existing_dir: bool,
) -> Vec<InstalledItem> {
    let Ok(entries) = fs::read_dir(manifests_dir) else {
        return Vec::new();
    };

    let mut items = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_item = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("item"));
        if !is_item {
            continue;
        }
        let Some(content) = read_bounded_string(&path, MAX_MANIFEST_READ_BYTES) else {
            continue;
        };
        if let Some(mut parsed) = parse_epic_manifest_item(&content, require_existing_dir) {
            if parsed.install_date.is_none() {
                parsed.install_date = path_mtime_iso(&path);
            }
            items.push(parsed);
        }
    }

    items
}

#[cfg(target_os = "macos")]
fn scan_epic_games() -> Vec<InstalledItem> {
    env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(|home| crate::scanners::mac_launchers::epic_manifests_dir(Path::new(&home)))
        .map(|dir| scan_epic_manifests_dir(&dir, true))
        .unwrap_or_default()
}

#[cfg(not(target_os = "macos"))]
fn scan_epic_games() -> Vec<InstalledItem> {
    let program_data = env::var("PROGRAMDATA").unwrap_or_else(|_| "C:\\ProgramData".to_string());
    let manifests_dir = PathBuf::from(program_data)
        .join("Epic")
        .join("EpicGamesLauncher")
        .join("Data")
        .join("Manifests");
    scan_epic_manifests_dir(&manifests_dir, true)
}

/// Données brutes d'un jeu GOG Galaxy issues du Registre Windows.
#[derive(Debug, Clone)]
pub struct RawGogGame {
    pub game_id: String,
    pub game_name: Option<String>,
    pub path: Option<String>,
    pub version: Option<String>,
    pub exe: Option<String>,
    pub uninstall_command: Option<String>,
    pub depends_on: Option<String>,
}

/// Convertit une entrée GOG Galaxy en `InstalledItem` (ignore les DLC `dependsOn`).
pub fn parse_gog_game_record(raw: RawGogGame, require_existing_dir: bool) -> Option<InstalledItem> {
    if clean_opt_string(raw.depends_on.as_deref()).is_some() {
        return None;
    }

    let name = clean_opt_string(raw.game_name.as_deref())?;
    let loc_raw = clean_opt_string(raw.path.as_deref())?;
    let trusted_loc = trusted_local_path(&loc_raw)?;
    let install_location = trusted_loc.to_str().and_then(normalize_path)?;
    if require_existing_dir && !trusted_loc.is_dir() {
        return None;
    }

    let drive = extract_drive(&install_location);
    let display_icon = clean_opt_string(raw.exe.as_deref()).and_then(|exe| normalize_path(&exe));

    Some(InstalledItem {
        id: format!("launcher:gog:{}", raw.game_id.trim().to_ascii_lowercase()),
        name,
        kind: ItemKind::Game,
        source: ItemSource::Launcher,
        publisher: Some("GOG".to_string()),
        version: clean_opt_string(raw.version.as_deref()),
        install_location: Some(install_location.clone()),
        drive,
        size_bytes: None,
        size_source: SizeSource::Unknown,
        install_date: path_mtime_iso(Path::new(&install_location)),
        version_date: None,
        last_used_at: None,
        uninstall_string: clean_opt_string(raw.uninstall_command.as_deref()),
        display_icon,
        icon_cache_path: None,
        steam_app_id: None,
        startup_impact: Default::default(),
        startup_entries: Vec::new(),
    })
}

/// Extrait la valeur d'un attribut XML simple (`Attr="Value"`) sur une balise donnée.
fn extract_xml_attr(xml: &str, tag_prefix: &str, attr_name: &str) -> Option<String> {
    let tag_start = xml.find(tag_prefix)?;
    let tag_slice = &xml[tag_start..];
    let tag_end = tag_slice.find('>')?;
    let element = &tag_slice[..tag_end];

    let pattern = format!("{attr_name}=\"");
    let val_start = element.find(&pattern)? + pattern.len();
    let rest = &element[val_start..];
    let val_end = rest.find('"')?;
    let decoded = decode_xml_entities(&rest[..val_end]);
    clean_opt_string(Some(&decoded))
}

/// Parse un fichier `MicrosoftGame.config` d'un jeu Xbox / PC Game Pass.
pub fn parse_microsoft_game_config(
    xml: &str,
    game_root_dir: &Path,
    content_dir: &Path,
) -> Option<InstalledItem> {
    let identity_name = extract_xml_attr(xml, "<Identity", "Name");
    let version = extract_xml_attr(xml, "<Identity", "Version");
    let display_name =
        extract_xml_attr(xml, "<ShellVisuals", "DefaultDisplayName").or_else(|| {
            game_root_dir
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|s| clean_opt_string(Some(s)))
        })?;
    let publisher = extract_xml_attr(xml, "<ShellVisuals", "PublisherDisplayName")
        .unwrap_or_else(|| "Xbox / Game Pass".to_string());

    let logo_rel = extract_xml_attr(xml, "<ShellVisuals", "Square150x150Logo")
        .or_else(|| extract_xml_attr(xml, "<ShellVisuals", "Square44x44Logo"))
        .or_else(|| extract_xml_attr(xml, "<ShellVisuals", "StoreLogo"))
        .or_else(|| extract_xml_attr(xml, "<Executable", "Name"));

    let display_icon = logo_rel.filter(|rel| !rel.contains("..")).and_then(|rel| {
        let candidate = content_dir.join(rel.replace('/', "\\"));
        if candidate.is_file() {
            candidate.to_str().and_then(normalize_path)
        } else {
            None
        }
    });

    let install_location = game_root_dir.to_str().and_then(normalize_path)?;
    let drive = extract_drive(&install_location);
    let id_slug = identity_name
        .unwrap_or_else(|| display_name.clone())
        .to_ascii_lowercase();

    Some(InstalledItem {
        id: format!("launcher:xbox:{id_slug}"),
        name: display_name,
        kind: ItemKind::Game,
        source: ItemSource::Launcher,
        publisher: Some(publisher),
        version,
        install_location: Some(install_location),
        drive,
        size_bytes: None,
        size_source: SizeSource::Unknown,
        install_date: path_mtime_iso(content_dir).or_else(|| path_mtime_iso(game_root_dir)),
        version_date: None,
        last_used_at: None,
        uninstall_string: None,
        display_icon,
        icon_cache_path: None,
        steam_app_id: None,
        startup_impact: Default::default(),
        startup_entries: Vec::new(),
    })
}

/// Scanne un dossier racine `XboxGames` contenant des jeux PC Game Pass (`MicrosoftGame.config`).
pub fn scan_xbox_games_dir(xbox_root: &Path) -> Vec<InstalledItem> {
    let Ok(entries) = fs::read_dir(xbox_root) else {
        return Vec::new();
    };

    let mut items = Vec::new();
    for entry in entries.flatten() {
        let game_dir = entry.path();
        if !game_dir.is_dir() {
            continue;
        }

        let content_dir = game_dir.join("Content");
        let (cfg_path, base_dir) = if content_dir.join("MicrosoftGame.config").is_file() {
            (content_dir.join("MicrosoftGame.config"), content_dir)
        } else if game_dir.join("MicrosoftGame.config").is_file() {
            (game_dir.join("MicrosoftGame.config"), game_dir.clone())
        } else {
            continue;
        };

        let Some(xml) = read_bounded_string(&cfg_path, MAX_MANIFEST_READ_BYTES) else {
            continue;
        };
        if let Some(item) = parse_microsoft_game_config(&xml, &game_dir, &base_dir) {
            items.push(item);
        }
    }

    items
}

/// Parse le nom du dossier configuré dans le fichier binaire `.GamingRoot` (UTF-16LE après l'en-tête 8 octets).
pub fn parse_gaming_root_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.len() <= 8 || &bytes[..4] != b"RGBX" {
        return None;
    }
    let payload = &bytes[8..];
    let units: Vec<u16> = payload
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|&u| u != 0)
        .collect();
    let decoded = String::from_utf16_lossy(&units);
    let cleaned = decoded.trim().trim_matches(['\\', '/']);
    if cleaned.is_empty() || cleaned.contains("..") {
        None
    } else {
        Some(cleaned.to_string())
    }
}

#[cfg(windows)]
fn scan_xbox_game_pass() -> Vec<InstalledItem> {
    let mut items = Vec::new();
    let mut scanned_roots = HashSet::new();

    // Uniquement les volumes locaux (fixes ou amovibles avec un support présent) : sonder les
    // lettres C à Z une par une peut bloquer plusieurs secondes sur un lecteur réseau déconnecté
    // ou un lecteur optique vide.
    for volume in crate::disk_size::collect_local_drive_volumes() {
        let drive_root = PathBuf::from(format!("{}\\", volume.drive));
        if !drive_root.is_dir() {
            continue;
        }

        let mut candidate_dirs = Vec::new();
        let gaming_root_file = drive_root.join(".GamingRoot");
        if let Some(bytes) = read_bounded(&gaming_root_file, 64 * 1024)
            && let Some(folder_name) = parse_gaming_root_bytes(&bytes)
            && let Some(joined) = safe_join_relative(&drive_root, &folder_name)
        {
            candidate_dirs.push(joined);
        }
        candidate_dirs.push(drive_root.join("XboxGames"));

        for dir in candidate_dirs {
            if !dir.is_dir() {
                continue;
            }
            if let Some(norm) = dir.to_str().and_then(normalize_path)
                && scanned_roots.insert(norm.to_ascii_lowercase())
            {
                items.extend(scan_xbox_games_dir(&dir));
            }
        }
    }

    items
}

#[cfg(not(windows))]
fn scan_xbox_game_pass() -> Vec<InstalledItem> {
    Vec::new()
}

fn scan_riot_client() -> Vec<InstalledItem> {
    let installs_path = PathBuf::from("C:\\ProgramData\\Riot Games\\RiotClientInstalls.json");
    let Some(content) = read_bounded_string(&installs_path, MAX_MANIFEST_READ_BYTES) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<Value>(&content) else {
        return Vec::new();
    };

    let mut items = Vec::new();
    if let Some(associated) = json.get("associated_client").and_then(Value::as_object) {
        for raw_game_dir in associated.keys() {
            let Some(path) = trusted_local_path(raw_game_dir) else {
                continue;
            };
            let Some(loc) = path.to_str().and_then(normalize_path) else {
                continue;
            };
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|s| clean_opt_string(Some(s)))
            else {
                continue;
            };

            let drive = extract_drive(&loc);
            items.push(InstalledItem {
                id: format!("launcher:riot:{}", name.to_ascii_lowercase()),
                name,
                kind: ItemKind::Game,
                source: ItemSource::Launcher,
                publisher: Some("Riot Games".to_string()),
                version: None,
                install_location: Some(loc),
                drive,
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

fn scan_itch_apps() -> Vec<InstalledItem> {
    let Ok(appdata) = env::var("APPDATA") else {
        return Vec::new();
    };
    let apps_dir = PathBuf::from(appdata).join("itch").join("apps");
    let Ok(entries) = fs::read_dir(&apps_dir) else {
        return Vec::new();
    };

    let mut items = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(ToString::to_string) else {
            continue;
        };
        let install_location = path.to_str().and_then(normalize_path);
        let drive = install_location.as_deref().and_then(extract_drive);
        items.push(InstalledItem {
            id: format!("launcher:itch:{}", name.to_ascii_lowercase()),
            name,
            kind: ItemKind::Game,
            source: ItemSource::Launcher,
            publisher: Some("itch.io".to_string()),
            version: None,
            install_location,
            drive,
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

    items
}

#[cfg(windows)]
fn scan_windows_launcher_registries() -> Vec<InstalledItem> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};

    let mut items = Vec::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);

    // GOG Galaxy
    for gog_root in [
        "SOFTWARE\\WOW6432Node\\GOG.com\\Games",
        "SOFTWARE\\GOG.com\\Games",
    ] {
        if let Ok(gog_key) = hklm.open_subkey_with_flags(gog_root, KEY_READ) {
            for game_id in gog_key.enum_keys().flatten() {
                let Ok(sub) = gog_key.open_subkey_with_flags(&game_id, KEY_READ) else {
                    continue;
                };
                let raw = RawGogGame {
                    game_id,
                    game_name: sub.get_value::<String, _>("gameName").ok(),
                    path: sub.get_value::<String, _>("path").ok(),
                    version: sub.get_value::<String, _>("ver").ok(),
                    exe: sub.get_value::<String, _>("exe").ok(),
                    uninstall_command: sub.get_value::<String, _>("uninstallCommand").ok(),
                    depends_on: sub.get_value::<String, _>("dependsOn").ok(),
                };
                if let Some(item) = parse_gog_game_record(raw, true) {
                    items.push(item);
                }
            }
        }
    }

    // Ubisoft Connect
    if let Ok(ubi_key) = hklm.open_subkey_with_flags(
        "SOFTWARE\\WOW6432Node\\Ubisoft\\Launcher\\Installs",
        KEY_READ,
    ) {
        for sub_name in ubi_key.enum_keys().flatten() {
            let Ok(sub) = ubi_key.open_subkey_with_flags(&sub_name, KEY_READ) else {
                continue;
            };
            let Ok(raw_dir) = sub.get_value::<String, _>("InstallDir") else {
                continue;
            };
            let Some(loc) = normalize_path(&raw_dir) else {
                continue;
            };
            let path = PathBuf::from(&loc);
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|s| clean_opt_string(Some(s)))
            else {
                continue;
            };
            let drive = extract_drive(&loc);
            items.push(InstalledItem {
                id: format!("launcher:ubisoft:{sub_name}"),
                name,
                kind: ItemKind::Game,
                source: ItemSource::Launcher,
                publisher: Some("Ubisoft".to_string()),
                version: None,
                install_location: Some(loc),
                drive,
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

    // EA Games / Electronic Arts
    for ea_root in ["SOFTWARE\\WOW6432Node\\EA Games", "SOFTWARE\\EA Games"] {
        if let Ok(ea_key) = hklm.open_subkey_with_flags(ea_root, KEY_READ) {
            for sub_name in ea_key.enum_keys().flatten() {
                let Ok(sub) = ea_key.open_subkey_with_flags(&sub_name, KEY_READ) else {
                    continue;
                };
                let Ok(raw_dir) = sub.get_value::<String, _>("Install Dir") else {
                    continue;
                };
                let Some(loc) = normalize_path(&raw_dir) else {
                    continue;
                };
                if !PathBuf::from(&loc).is_dir() {
                    continue;
                }
                let drive = extract_drive(&loc);
                items.push(InstalledItem {
                    id: format!("launcher:ea:{}", sub_name.to_ascii_lowercase()),
                    name: sub_name,
                    kind: ItemKind::Game,
                    source: ItemSource::Launcher,
                    publisher: Some("Electronic Arts".to_string()),
                    version: None,
                    install_location: Some(loc),
                    drive,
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
    }

    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    #[test]
    fn parses_epic_manifest_and_filters_dlcs_and_incomplete_installs() {
        let valid_json = r#"{
            "AppName": "Sugar",
            "MainGameAppName": "Sugar",
            "DisplayName": "Rocket League",
            "InstallLocation": "D:/EpicGames/RocketLeague",
            "InstallSize": 32212254720,
            "AppVersionString": "2.45",
            "LaunchExecutable": "Binaries/Win64/RocketLeague.exe",
            "bIsIncompleteInstall": false
        }"#;
        let item = parse_epic_manifest_item(valid_json, false).expect("valid epic manifest");
        assert_eq!(item.id, "launcher:epic:sugar");
        assert_eq!(item.name, "Rocket League");
        assert_eq!(item.kind, ItemKind::Game);
        assert_eq!(item.source, ItemSource::Launcher);
        assert_eq!(item.publisher.as_deref(), Some("Epic Games"));
        assert_eq!(item.size_bytes, Some(32_212_254_720));
        assert_eq!(item.size_source, SizeSource::DiskExact);
        assert_eq!(item.drive.as_deref(), Some("D:"));
        assert_eq!(
            item.display_icon.as_deref(),
            Some("D:\\EpicGames\\RocketLeague\\Binaries\\Win64\\RocketLeague.exe")
        );

        let dlc_json = r#"{
            "AppName": "SugarDLC",
            "MainGameAppName": "Sugar",
            "DisplayName": "DLC Pack",
            "InstallLocation": "D:/EpicGames/RocketLeague"
        }"#;
        assert!(parse_epic_manifest_item(dlc_json, false).is_none());

        let incomplete_json = r#"{
            "AppName": "Pending",
            "DisplayName": "Pending Game",
            "InstallLocation": "D:/EpicGames/Pending",
            "bIsIncompleteInstall": true
        }"#;
        assert!(parse_epic_manifest_item(incomplete_json, false).is_none());
    }

    #[test]
    fn parses_gog_records_and_skips_dlcs() {
        let game = parse_gog_game_record(
            RawGogGame {
                game_id: "1207658924".to_string(),
                game_name: Some("The Witcher 3".to_string()),
                path: Some("E:\\GOG Games\\The Witcher 3".to_string()),
                version: Some("4.04".to_string()),
                exe: Some("E:\\GOG Games\\The Witcher 3\\bin\\x64\\witcher3.exe".to_string()),
                uninstall_command: Some("E:\\GOG Games\\The Witcher 3\\unins000.exe".to_string()),
                depends_on: None,
            },
            false,
        )
        .expect("valid gog game");
        assert_eq!(game.id, "launcher:gog:1207658924");
        assert_eq!(game.publisher.as_deref(), Some("GOG"));
        assert_eq!(game.drive.as_deref(), Some("E:"));

        let dlc = parse_gog_game_record(
            RawGogGame {
                game_id: "1207658925".to_string(),
                game_name: Some("Blood and Wine".to_string()),
                path: Some("E:\\GOG Games\\The Witcher 3".to_string()),
                version: None,
                exe: None,
                uninstall_command: None,
                depends_on: Some("1207658924".to_string()),
            },
            false,
        );
        assert!(dlc.is_none());
    }

    #[test]
    fn parses_gaming_root_and_microsoft_game_config() {
        // Header RGBX + version (8 bytes) + UTF-16LE "XboxGames\0"
        let mut bytes = b"RGBX\x01\x00\x00\x00".to_vec();
        for u in "XboxGames\0".encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(
            parse_gaming_root_bytes(&bytes).as_deref(),
            Some("XboxGames")
        );

        let temp = std::env::temp_dir().join(format!(
            "mokuro_xbox_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let content_dir = temp.join("ForzaHorizon").join("Content");
        fs::create_dir_all(&content_dir).unwrap();
        let logo = content_dir.join("Square150x150Logo.png");
        fs::write(&logo, [0x89, b'P', b'N', b'G']).unwrap();
        let xml = r#"<Game configVersion="1">
            <Identity Name="Microsoft.ForzaHorizon" Publisher="CN=Microsoft" Version="1.620.0.0" />
            <ShellVisuals DefaultDisplayName="Forza Horizon" PublisherDisplayName="Xbox Game Studios" Square150x150Logo="Square150x150Logo.png" />
        </Game>"#;
        fs::write(content_dir.join("MicrosoftGame.config"), xml).unwrap();

        let games = scan_xbox_games_dir(&temp);
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].name, "Forza Horizon");
        assert_eq!(games[0].publisher.as_deref(), Some("Xbox Game Studios"));
        assert_eq!(games[0].version.as_deref(), Some("1.620.0.0"));
        assert!(
            games[0]
                .display_icon
                .as_deref()
                .unwrap_or_default()
                .ends_with("Square150x150Logo.png")
        );

        let _ = fs::remove_dir_all(&temp);
    }
}
