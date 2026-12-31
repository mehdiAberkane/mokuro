use std::collections::HashMap;

use serde::Deserialize;

use crate::models::{
    InstalledItem, ItemKind, ItemSource, SizeSource, clean_opt_string, extract_drive,
    infer_dir_from_icon_or_cmd, normalize_install_date, normalize_path,
};

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawRegistryEntry {
    pub display_name: Option<String>,
    pub publisher: Option<String>,
    pub display_version: Option<String>,
    pub install_location: Option<String>,
    pub install_date: Option<String>,
    pub estimated_size_kb: Option<u32>,
    pub uninstall_string: Option<String>,
    pub quiet_uninstall_string: Option<String>,
    pub display_icon: Option<String>,
    pub system_component: Option<u32>,
    pub parent_key_name: Option<String>,
    pub release_type: Option<String>,
    pub windows_installer: Option<u32>,
}

/// Détecte un AppID Steam depuis le nom de sous-clé (`Steam App 730`)
/// ou la chaîne de désinstallation (`steam://uninstall/730`).
pub fn extract_steam_app_id(subkey_name: &str, uninstall_string: Option<&str>) -> Option<u32> {
    if let Some(rest) = subkey_name.strip_prefix("Steam App ")
        && let Ok(id) = rest.trim().parse::<u32>()
    {
        return Some(id);
    }

    if let Some(cmd) = uninstall_string {
        let lower = cmd.to_ascii_lowercase();
        if let Some(idx) = lower.find("steam://uninstall/") {
            let digits: String = cmd[idx + "steam://uninstall/".len()..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(id) = digits.parse::<u32>() {
                return Some(id);
            }
        }
    }

    None
}

/// Indique si une entrée du Registre doit être exclue (composant système, patch KB, mise à jour).
fn should_skip_entry(raw: &RawRegistryEntry, display_name: &str) -> bool {
    if raw.system_component == Some(1) {
        return true;
    }

    if clean_opt_string(raw.parent_key_name.as_deref()).is_some() {
        return true;
    }

    if let Some(release_type) = clean_opt_string(raw.release_type.as_deref()) {
        let lower = release_type.to_ascii_lowercase();
        if lower.contains("update") || lower.contains("hotfix") || lower.contains("servicepack") {
            return true;
        }
    }

    let has_uninstall = clean_opt_string(raw.uninstall_string.as_deref()).is_some()
        || clean_opt_string(raw.quiet_uninstall_string.as_deref()).is_some();

    // Exclure les entrées purement internes (ex: correctifs KB sans désinstalleur)
    !has_uninstall && display_name.starts_with("KB") && display_name.len() >= 6
}

/// Parse et normalise une entrée brute du Registre Windows en `InstalledItem`.
pub fn parse_registry_entry(
    subkey_name: &str,
    source: ItemSource,
    raw: RawRegistryEntry,
) -> Option<InstalledItem> {
    let name = clean_opt_string(raw.display_name.as_deref())?;
    if should_skip_entry(&raw, &name) {
        return None;
    }

    let uninstall_string = clean_opt_string(raw.uninstall_string.as_deref())
        .or_else(|| clean_opt_string(raw.quiet_uninstall_string.as_deref()));

    // Les vraies applications installées ont quasi toujours un désinstalleur ou un chemin d'install
    let explicit_location = raw.install_location.as_deref().and_then(normalize_path);

    let display_icon = clean_opt_string(raw.display_icon.as_deref());

    let install_location = explicit_location
        .or_else(|| display_icon.as_deref().and_then(infer_dir_from_icon_or_cmd))
        .or_else(|| {
            uninstall_string
                .as_deref()
                .and_then(infer_dir_from_icon_or_cmd)
        });

    if uninstall_string.is_none() && install_location.is_none() {
        return None;
    }

    let drive = install_location.as_deref().and_then(extract_drive);

    let (size_bytes, size_source) = match raw.estimated_size_kb {
        Some(kb) if kb > 0 => (Some(u64::from(kb) * 1024), SizeSource::RegistryEstimated),
        _ => (None, SizeSource::Unknown),
    };

    let steam_app_id = extract_steam_app_id(subkey_name, uninstall_string.as_deref());
    let kind = if steam_app_id.is_some() {
        ItemKind::Game
    } else {
        ItemKind::Program
    };

    let source_prefix = match source {
        ItemSource::RegistryHklm64 => "hklm64",
        ItemSource::RegistryHklm32 => "hklm32",
        ItemSource::RegistryHkcu => "hkcu",
        _ => "reg",
    };

    let id = format!("reg:{source_prefix}:{}", subkey_name.trim());

    Some(InstalledItem {
        id,
        name,
        kind,
        source,
        publisher: clean_opt_string(raw.publisher.as_deref()),
        version: clean_opt_string(raw.display_version.as_deref()),
        install_location,
        drive,
        size_bytes,
        size_source,
        install_date: raw.install_date.as_deref().and_then(normalize_install_date),
        version_date: None,
        last_used_at: None,
        uninstall_string,
        display_icon,
        icon_cache_path: None,
        steam_app_id,
        startup_impact: Default::default(),
        startup_entries: Vec::new(),
    })
}

/// Calcule un score de richesse pour choisir la meilleure fiche en cas de doublon inter-ruches.
fn richness_score(item: &InstalledItem) -> u8 {
    let mut score = 0u8;
    if item.install_location.is_some() {
        score += 3;
    }
    if item.size_bytes.is_some() {
        score += 2;
    }
    if item.version.is_some() {
        score += 1;
    }
    if item.publisher.is_some() {
        score += 1;
    }
    if item.install_date.is_some() {
        score += 1;
    }
    if item.display_icon.is_some() {
        score += 1;
    }
    score
}

/// Déduplique les entrées trouvées en double entre HKLM 64, HKLM 32 et HKCU,
/// tout en fusionnant les champs manquants de l'entrée secondaire et en conservant distinctes
/// deux installations dans des dossiers différents (MOK-36).
pub fn deduplicate_registry_items(items: Vec<InstalledItem>) -> Vec<InstalledItem> {
    let mut by_key: HashMap<String, Vec<InstalledItem>> = HashMap::with_capacity(items.len());

    for item in items {
        let base_key = if let Some(app_id) = item.steam_app_id {
            format!("steam:{app_id}")
        } else {
            format!(
                "{}|{}",
                item.name.to_ascii_lowercase(),
                item.version
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
            )
        };

        let bucket = by_key.entry(base_key).or_default();
        // Fusionner si même steam_app_id, ou même dossier normalisé, ou l'un des deux sans dossier.
        let matching = bucket.iter_mut().find(|existing| {
            if item.steam_app_id.is_some() && existing.steam_app_id == item.steam_app_id {
                return true;
            }
            match (
                existing.install_location.as_deref(),
                item.install_location.as_deref(),
            ) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                (None, _) | (_, None) => true,
            }
        });

        if let Some(existing) = matching {
            if richness_score(&item) > richness_score(existing) {
                let mut winner = item;
                merge_missing_fields(&mut winner, existing);
                *existing = winner;
            } else {
                merge_missing_fields(existing, &item);
            }
        } else {
            bucket.push(item);
        }
    }

    let mut result: Vec<InstalledItem> = by_key.into_values().flatten().collect();
    result.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    result
}

