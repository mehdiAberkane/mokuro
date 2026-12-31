pub mod cli_managers;
pub mod launchers;
#[cfg(target_os = "macos")]
pub mod mac_apps;
#[cfg(target_os = "macos")]
pub mod mac_launchers;
pub mod ms_store;
pub mod portable;
pub mod registry;
pub mod steam;

use std::collections::{HashMap, HashSet};
use std::thread;
use std::time::Instant;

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

/// Applications des dossiers `Applications` de macOS (MOK-47).
#[cfg(target_os = "macos")]
pub struct MacApplicationsProvider;

#[cfg(target_os = "macos")]
impl InventoryProvider for MacApplicationsProvider {
    fn provider_name(&self) -> &'static str {
        "mac_applications"
    }

    fn scan(&self) -> Vec<InstalledItem> {
        mac_apps::scan_mac_applications()
    }
}

/// Casks et formules Homebrew (macOS, MOK-49).
#[cfg(target_os = "macos")]
pub struct HomebrewProvider;

#[cfg(target_os = "macos")]
impl InventoryProvider for HomebrewProvider {
    fn provider_name(&self) -> &'static str {
        "homebrew"
    }

    fn scan(&self) -> Vec<InstalledItem> {
        crate::homebrew::scan_homebrew()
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
    // Applications macOS indexées par emplacement : un cask Homebrew et le `.app` qu'il a
    // installé ne font qu'un élément (MOK-49).
    let mut mac_app_by_location: HashMap<String, usize> = base
        .iter()
        .enumerate()
        .filter(|(_, i)| is_mac_bundle_source(i.source))
        .filter_map(|(idx, i)| {
            i.install_location
                .as_deref()
                .map(|l| (l.to_lowercase(), idx))
        })
        .collect();
    let mut by_location: HashMap<String, usize> = base
        .iter()
        .enumerate()
        .filter_map(|(idx, i)| {
            i.install_location
                .as_deref()
                .map(|l| (l.to_ascii_lowercase(), idx))
        })
        .collect();

    for item in extra {
        if !seen_ids.insert(item.id.clone()) {
            continue;
        }
        if is_mac_bundle_source(item.source)
            && let Some(loc) = item.install_location.as_deref().map(str::to_lowercase)
        {
            if let Some(&idx) = mac_app_by_location.get(&loc) {
                merge_cask_and_app(&mut base[idx], item);
                continue;
            }
            mac_app_by_location.insert(loc, base.len());
        }
        // Pour les launchers additionnels et Microsoft Store, éviter les doublons sur le même dossier.
        // Quand un launcher (Epic, GOG, Ubisoft…) partage le dossier d'une entrée Registre, garder
        // le type `Game` et la source `Launcher`, et reprendre du Registre la désinstallation et l'éditeur (MOK-36).
        if matches!(
            item.source,
            crate::models::ItemSource::Launcher | crate::models::ItemSource::MsStore
        ) && let Some(loc_lower) = item
            .install_location
            .as_deref()
            .map(str::to_ascii_lowercase)
        {
            if let Some(&existing_idx) = by_location.get(&loc_lower) {
                let existing = &mut base[existing_idx];
                let existing_is_registry = matches!(
                    existing.source,
                    crate::models::ItemSource::RegistryHklm64
                        | crate::models::ItemSource::RegistryHklm32
                        | crate::models::ItemSource::RegistryHkcu
                );
                if item.source == crate::models::ItemSource::Launcher && existing_is_registry {
                    let mut merged_item = item;
                    if merged_item.uninstall_string.is_none() {
                        merged_item.uninstall_string = existing.uninstall_string.clone();
                    }
                    if (merged_item.publisher.is_none()
                        || matches!(merged_item.publisher.as_deref(), Some("GOG" | "Epic Games")))
                        && let Some(reg_pub) = existing.publisher.clone()
                    {
                        merged_item.publisher = Some(reg_pub);
                    }
                    if merged_item.display_icon.is_none() {
                        merged_item.display_icon = existing.display_icon.clone();
                    }
                    if merged_item.version.is_none() {
                        merged_item.version = existing.version.clone();
                    }
                    if merged_item.install_date.is_none() {
                        merged_item.install_date = existing.install_date.clone();
                    }
                    if merged_item.size_bytes.is_none() && existing.size_bytes.is_some() {
                        merged_item.size_bytes = existing.size_bytes;
                        merged_item.size_source = existing.size_source;
                    }
                    *existing = merged_item;
                }
                continue;
            }
            by_location.insert(loc_lower, base.len());
        } else if let Some(loc_lower) = item
            .install_location
            .as_deref()
            .map(str::to_ascii_lowercase)
        {
            by_location.entry(loc_lower).or_insert(base.len());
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

fn is_mac_bundle_source(source: crate::models::ItemSource) -> bool {
    use crate::models::ItemSource;
    matches!(
        source,
        ItemSource::MacApp | ItemSource::MacAppStore | ItemSource::HomebrewCask
    )
}

/// Fusionne un cask Homebrew et le `.app` qu'il a installé : l'élément du `.app` (identifiant
/// `mac:<bundle id>`, icône, éditeur) est gardé et prend la source `homebrew_cask` ; les
/// métadonnées manquantes viennent du cask.
fn merge_cask_and_app(existing: &mut InstalledItem, incoming: InstalledItem) {
    use crate::models::ItemSource;
    let (mut app, cask) = match (existing.source, incoming.source) {
        (ItemSource::HomebrewCask, ItemSource::HomebrewCask) => return,
        (ItemSource::HomebrewCask, _) => (incoming, existing.clone()),
        (_, ItemSource::HomebrewCask) => (existing.clone(), incoming),
        _ => return,
    };
    app.source = ItemSource::HomebrewCask;
    // Homebrew doit désinstaller ce qu'il a installé, sinon il croirait l'application présente.
    app.uninstall_string = cask.uninstall_string;
    if app.version.is_none() {
        app.version = cask.version;
    }
    if app.install_date.is_none() {
        app.install_date = cask.install_date;
    }
    *existing = app;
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

/// Durée d'une phase du scan (journalisée en mode debug pour mesurer avant d'optimiser).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhaseTiming {
    pub name: &'static str,
    pub elapsed_ms: u64,
}

impl PhaseTiming {
    pub fn since(name: &'static str, started: Instant) -> Self {
        Self {
            name,
            elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        }
    }
}

/// Résultat d'un fournisseur exécuté en parallèle.
pub struct ProviderOutput {
    pub items: Vec<InstalledItem>,
    pub timing: PhaseTiming,
}

/// Lance tous les fournisseurs en parallèle (ils sont indépendants et limités par les
/// entrées-sorties) et rend leurs résultats **dans l'ordre de la liste**, pour que la fusion
/// qui suit reste déterministe, quel que soit le fournisseur qui finit le premier.
pub fn run_providers_parallel(providers: &[&dyn InventoryProvider]) -> Vec<ProviderOutput> {
    thread::scope(|scope| {
        let handles: Vec<_> = providers
            .iter()
            .map(|provider| {
                scope.spawn(move || {
                    let started = Instant::now();
                    let items = provider.scan();
                    ProviderOutput {
                        items,
                        timing: PhaseTiming::since(provider.provider_name(), started),
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .zip(providers)
            .map(|(handle, provider)| {
                // Un fournisseur qui panique ne fait pas tomber tout le scan (builds de dev et
                // tests ; en release, `panic = "abort"` arrête de toute façon le processus).
                handle.join().unwrap_or_else(|_| ProviderOutput {
                    items: Vec::new(),
                    timing: PhaseTiming {
                        name: provider.provider_name(),
                        elapsed_ms: 0,
                    },
                })
            })
            .collect()
    })
}

/// Fusionne les résultats ordonnés `[registre, steam, extras…]` exactement comme le scan
/// séquentiel historique : Registre + Steam d'abord, puis les sources complémentaires dans l'ordre.
pub fn merge_provider_outputs(mut outputs: Vec<Vec<InstalledItem>>) -> Vec<InstalledItem> {
    if outputs.len() < 2 {
        return outputs.pop().unwrap_or_default();
    }
    let extras: Vec<InstalledItem> = outputs.split_off(2).into_iter().flatten().collect();
    let steam_items = outputs.pop().unwrap_or_default();
    let registry_items = outputs.pop().unwrap_or_default();
    append_extra_items(
        merge_registry_and_steam(registry_items, steam_items),
        extras,
    )
}

/// Exécute l'ensemble des scanners actifs (Registre, Steam, CLI, Launchers, Microsoft Store,
/// Portables) en parallèle et rend l'inventaire fusionné avec la durée de chaque fournisseur.
pub fn scan_all_installed_timed(
    custom_portable_dirs: &[String],
) -> (Vec<InstalledItem>, Vec<PhaseTiming>) {
    let portable_provider = PortableDirsProvider {
        dirs: custom_portable_dirs.to_vec(),
    };
    let mut providers: Vec<&dyn InventoryProvider> = vec![
        &WindowsRegistryProvider,
        &SteamLibraryProvider,
        &CliManagersProvider,
        &AdditionalLaunchersProvider,
        &MsStoreProvider,
    ];
    if !custom_portable_dirs.is_empty() {
        providers.push(&portable_provider);
    }
    #[cfg(target_os = "macos")]
    providers.push(&MacApplicationsProvider);
    #[cfg(target_os = "macos")]
    providers.push(&HomebrewProvider);

    let outputs = run_providers_parallel(&providers);
    let timings = outputs.iter().map(|o| o.timing.clone()).collect();
    let items = merge_provider_outputs(outputs.into_iter().map(|o| o.items).collect());
    #[cfg(target_os = "macos")]
    let items = mac_launchers::absorb_game_bundles(items);
    (items, timings)
}

/// Variante sans les durées.
pub fn scan_all_installed(custom_portable_dirs: &[String]) -> Vec<InstalledItem> {
    scan_all_installed_timed(custom_portable_dirs).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ItemKind, ItemSource, SizeSource};

    fn mac_item(
        id: &str,
        source: ItemSource,
        location: &str,
        version: Option<&str>,
    ) -> InstalledItem {
        InstalledItem {
            id: id.to_string(),
            name: "Nebula Editor".to_string(),
            kind: ItemKind::Program,
            source,
            publisher: None,
            version: version.map(ToString::to_string),
            install_location: Some(location.to_string()),
            drive: Some("/".to_string()),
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
        }
    }

    #[test]
    fn merges_a_homebrew_cask_with_the_app_it_installed_in_either_order() {
        let app = mac_item(
            "mac:io.nebula.editor",
            ItemSource::MacApp,
            "/Applications/Nebula Editor.app",
            None,
        );
        let cask = mac_item(
            "brew:cask:nebula-editor",
            ItemSource::HomebrewCask,
            "/applications/nebula editor.app",
            Some("4.2.0"),
        );
        let other = mac_item(
            "brew:formula:wget",
            ItemSource::HomebrewFormula,
            "/opt/homebrew/Cellar/wget/1.25.0",
            None,
        );

        for extras in [
            vec![app.clone(), cask.clone(), other.clone()],
            vec![cask.clone(), app.clone(), other.clone()],
        ] {
            let merged = append_extra_items(Vec::new(), extras);
            assert_eq!(merged.len(), 2);
            let editor = merged
                .iter()
                .find(|i| i.name == "Nebula Editor" && i.id.starts_with("mac:"))
                .unwrap();
            assert_eq!(editor.source, ItemSource::HomebrewCask);
            assert_eq!(editor.version.as_deref(), Some("4.2.0"));
            assert!(merged.iter().any(|i| i.id == "brew:formula:wget"));
        }
    }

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
            version_date: None,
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
            version_date: None,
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
            version_date: None,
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

    fn fixture(id: &str, name: &str, source: ItemSource, location: Option<&str>) -> InstalledItem {
        InstalledItem {
            id: id.to_string(),
            name: name.to_string(),
            kind: ItemKind::Program,
            source,
            publisher: None,
            version: None,
            install_location: location.map(str::to_string),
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
        }
    }

    /// Fournisseur de test qui répond après un délai, pour que l'ordre d'arrivée
    /// des threads diffère de l'ordre de la liste.
    struct SlowProvider {
        name: &'static str,
        delay_ms: u64,
        items: Vec<InstalledItem>,
    }

    impl InventoryProvider for SlowProvider {
        fn provider_name(&self) -> &'static str {
            self.name
        }

        fn scan(&self) -> Vec<InstalledItem> {
            std::thread::sleep(std::time::Duration::from_millis(self.delay_ms));
            self.items.clone()
        }
    }

    struct PanickingProvider;

    impl InventoryProvider for PanickingProvider {
        fn provider_name(&self) -> &'static str {
            "panicking"
        }

        fn scan(&self) -> Vec<InstalledItem> {
            panic!("fournisseur en échec");
        }
    }

    #[test]
    fn parallel_scan_gives_exactly_the_sequential_inventory() {
        let registry = SlowProvider {
            name: "registry",
            delay_ms: 40,
            items: vec![
                fixture(
                    "reg:a",
                    "Zeta",
                    ItemSource::RegistryHklm64,
                    Some("C:\\Apps\\Zeta"),
                ),
                fixture(
                    "reg:b",
                    "Alpha",
                    ItemSource::RegistryHkcu,
                    Some("C:\\Apps\\Alpha"),
                ),
            ],
        };
        let steam = SlowProvider {
            name: "steam",
            delay_ms: 25,
            items: vec![fixture(
                "steam:1",
                "Beta",
                ItemSource::Steam,
                Some("D:\\Games\\Beta"),
            )],
        };
        // Même id que le Registre (écarté) et même dossier qu'un jeu Steam (écarté),
        // la première source dans l'ordre doit gagner.
        let cli = SlowProvider {
            name: "cli",
            delay_ms: 0,
            items: vec![
                fixture("reg:a", "Zeta (doublon)", ItemSource::Scoop, None),
                fixture(
                    "scoop:git",
                    "Git",
                    ItemSource::Scoop,
                    Some("C:\\scoop\\git"),
                ),
            ],
        };
        let launchers = SlowProvider {
            name: "launchers",
            delay_ms: 10,
            items: vec![
                fixture(
                    "epic:beta",
                    "Beta Epic",
                    ItemSource::Launcher,
                    Some("D:\\Games\\Beta"),
                ),
                fixture(
                    "epic:gamma",
                    "Gamma",
                    ItemSource::Launcher,
                    Some("E:\\Gamma"),
                ),
            ],
        };
        let store = SlowProvider {
            name: "store",
            delay_ms: 5,
            items: vec![fixture(
                "store:gamma",
                "Gamma Store",
                ItemSource::MsStore,
                Some("e:\\gamma"),
            )],
        };
        let providers: Vec<&dyn InventoryProvider> =
            vec![&registry, &steam, &cli, &launchers, &store];

        // Référence : l'orchestration séquentielle historique.
        let mut extra = Vec::new();
        extra.extend(cli.scan());
        extra.extend(launchers.scan());
        extra.extend(store.scan());
        let sequential = append_extra_items(scan_with_providers(&registry, &steam), extra);

        let outputs = run_providers_parallel(&providers);
        let names: Vec<&str> = outputs.iter().map(|o| o.timing.name).collect();
        assert_eq!(names, ["registry", "steam", "cli", "launchers", "store"]);
        let parallel = merge_provider_outputs(outputs.into_iter().map(|o| o.items).collect());

        assert_eq!(parallel, sequential);
        let ids: Vec<&str> = parallel.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            ids,
            ["reg:b", "steam:1", "epic:gamma", "scoop:git", "reg:a"]
        );
    }

    #[test]
    fn a_panicking_provider_does_not_abort_the_scan() {
        let ok = SlowProvider {
            name: "ok",
            delay_ms: 0,
            items: vec![fixture("reg:a", "A", ItemSource::RegistryHklm64, None)],
        };
        let providers: Vec<&dyn InventoryProvider> = vec![&ok, &PanickingProvider];
        let outputs = run_providers_parallel(&providers);
        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0].items.len(), 1);
        assert!(outputs[1].items.is_empty());
        assert_eq!(outputs[1].timing.name, "panicking");
    }

    #[test]
    fn launcher_game_wins_over_registry_entry_at_same_location_and_keeps_uninstall() {
        let mut reg = fixture(
            "reg:hklm64:Witcher3",
            "The Witcher 3",
            ItemSource::RegistryHklm64,
            Some("D:\\Games\\Witcher3"),
        );
        reg.kind = ItemKind::Program;
        reg.publisher = Some("CD PROJEKT RED".to_string());
        reg.uninstall_string = Some("\"D:\\Games\\Witcher3\\unins000.exe\"".to_string());

        let mut gog = fixture(
            "launcher:gog:1207664643",
            "The Witcher 3: Wild Hunt",
            ItemSource::Launcher,
            Some("d:\\games\\witcher3"),
        );
        gog.kind = ItemKind::Game;
        gog.publisher = Some("GOG".to_string());
        gog.uninstall_string = None;

        let merged = append_extra_items(vec![reg], vec![gog]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].kind, ItemKind::Game);
        assert_eq!(merged[0].source, ItemSource::Launcher);
        assert_eq!(merged[0].publisher.as_deref(), Some("CD PROJEKT RED"));
        assert_eq!(
            merged[0].uninstall_string.as_deref(),
            Some("\"D:\\Games\\Witcher3\\unins000.exe\"")
        );
    }
}
