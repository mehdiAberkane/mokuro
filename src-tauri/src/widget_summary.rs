//! Résumé du dernier scan pour le widget macOS (MOK-64).
//!
//! Écrit dans `$APPLOCALDATA/widget/summary.json`, c'est-à-dire
//! `~/Library/Application Support/com.mokuro.app/widget/` sur macOS : le seul dossier que
//! l'extension WidgetKit, isolée par le bac à sable, a le droit de lire (`macos-widget/`).
//! Aucun chemin d'installation n'y figure ; en mode confidentialité, aucun nom non plus.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::history::HistorySnapshot;
use crate::models::ItemKind;

pub const WIDGET_DIR_NAME: &str = "widget";
pub const WIDGET_SUMMARY_FILE: &str = "summary.json";
/// Lue par le widget : à incrémenter si le format change de façon incompatible.
pub const WIDGET_SCHEMA_VERSION: u32 = 1;
const LARGEST_COUNT: usize = 5;
const MAX_NAME_CHARS: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LargestItem {
    pub name: String,
    pub size_bytes: u64,
    /// `"program"` ou `"game"`.
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetSummary {
    pub schema_version: u32,
    pub scanned_at_ms: u64,
    pub item_count: usize,
    pub program_count: usize,
    pub game_count: usize,
    pub total_bytes: u64,
    pub games_bytes: u64,
    pub largest: Vec<LargestItem>,
    /// `None` tant qu'aucune vérification n'a été faite, ou sans gestionnaire de paquets.
    pub updates_available: Option<usize>,
}

impl WidgetSummary {
    pub fn from_history(
        snapshot: &HistorySnapshot,
        privacy_mode: bool,
        updates_available: Option<usize>,
    ) -> Self {
        let mut summary = Self {
            schema_version: WIDGET_SCHEMA_VERSION,
            scanned_at_ms: snapshot.scanned_at_ms,
            item_count: snapshot.items.len(),
            program_count: 0,
            game_count: 0,
            total_bytes: 0,
            games_bytes: 0,
            largest: Vec::new(),
            updates_available,
        };

        for item in &snapshot.items {
            let size = item.size_bytes.unwrap_or(0);
            summary.total_bytes = summary.total_bytes.saturating_add(size);
            match item.kind {
                ItemKind::Game => {
                    summary.game_count += 1;
                    summary.games_bytes = summary.games_bytes.saturating_add(size);
                }
                ItemKind::Program => summary.program_count += 1,
            }
        }

        if !privacy_mode {
            let mut sized: Vec<_> = snapshot
                .items
                .iter()
                .filter_map(|item| item.size_bytes.filter(|s| *s > 0).map(|s| (item, s)))
                .collect();
            sized.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.name.cmp(&b.0.name)));
            summary.largest = sized
                .into_iter()
                .take(LARGEST_COUNT)
                .map(|(item, size_bytes)| LargestItem {
                    name: clean_name(&item.name),
                    size_bytes,
                    kind: match item.kind {
                        ItemKind::Game => "game",
                        ItemKind::Program => "program",
                    }
                    .to_string(),
                })
                .collect();
        }

        summary
    }
}

/// Nom affichable sur une ligne : sans caractères de contrôle, tronqué.
fn clean_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.chars().count() <= MAX_NAME_CHARS {
        return trimmed.to_string();
    }
    let mut short: String = trimmed.chars().take(MAX_NAME_CHARS - 1).collect();
    short.push('…');
    short
}

pub fn read(dir: &Path) -> Option<WidgetSummary> {
    let bytes = fs::read(dir.join(WIDGET_SUMMARY_FILE)).ok()?;
    serde_json::from_slice::<WidgetSummary>(&bytes)
        .ok()
        .filter(|summary| summary.schema_version == WIDGET_SCHEMA_VERSION)
}

pub fn write(dir: &Path, summary: &WidgetSummary) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("Dossier du widget : {e}"))?;
    let path = dir.join(WIDGET_SUMMARY_FILE);
    let payload = serde_json::to_vec(summary).map_err(|e| format!("Résumé du widget : {e}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, payload).map_err(|e| format!("Écriture du résumé du widget : {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("Remplacement du résumé du widget : {e}")
    })
}

/// Écrit le résumé d'un scan terminé en gardant le dernier nombre de mises à jour connu.
pub fn record_scan(
    dir: &Path,
    snapshot: &HistorySnapshot,
    privacy_mode: bool,
) -> Result<(), String> {
    let updates = read(dir).and_then(|previous| previous.updates_available);
    write(
        dir,
        &WidgetSummary::from_history(snapshot, privacy_mode, updates),
    )
}

/// Met à jour le nombre de mises à jour disponibles ; sans résumé de scan, il n'y a rien à afficher.
pub fn record_updates_available(dir: &Path, count: Option<usize>) -> Result<(), String> {
    let Some(mut summary) = read(dir) else {
        return Ok(());
    };
    if summary.updates_available == count {
        return Ok(());
    }
    summary.updates_available = count;
    write(dir, &summary)
}

