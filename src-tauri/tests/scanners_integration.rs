use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use mokuro_lib::models::{InstalledItem, ItemKind, ItemSource, SizeSource};
use mokuro_lib::scanners::cli_managers::{
    scan_cargo_home, scan_chocolatey_lib_dir, scan_scoop_apps_dir,
};
use mokuro_lib::scanners::launchers::{
    RawGogGame, parse_gog_game_record, scan_epic_manifests_dir, scan_xbox_games_dir,
};
use mokuro_lib::scanners::ms_store::{RawAppxPackage, parse_appx_package};
use mokuro_lib::scanners::portable::scan_portable_root;
use mokuro_lib::scanners::registry::{
    RawRegistryEntry, deduplicate_registry_items, parse_registry_entry,
};
use mokuro_lib::scanners::steam::{parse_library_folders_vdf, scan_steam_from_roots};
use mokuro_lib::scanners::{InventoryProvider, append_extra_items, scan_with_providers};
use serde::Deserialize;

#[derive(Deserialize)]
struct RegistryFixtureRecord {
    subkey: String,
    source: ItemSource,
    entry: RawRegistryEntry,
}

struct FixtureRegistryProvider {
    fixture_path: PathBuf,
}

impl InventoryProvider for FixtureRegistryProvider {
    fn provider_name(&self) -> &'static str {
        "fixture_registry"
    }

    fn scan(&self) -> Vec<InstalledItem> {
        let content = fs::read_to_string(&self.fixture_path).expect("read registry fixture");
        let records: Vec<RegistryFixtureRecord> =
            serde_json::from_str(&content).expect("parse registry fixture JSON");

        let parsed = records
            .into_iter()
            .filter_map(|rec| parse_registry_entry(&rec.subkey, rec.source, rec.entry))
            .collect();

        deduplicate_registry_items(parsed)
    }
}

struct FixtureSteamProvider {
    steam_root: PathBuf,
}

impl InventoryProvider for FixtureSteamProvider {
    fn provider_name(&self) -> &'static str {
        "fixture_steam"
    }

    fn scan(&self) -> Vec<InstalledItem> {
        scan_steam_from_roots(std::slice::from_ref(&self.steam_root))
    }
}

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

#[test]
fn parses_synthetic_vdf_with_escaped_paths() {
    let vdf_path = fixtures_dir()
        .join("steam")
        .join("steamapps")
        .join("libraryfolders.vdf");
    let content = fs::read_to_string(vdf_path).expect("read libraryfolders.vdf");

    let folders = parse_library_folders_vdf(&content);
    assert_eq!(
        folders,
        vec![
            "Z:\\SyntheticPrimarySteam".to_string(),
            "Z:\\SyntheticSecondarySteam".to_string()
        ]
    );
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "DisplayIcon du Registre : découpe de chemins Windows"
)]
fn orchestrates_registry_and_steam_providers_with_deduplication_and_filtering() {
    let registry_provider = FixtureRegistryProvider {
        fixture_path: fixtures_dir().join("registry_entries.json"),
    };
    let steam_provider = FixtureSteamProvider {
        steam_root: fixtures_dir().join("steam"),
    };

    assert_eq!(registry_provider.provider_name(), "fixture_registry");
    assert_eq!(steam_provider.provider_name(), "fixture_steam");

    let items = scan_with_providers(&registry_provider, &steam_provider);

    // 2 logiciels (Synth Code Editor dédupliqué 32/64 + Pixel Archiver inféré depuis DisplayIcon)
    // + 2 jeux Steam (Nebula Drift dédupliqué Registre/Steam + Star "Forge" Chronicles)
    // Exclus : Internal Telemetry Driver (SystemComponent=1), Security Update, Steamworks Redist (228980)
    assert_eq!(items.len(), 4);

    let synth = items
        .iter()
        .find(|i| i.name == "Synth Code Editor")
        .expect("Synth Code Editor present");
    assert_eq!(synth.kind, ItemKind::Program);
    assert_eq!(synth.source, ItemSource::RegistryHklm64);
    assert_eq!(synth.publisher.as_deref(), Some("Acme DevTools"));
    assert_eq!(synth.install_date.as_deref(), Some("2026-06-12"));

    let archiver = items
        .iter()
        .find(|i| i.name == "Pixel Archiver")
        .expect("Pixel Archiver present");
    assert_eq!(
        archiver.install_location.as_deref(),
        Some("C:\\Users\\SyntheticUser\\AppData\\Local\\Programs\\PixelArchiver")
    );
    assert_eq!(archiver.drive.as_deref(), Some("C:"));

    let nebula = items
        .iter()
        .find(|i| i.steam_app_id == Some(900_100))
        .expect("Nebula Drift present once");
    assert_eq!(nebula.source, ItemSource::Steam);
    assert_eq!(nebula.kind, ItemKind::Game);
    assert_eq!(nebula.publisher.as_deref(), Some("Starlight Interactive"));
    assert_eq!(nebula.size_bytes, Some(48_318_382_080));
    assert_eq!(nebula.size_source, SizeSource::SteamManifest);
    assert_eq!(
        nebula.display_icon.as_deref(),
        Some("C:\\Program Files (x86)\\Steam\\steam\\games\\900100.ico")
    );
    assert_eq!(nebula.last_used_at.as_deref(), Some("2025-11-28"));

    let star_forge = items
        .iter()
        .find(|i| i.steam_app_id == Some(900_200))
        .expect("Star Forge present");
    assert_eq!(star_forge.name, "Star \"Forge\" Chronicles");
    assert_eq!(star_forge.last_used_at, None);
}

