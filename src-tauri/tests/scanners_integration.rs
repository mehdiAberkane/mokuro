use std::fs;
use std::path::PathBuf;

use mokuro_lib::models::{InstalledItem, ItemKind, ItemSource, SizeSource};
use mokuro_lib::scanners::registry::{
    RawRegistryEntry, deduplicate_registry_items, parse_registry_entry,
};
use mokuro_lib::scanners::steam::{parse_library_folders_vdf, scan_steam_from_roots};
use mokuro_lib::scanners::{InventoryProvider, scan_with_providers};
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
