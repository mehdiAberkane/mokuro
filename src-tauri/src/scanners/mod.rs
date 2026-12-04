pub mod cli_managers;
pub mod launchers;
pub mod ms_store;
pub mod portable;
pub mod registry;
pub mod steam;

use std::collections::{HashMap, HashSet};

use crate::models::InstalledItem;

/// Abstraction commune des sources d'inventaire (permet l'injection de fixtures en test).
pub trait InventoryProvider: Send + Sync {
    fn provider_name(&self) -> &'static str;
    fn scan(&self) -> Vec<InstalledItem>;
}

pub struct WindowsRegistryProvider;

impl InventoryProvider for WindowsRegistryProvider {
    fn provider_name(&self) -> &'static str {
        "windows_registry"
    }

    fn scan(&self) -> Vec<InstalledItem> {
        registry::scan_windows_registry()
    }
}

pub struct SteamLibraryProvider;

impl InventoryProvider for SteamLibraryProvider {
    fn provider_name(&self) -> &'static str {
        "steam"
    }

    fn scan(&self) -> Vec<InstalledItem> {
        steam::scan_steam_games()
    }
}

pub struct CliManagersProvider;

impl InventoryProvider for CliManagersProvider {
    fn provider_name(&self) -> &'static str {
        "cli_managers"
    }

    fn scan(&self) -> Vec<InstalledItem> {
        cli_managers::scan_cli_managers()
    }
}

pub struct AdditionalLaunchersProvider;

impl InventoryProvider for AdditionalLaunchersProvider {
    fn provider_name(&self) -> &'static str {
        "additional_launchers"
    }

    fn scan(&self) -> Vec<InstalledItem> {
        launchers::scan_additional_launchers()
    }
}

pub struct MsStoreProvider;

impl InventoryProvider for MsStoreProvider {
    fn provider_name(&self) -> &'static str {
        "ms_store"
    }

    fn scan(&self) -> Vec<InstalledItem> {
        ms_store::scan_ms_store_apps()
    }
}

pub struct PortableDirsProvider {
    pub dirs: Vec<String>,
}

impl InventoryProvider for PortableDirsProvider {
    fn provider_name(&self) -> &'static str {
        "portable_dirs"
    }

    fn scan(&self) -> Vec<InstalledItem> {
        portable::scan_portable_dirs(&self.dirs)
    }
}

/// Fusionne les entrées du Registre Windows et les jeux Steam en éliminant tout doublon.
/// Les manifests Steam font foi pour la source, le chemin et la taille (`SizeOnDisk`),
/// tandis que le Registre enrichit les métadonnées manquantes (éditeur, icône, désinstalleur).
pub fn merge_registry_and_steam(
    registry_items: Vec<InstalledItem>,
    steam_items: Vec<InstalledItem>,
) -> Vec<InstalledItem> {
    let mut steam_by_app_id: HashMap<u32, usize> = HashMap::new();
    let mut steam_by_location: HashMap<String, usize> = HashMap::new();
    let mut merged: Vec<InstalledItem> =
        Vec::with_capacity(registry_items.len() + steam_items.len());

    for game in steam_items {
        let idx = merged.len();
        if let Some(app_id) = game.steam_app_id {
            steam_by_app_id.insert(app_id, idx);
        }
        if let Some(loc) = game.install_location.as_deref() {
            steam_by_location.insert(loc.to_ascii_lowercase(), idx);
        }
        merged.push(game);
    }

    for reg_item in registry_items {
        let matched_idx = reg_item
            .steam_app_id
            .and_then(|id| steam_by_app_id.get(&id).copied())
            .or_else(|| {
                reg_item
                    .install_location
                    .as_deref()
                    .and_then(|loc| steam_by_location.get(&loc.to_ascii_lowercase()).copied())
            });

        if let Some(idx) = matched_idx {
            let steam_entry = &mut merged[idx];
            if steam_entry.publisher.is_none() {
                steam_entry.publisher = reg_item.publisher;
            }
            if steam_entry.display_icon.is_none() {
                steam_entry.display_icon = reg_item.display_icon;
            }
            if steam_entry.install_date.is_none() {
                steam_entry.install_date = reg_item.install_date;
            }
            if let Some(reg_uninstall) = reg_item.uninstall_string
                && !reg_uninstall.is_empty()
            {
                steam_entry.uninstall_string = Some(reg_uninstall);
            }
            if steam_entry.size_bytes.is_none() && reg_item.size_bytes.is_some() {
                steam_entry.size_bytes = reg_item.size_bytes;
                steam_entry.size_source = reg_item.size_source;
            }
        } else {
            merged.push(reg_item);
        }
    }

    merged.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    merged
}

/// Ajoute les éléments des sources complémentaires (CLI, portables, launchers) sans dupliquer
/// un identifiant déjà présent ni un emplacement déjà recensé (pour les jeux de launchers).
pub fn append_extra_items(
    mut base: Vec<InstalledItem>,
    extra: Vec<InstalledItem>,
) -> Vec<InstalledItem> {
    let mut seen_ids: HashSet<String> = base.iter().map(|i| i.id.clone()).collect();
    let mut seen_locations: HashSet<String> = base
        .iter()
        .filter_map(|i| i.install_location.as_deref().map(str::to_ascii_lowercase))
        .collect();

    for item in extra {
        if !seen_ids.insert(item.id.clone()) {
            continue;
        }
        // Pour les launchers additionnels et Microsoft Store, éviter les doublons sur le même dossier
        if matches!(
            item.source,
            crate::models::ItemSource::Launcher | crate::models::ItemSource::MsStore
        ) && let Some(loc) = item.install_location.as_deref()
            && !seen_locations.insert(loc.to_ascii_lowercase())
        {
            continue;
        }
        base.push(item);
    }

    base.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    base
}