#[test]
fn scans_scoop_chocolatey_cargo_and_portable_dirs_hermetically() {
    let scoop_items = scan_scoop_apps_dir(&fixtures_dir().join("scoop").join("apps"));
    assert_eq!(scoop_items.len(), 1);
    assert_eq!(scoop_items[0].source, ItemSource::Scoop);
    assert_eq!(scoop_items[0].name, "synthgrep");
    assert_eq!(scoop_items[0].version.as_deref(), Some("14.1.1"));
    assert_eq!(scoop_items[0].publisher.as_deref(), Some("example.org"));

    let choco_items = scan_chocolatey_lib_dir(&fixtures_dir().join("chocolatey").join("lib"));
    assert_eq!(choco_items.len(), 1);
    assert_eq!(choco_items[0].source, ItemSource::Chocolatey);
    assert_eq!(choco_items[0].name, "Synth CLI Tool");
    assert_eq!(choco_items[0].version.as_deref(), Some("3.5.2"));
    assert_eq!(
        choco_items[0].publisher.as_deref(),
        Some("Synthetic Maintainers")
    );

    let cargo_items = scan_cargo_home(&fixtures_dir().join("cargo"));
    assert_eq!(cargo_items.len(), 1);
    assert_eq!(cargo_items[0].source, ItemSource::Cargo);
    assert_eq!(cargo_items[0].name, "synth-cargo-tool");
    assert_eq!(cargo_items[0].version.as_deref(), Some("0.9.4"));

    // Dossier portable synthétique créé en temp_dir (évite de commiter des faux .exe dans Git)
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let portable_root = std::env::temp_dir().join(format!("mokuro_portable_fixture_{nanos}"));
    let app_dir = portable_root.join("MiniViewer");
    fs::create_dir_all(&app_dir).unwrap();
    fs::write(app_dir.join("MiniViewer.exe"), vec![0u8; 2048]).unwrap();
    fs::write(app_dir.join("unins000.exe"), vec![0u8; 512]).unwrap();
    fs::write(portable_root.join("SoloTool.exe"), vec![0u8; 4096]).unwrap();

    let portable_items = scan_portable_root(&portable_root);
    assert_eq!(portable_items.len(), 2);

    let folder_app = portable_items
        .iter()
        .find(|i| i.name == "MiniViewer")
        .expect("MiniViewer folder portable app");
    assert_eq!(folder_app.source, ItemSource::Portable);
    assert!(
        folder_app
            .display_icon
            .as_deref()
            .unwrap_or_default()
            .ends_with("MiniViewer.exe")
    );

    let solo_app = portable_items
        .iter()
        .find(|i| i.name == "SoloTool")
        .expect("SoloTool standalone exe");
    assert_eq!(solo_app.size_bytes, Some(4096));
    assert_eq!(solo_app.size_source, SizeSource::DiskExact);

    let combined = append_extra_items(
        scoop_items,
        [choco_items, cargo_items, portable_items].concat(),
    );
    assert_eq!(combined.len(), 5);

    let _ = fs::remove_dir_all(&portable_root);
}