fn merge_missing_fields(target: &mut InstalledItem, fallback: &InstalledItem) {
    if target.publisher.is_none() {
        target.publisher = fallback.publisher.clone();
    }
    if target.version.is_none() {
        target.version = fallback.version.clone();
    }
    if target.install_location.is_none() {
        target.install_location = fallback.install_location.clone();
        target.drive = fallback.drive.clone();
    }
    if target.size_bytes.is_none() && fallback.size_bytes.is_some() {
        target.size_bytes = fallback.size_bytes;
        target.size_source = fallback.size_source;
    }
    if target.install_date.is_none() {
        target.install_date = fallback.install_date.clone();
    }
    if target.uninstall_string.is_none() {
        target.uninstall_string = fallback.uninstall_string.clone();
    }
    if target.display_icon.is_none() {
        target.display_icon = fallback.display_icon.clone();
    }
    if target.steam_app_id.is_none() {
        target.steam_app_id = fallback.steam_app_id;
    }
}

/// Scanne les clés Uninstall du Registre Windows (HKLM 64-bit, HKLM 32-bit, HKCU).
#[cfg(windows)]
pub fn scan_windows_registry() -> Vec<InstalledItem> {
    use winreg::RegKey;
    use winreg::enums::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    };

    const UNINSTALL_PATH: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";

    let roots = [
        (
            HKEY_LOCAL_MACHINE,
            KEY_READ | KEY_WOW64_64KEY,
            ItemSource::RegistryHklm64,
        ),
        (
            HKEY_LOCAL_MACHINE,
            KEY_READ | KEY_WOW64_32KEY,
            ItemSource::RegistryHklm32,
        ),
        (HKEY_CURRENT_USER, KEY_READ, ItemSource::RegistryHkcu),
    ];

    let mut collected = Vec::new();

    for (hive, flags, source) in roots {
        let root = RegKey::predef(hive);
        let Ok(uninstall_key) = root.open_subkey_with_flags(UNINSTALL_PATH, flags) else {
            continue;
        };

        for subkey_name in uninstall_key.enum_keys().flatten() {
            let Ok(subkey) = uninstall_key.open_subkey_with_flags(&subkey_name, flags) else {
                continue;
            };

            let raw = RawRegistryEntry {
                display_name: subkey.get_value::<String, _>("DisplayName").ok(),
                publisher: subkey.get_value::<String, _>("Publisher").ok(),
                display_version: subkey.get_value::<String, _>("DisplayVersion").ok(),
                install_location: subkey.get_value::<String, _>("InstallLocation").ok(),
                install_date: subkey.get_value::<String, _>("InstallDate").ok(),
                estimated_size_kb: subkey.get_value::<u32, _>("EstimatedSize").ok(),
                uninstall_string: subkey.get_value::<String, _>("UninstallString").ok(),
                quiet_uninstall_string: subkey.get_value::<String, _>("QuietUninstallString").ok(),
                display_icon: subkey.get_value::<String, _>("DisplayIcon").ok(),
                system_component: subkey.get_value::<u32, _>("SystemComponent").ok(),
                parent_key_name: subkey.get_value::<String, _>("ParentKeyName").ok(),
                release_type: subkey.get_value::<String, _>("ReleaseType").ok(),
                windows_installer: subkey.get_value::<u32, _>("WindowsInstaller").ok(),
            };

            if let Some(item) = parse_registry_entry(&subkey_name, source, raw) {
                collected.push(item);
            }
        }
    }

    deduplicate_registry_items(collected)
}