/// Orchestre la collecte et la déduplication à partir de fournisseurs Registre + Steam injectés.
pub fn scan_with_providers(
    registry_provider: &dyn InventoryProvider,
    steam_provider: &dyn InventoryProvider,
) -> Vec<InstalledItem> {
    let registry_items = registry_provider.scan();
    let steam_items = steam_provider.scan();
    merge_registry_and_steam(registry_items, steam_items)
}

/// Exécute l'ensemble des scanners actifs (Registre, Steam, CLI, Launchers, Microsoft Store, Portables).
pub fn scan_all_installed(custom_portable_dirs: &[String]) -> Vec<InstalledItem> {
    let base = scan_with_providers(&WindowsRegistryProvider, &SteamLibraryProvider);
    let mut extra = Vec::new();
    extra.extend(CliManagersProvider.scan());
    extra.extend(AdditionalLaunchersProvider.scan());
    extra.extend(MsStoreProvider.scan());
    if !custom_portable_dirs.is_empty() {
        let portable_provider = PortableDirsProvider {
            dirs: custom_portable_dirs.to_vec(),
        };
        extra.extend(portable_provider.scan());
    }
    append_extra_items(base, extra)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ItemKind, ItemSource, SizeSource};

    #[test]
    fn deduplicates_steam_game_present_in_registry_and_enriches_metadata() {
        let reg_game = InstalledItem {
            id: "reg:hklm64:Steam App 730".to_string(),
            name: "Counter-Strike 2".to_string(),
            kind: ItemKind::Game,
            source: ItemSource::RegistryHklm64,
            publisher: Some("Valve".to_string()),
            version: None,
            install_location: Some(
                "D:\\SteamLibrary\\steamapps\\common\\Counter-Strike Global Offensive".to_string(),
            ),
            drive: Some("D:".to_string()),
            size_bytes: None,
            size_source: SizeSource::Unknown,
            install_date: Some("2025-09-27".to_string()),
            last_used_at: None,
            uninstall_string: Some(
                "\"C:\\Program Files (x86)\\Steam\\steam.exe\" steam://uninstall/730".to_string(),
            ),
            display_icon: Some("C:\\Program Files (x86)\\Steam\\steam\\games\\cs2.ico".to_string()),
            icon_cache_path: None,
            steam_app_id: Some(730),
            startup_impact: Default::default(),
            startup_entries: Vec::new(),
        };

        let steam_game = InstalledItem {
            id: "steam:730".to_string(),
            name: "Counter-Strike 2".to_string(),
            kind: ItemKind::Game,
            source: ItemSource::Steam,
            publisher: None,
            version: Some("build 16000000".to_string()),
            install_location: Some(
                "D:\\SteamLibrary\\steamapps\\common\\Counter-Strike Global Offensive".to_string(),
            ),
            drive: Some("D:".to_string()),
            size_bytes: Some(42_000_000_000),
            size_source: SizeSource::SteamManifest,
            install_date: Some("2026-11-20".to_string()),
            last_used_at: Some("2026-11-28".to_string()),
            uninstall_string: Some("steam://uninstall/730".to_string()),
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: Some(730),
            startup_impact: Default::default(),
            startup_entries: Vec::new(),
        };

        let other_app = InstalledItem {
            id: "reg:hklm64:7-Zip".to_string(),
            name: "7-Zip".to_string(),
            kind: ItemKind::Program,
            source: ItemSource::RegistryHklm64,
            publisher: Some("Igor Pavlov".to_string()),
            version: Some("24.09".to_string()),
            install_location: Some("C:\\Program Files\\7-Zip".to_string()),
            drive: Some("C:".to_string()),
            size_bytes: Some(5_000_000),
            size_source: SizeSource::RegistryEstimated,
            install_date: None,
            last_used_at: None,
            uninstall_string: Some("C:\\Program Files\\7-Zip\\Uninstall.exe".to_string()),
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: None,
            startup_impact: Default::default(),
            startup_entries: Vec::new(),
        };

        let merged = merge_registry_and_steam(vec![reg_game, other_app], vec![steam_game]);
        assert_eq!(merged.len(), 2);

        let cs2 = merged.iter().find(|i| i.steam_app_id == Some(730)).unwrap();
        assert_eq!(cs2.source, ItemSource::Steam);
        assert_eq!(cs2.publisher.as_deref(), Some("Valve"));
        assert_eq!(cs2.size_bytes, Some(42_000_000_000));
        assert_eq!(cs2.size_source, SizeSource::SteamManifest);
        assert_eq!(
            cs2.display_icon.as_deref(),
            Some("C:\\Program Files (x86)\\Steam\\steam\\games\\cs2.ico")
        );
        assert_eq!(cs2.last_used_at.as_deref(), Some("2026-11-28"));
    }
}