/// Mode confidentialité activé : retire les noms du résumé déjà écrit.
pub fn hide_names(dir: &Path) -> Result<(), String> {
    match read(dir) {
        Some(mut summary) if !summary.largest.is_empty() => {
            summary.largest.clear();
            write(dir, &summary)
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::HistoryItem;
    use crate::models::{ItemSource, SizeSource};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn item(id: &str, name: &str, kind: ItemKind, size: Option<u64>) -> HistoryItem {
        HistoryItem {
            id: id.to_string(),
            name: name.to_string(),
            version: None,
            kind,
            source: ItemSource::MacApp,
            drive: Some("/".to_string()),
            size_bytes: size,
            size_source: SizeSource::DiskExact,
        }
    }

    fn snapshot() -> HistorySnapshot {
        HistorySnapshot {
            scanned_at_ms: 1_700_000_000_000,
            items: vec![
                item("a", "Petit", ItemKind::Program, Some(10)),
                item("b", "Jeu énorme", ItemKind::Game, Some(5_000)),
                item("c", "Sans taille", ItemKind::Program, None),
                item("d", "Moyen\napp", ItemKind::Program, Some(300)),
                item("e", "Autre jeu", ItemKind::Game, Some(1_000)),
                item("f", "Zéro", ItemKind::Program, Some(0)),
                item("g", "Encore", ItemKind::Program, Some(20)),
                item("h", "Dernier", ItemKind::Program, Some(15)),
            ],
        }
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("mokuro_widget_{tag}_{nanos}"))
    }

    #[test]
    fn summarises_counts_sizes_and_the_largest_items() {
        let summary = WidgetSummary::from_history(&snapshot(), false, Some(2));

        assert_eq!(summary.schema_version, WIDGET_SCHEMA_VERSION);
        assert_eq!(summary.item_count, 8);
        assert_eq!(summary.program_count, 6);
        assert_eq!(summary.game_count, 2);
        assert_eq!(summary.total_bytes, 6_345);
        assert_eq!(summary.games_bytes, 6_000);
        assert_eq!(summary.updates_available, Some(2));
        let names: Vec<_> = summary.largest.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(
            names,
            ["Jeu énorme", "Autre jeu", "Moyen app", "Encore", "Dernier"]
        );
        assert_eq!(summary.largest[0].kind, "game");
        assert_eq!(summary.largest[2].kind, "program");
    }

    #[test]
    fn privacy_mode_keeps_totals_but_no_names() {
        let summary = WidgetSummary::from_history(&snapshot(), true, None);
        assert!(summary.largest.is_empty());
        assert_eq!(summary.total_bytes, 6_345);
    }

    #[test]
    fn long_names_are_truncated() {
        let long = "x".repeat(200);
        let cleaned = clean_name(&long);
        assert_eq!(cleaned.chars().count(), MAX_NAME_CHARS);
        assert!(cleaned.ends_with('…'));
    }

    #[test]
    fn json_uses_the_camel_case_fields_the_widget_decodes() {
        let json =
            serde_json::to_value(WidgetSummary::from_history(&snapshot(), false, None)).unwrap();
        for key in [
            "schemaVersion",
            "scannedAtMs",
            "itemCount",
            "programCount",
            "gameCount",
            "totalBytes",
            "gamesBytes",
            "largest",
        ] {
            assert!(json.get(key).is_some(), "champ manquant : {key}");
        }
        assert!(json["largest"][0].get("sizeBytes").is_some());
    }

    #[test]
    fn a_new_scan_keeps_the_known_update_count_and_updates_change_it() {
        let dir = temp_dir("roundtrip");

        // Sans résumé de scan, le nombre de mises à jour n'est pas écrit.
        record_updates_available(&dir, Some(4)).unwrap();
        assert!(read(&dir).is_none());

        record_scan(&dir, &snapshot(), false).unwrap();
        assert_eq!(read(&dir).unwrap().updates_available, None);

        record_updates_available(&dir, Some(4)).unwrap();
        record_scan(&dir, &snapshot(), false).unwrap();
        let summary = read(&dir).unwrap();
        assert_eq!(summary.updates_available, Some(4));
        assert_eq!(summary.item_count, 8);
        assert!(!dir.join("summary.json.tmp").exists());

        hide_names(&dir).unwrap();
        let hidden = read(&dir).unwrap();
        assert!(hidden.largest.is_empty());
        assert_eq!(hidden.updates_available, Some(4));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ignores_a_summary_of_another_schema_version() {
        let dir = temp_dir("schema");
        let mut summary = WidgetSummary::from_history(&snapshot(), false, None);
        summary.schema_version = WIDGET_SCHEMA_VERSION + 1;
        write(&dir, &summary).unwrap();
        assert!(read(&dir).is_none());
        fs::remove_dir_all(&dir).unwrap();
    }
}