#[cfg(not(windows))]
pub fn scan_windows_registry() -> Vec<InstalledItem> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_program_entry() {
        let raw = RawRegistryEntry {
            display_name: Some("  Visual Studio Code  ".to_string()),
            publisher: Some("Microsoft Corporation".to_string()),
            display_version: Some("1.98.0".to_string()),
            install_location: Some(
                "\"C:\\Users\\Dev\\AppData\\Local\\Programs\\VS Code\\\"".to_string(),
            ),
            install_date: Some("20261115".to_string()),
            estimated_size_kb: Some(409_600),
            uninstall_string: Some(
                "\"C:\\Users\\Dev\\AppData\\Local\\Programs\\VS Code\\unins000.exe\"".to_string(),
            ),
            ..Default::default()
        };

        let item = parse_registry_entry("{VSCode-GUID}", ItemSource::RegistryHkcu, raw)
            .expect("should parse valid program");

        assert_eq!(item.name, "Visual Studio Code");
        assert_eq!(item.kind, ItemKind::Program);
        assert_eq!(item.source, ItemSource::RegistryHkcu);
        assert_eq!(item.publisher.as_deref(), Some("Microsoft Corporation"));
        assert_eq!(item.version.as_deref(), Some("1.98.0"));
        assert_eq!(
            item.install_location.as_deref(),
            Some("C:\\Users\\Dev\\AppData\\Local\\Programs\\VS Code")
        );
        assert_eq!(item.drive.as_deref(), Some("C:"));
        assert_eq!(item.size_bytes, Some(409_600 * 1024));
        assert_eq!(item.size_source, SizeSource::RegistryEstimated);
        assert_eq!(item.install_date.as_deref(), Some("2026-11-15"));
    }

    #[test]
    fn filters_system_components_and_updates() {
        let sys_comp = RawRegistryEntry {
            display_name: Some("Internal Runtime".to_string()),
            uninstall_string: Some("MsiExec /X{1}".to_string()),
            system_component: Some(1),
            ..Default::default()
        };
        assert!(parse_registry_entry("SysComp", ItemSource::RegistryHklm64, sys_comp).is_none());

        let update = RawRegistryEntry {
            display_name: Some("Security Update for App".to_string()),
            uninstall_string: Some("MsiExec /X{2}".to_string()),
            release_type: Some("Security Update".to_string()),
            ..Default::default()
        };
        assert!(parse_registry_entry("Upd", ItemSource::RegistryHklm64, update).is_none());

        let parented = RawRegistryEntry {
            display_name: Some("Child Hotfix".to_string()),
            uninstall_string: Some("MsiExec /X{3}".to_string()),
            parent_key_name: Some("ParentApp".to_string()),
            ..Default::default()
        };
        assert!(parse_registry_entry("Child", ItemSource::RegistryHklm64, parented).is_none());
    }

    #[test]
    fn detects_steam_games_from_registry_entries() {
        let raw = RawRegistryEntry {
            display_name: Some("Counter-Strike 2".to_string()),
            publisher: Some("Valve".to_string()),
            install_location: Some(
                "D:\\SteamLibrary\\steamapps\\common\\Counter-Strike Global Offensive".to_string(),
            ),
            uninstall_string: Some(
                "\"C:\\Program Files (x86)\\Steam\\steam.exe\" steam://uninstall/730".to_string(),
            ),
            ..Default::default()
        };

        let item = parse_registry_entry("Steam App 730", ItemSource::RegistryHklm64, raw)
            .expect("should parse steam registry game");

        assert_eq!(item.kind, ItemKind::Game);
        assert_eq!(item.steam_app_id, Some(730));
        assert_eq!(item.drive.as_deref(), Some("D:"));
    }

    #[test]
    fn deduplicates_and_merges_fields_across_hives() {
        let sparse = parse_registry_entry(
            "AppKey32",
            ItemSource::RegistryHklm32,
            RawRegistryEntry {
                display_name: Some("Git".to_string()),
                display_version: Some("2.56.1".to_string()),
                uninstall_string: Some("C:\\Program Files\\Git\\unins000.exe".to_string()),
                install_date: Some("20261001".to_string()),
                ..Default::default()
            },
        )
        .unwrap();

        let rich = parse_registry_entry(
            "AppKey64",
            ItemSource::RegistryHklm64,
            RawRegistryEntry {
                display_name: Some("Git".to_string()),
                publisher: Some("The Git Development Community".to_string()),
                display_version: Some("2.56.1".to_string()),
                install_location: Some("C:\\Program Files\\Git".to_string()),
                estimated_size_kb: Some(300_000),
                uninstall_string: Some("C:\\Program Files\\Git\\unins000.exe".to_string()),
                ..Default::default()
            },
        )
        .unwrap();

        let merged = deduplicate_registry_items(vec![sparse, rich]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].source, ItemSource::RegistryHklm64);
        assert_eq!(merged[0].install_date.as_deref(), Some("2026-10-01"));
        assert_eq!(merged[0].size_bytes, Some(300_000 * 1024));
    }

    #[test]
    fn keeps_distinct_installations_of_same_name_and_version_in_different_folders() {
        let first = parse_registry_entry(
            "Python64",
            ItemSource::RegistryHklm64,
            RawRegistryEntry {
                display_name: Some("Python".to_string()),
                display_version: Some("3.13.0".to_string()),
                install_location: Some("C:\\Program Files\\Python313".to_string()),
                ..Default::default()
            },
        )
        .unwrap();

        let second = parse_registry_entry(
            "Python32",
            ItemSource::RegistryHklm32,
            RawRegistryEntry {
                display_name: Some("Python".to_string()),
                display_version: Some("3.13.0".to_string()),
                install_location: Some("C:\\Program Files (x86)\\Python313".to_string()),
                ..Default::default()
            },
        )
        .unwrap();

        let result = deduplicate_registry_items(vec![first, second]);
        assert_eq!(result.len(), 2);
    }
}
