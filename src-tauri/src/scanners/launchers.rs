use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::PathBuf;

use serde_json::Value;

use crate::models::{
    InstalledItem, ItemKind, ItemSource, SizeSource, clean_opt_string, extract_drive,
    normalize_path,
};

/// Détecte les jeux installés via des launchers PC additionnels (Ubisoft Connect, EA App,
/// Riot Client, itch.io) lorsque leurs métadonnées locales sont disponibles.
pub fn scan_additional_launchers() -> Vec<InstalledItem> {
    let mut items = Vec::new();
    let mut seen_locations = HashSet::new();

    let mut push_unique = |item: InstalledItem| {
        if let Some(loc) = item.install_location.as_deref() {
            if seen_locations.insert(loc.to_ascii_lowercase()) {
                items.push(item);
            }
        } else {
            items.push(item);
        }
    };

    for item in scan_riot_client() {
        push_unique(item);
    }

    for item in scan_itch_apps() {
        push_unique(item);
    }

    #[cfg(windows)]
    {
        for item in scan_windows_launcher_registries() {
            push_unique(item);
        }
    }

    items
}

fn scan_riot_client() -> Vec<InstalledItem> {
    let installs_path = PathBuf::from("C:\\ProgramData\\Riot Games\\RiotClientInstalls.json");
    let Ok(content) = fs::read_to_string(&installs_path) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<Value>(&content) else {
        return Vec::new();
    };

    let mut items = Vec::new();
    if let Some(associated) = json.get("associated_client").and_then(Value::as_object) {
        for raw_game_dir in associated.keys() {
            let Some(loc) = normalize_path(raw_game_dir) else {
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
                last_used_at: None,
                uninstall_string: None,
                display_icon: None,
                icon_cache_path: None,
                steam_app_id: None,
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
            last_used_at: None,
            uninstall_string: None,
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: None,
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
                last_used_at: None,
                uninstall_string: None,
                display_icon: None,
                icon_cache_path: None,
                steam_app_id: None,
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
                    last_used_at: None,
                    uninstall_string: None,
                    display_icon: None,
                    icon_cache_path: None,
                    steam_app_id: None,
                });
            }
        }
    }

    items
}