#[test]
fn scans_epic_gog_xbox_and_ms_store_hermetically_with_dedup() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("mokuro_mok9_integration_{nanos}"));
    let epic_dir = root.join("epic_manifests");
    let xbox_dir = root.join("XboxGames");
    let xbox_game_content = xbox_dir.join("HaloInfinite").join("Content");
    let store_app_dir = root.join("WindowsApps").join("Synth.QuickCalc");

    fs::create_dir_all(&epic_dir).unwrap();
    fs::create_dir_all(&xbox_game_content).unwrap();
    fs::create_dir_all(store_app_dir.join("Assets")).unwrap();

    // 1. Epic .item (1 jeu + 1 DLC ignoré)
    fs::write(
        epic_dir.join("game1.item"),
        r#"{
            "AppName": "OrionMain",
            "MainGameAppName": "OrionMain",
            "DisplayName": "Orion Odyssey",
            "InstallLocation": "Z:\\Epic\\OrionOdyssey",
            "InstallSize": 25000000000,
            "AppVersionString": "1.2.0",
            "LaunchExecutable": "Orion.exe",
            "bIsIncompleteInstall": false
        }"#,
    )
    .unwrap();
    fs::write(
        epic_dir.join("dlc1.item"),
        r#"{
            "AppName": "OrionSoundtrack",
            "MainGameAppName": "OrionMain",
            "DisplayName": "Orion Soundtrack",
            "InstallLocation": "Z:\\Epic\\OrionOdyssey"
        }"#,
    )
    .unwrap();

    let epic_items = scan_epic_manifests_dir(&epic_dir, false);
    assert_eq!(epic_items.len(), 1);
    assert_eq!(epic_items[0].name, "Orion Odyssey");
    assert_eq!(epic_items[0].size_bytes, Some(25_000_000_000));

    // 2. GOG Galaxy
    let gog_item = parse_gog_game_record(
        RawGogGame {
            game_id: "998877".to_string(),
            game_name: Some("Cyber Synth GOG".to_string()),
            path: Some("Z:\\GOG\\CyberSynth".to_string()),
            version: Some("2.1".to_string()),
            exe: Some("Z:\\GOG\\CyberSynth\\game.exe".to_string()),
            uninstall_command: None,
            depends_on: None,
        },
        false,
    )
    .expect("gog game");

    // 3. Xbox / Game Pass
    fs::write(
        xbox_game_content.join("MicrosoftGame.config"),
        r#"<Game configVersion="1">
            <Identity Name="Microsoft.HaloInfinite" Version="6.10025.0.0" />
            <ShellVisuals DefaultDisplayName="Halo Infinite" PublisherDisplayName="Xbox Game Studios" />
        </Game>"#,
    )
    .unwrap();
    let xbox_items = scan_xbox_games_dir(&xbox_dir);
    assert_eq!(xbox_items.len(), 1);
    assert_eq!(xbox_items[0].name, "Halo Infinite");
    assert_eq!(xbox_items[0].kind, ItemKind::Game);

    // 4. Microsoft Store AppX/MSIX (1 app valide + 1 doublon d'emplacement Xbox)
    fs::write(
        store_app_dir.join("Assets").join("Logo.scale-100.png"),
        [0x89, b'P', b'N', b'G'],
    )
    .unwrap();
    fs::write(
        store_app_dir.join("AppxManifest.xml"),
        r#"<Package><Properties><DisplayName>Quick Calc</DisplayName><PublisherDisplayName>Synth Inc</PublisherDisplayName><Logo>Assets\Logo.png</Logo></Properties></Package>"#,
    )
    .unwrap();
    let store_app = parse_appx_package(RawAppxPackage {
        package_full_name: "Synth.QuickCalc_3.1.0.0_x64__xyz".to_string(),
        display_name: None,
        package_root_folder: Some(store_app_dir.to_string_lossy().to_string()),
    })
    .expect("ms store app");
    assert_eq!(store_app.source, ItemSource::MsStore);
    assert_eq!(store_app.name, "Quick Calc");

    // Doublon MS Store pointant vers le même dossier qu'un jeu Xbox -> dédupliqué
    let duplicate_xbox_store = parse_appx_package(RawAppxPackage {
        package_full_name: "Microsoft.HaloInfinite_6.10025.0.0_x64__8wekyb3d8bbwe".to_string(),
        display_name: Some("Halo Infinite".to_string()),
        package_root_folder: xbox_items[0].install_location.clone(),
    })
    .expect("duplicate store entry");

    let combined = append_extra_items(
        Vec::new(),
        [
            epic_items,
            vec![gog_item],
            xbox_items,
            vec![store_app, duplicate_xbox_store],
        ]
        .concat(),
    );
    // 4 éléments uniques (Orion Odyssey, Cyber Synth GOG, Halo Infinite, Quick Calc)
    assert_eq!(combined.len(), 4);

    let _ = fs::remove_dir_all(&root);
}
