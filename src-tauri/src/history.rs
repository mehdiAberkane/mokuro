//! Historique des scans : un instantané compact de l'inventaire par scan complet.
//!
//! Le fichier reste dans le dossier de données local de l'application : il contient
//! l'inventaire réel de la machine (noms, versions, tailles), mais aucun chemin.
//! On garde les derniers scans tels quels, puis un seul par jour, dans une limite fixe.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::models::{InstalledItem, InventorySnapshot, ItemKind, ItemSource, SizeSource};

const HISTORY_SCHEMA_VERSION: u32 = 1;
/// Scans gardés tels quels, quel que soit leur jour.
const KEEP_RECENT: usize = 10;
/// Nombre total d'instantanés gardés (les plus anciens partent en premier).
pub const MAX_SNAPSHOTS: usize = 60;
const MS_PER_DAY: u64 = 24 * 60 * 60 * 1000;

static HISTORY_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryItem {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub kind: ItemKind,
    pub source: ItemSource,
    pub drive: Option<String>,
    pub size_bytes: Option<u64>,
    pub size_source: SizeSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistorySnapshot {
    pub scanned_at_ms: u64,
    pub items: Vec<HistoryItem>,
}

/// Résumé d'un instantané, pour la courbe d'évolution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistorySummary {
    pub scanned_at_ms: u64,
    pub item_count: usize,
    pub total_bytes: u64,
    /// Lecteur (`"?"` si inconnu) → octets.
    pub bytes_by_drive: BTreeMap<String, u64>,
    pub games_bytes: u64,
    pub programs_bytes: u64,
    pub store_bytes: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryFile {
    schema_version: u32,
    #[serde(default)]
    snapshots: Vec<HistorySnapshot>,
}

impl HistorySnapshot {
    pub fn from_inventory(snapshot: &InventorySnapshot) -> Self {
        Self {
            scanned_at_ms: snapshot.scanned_at_ms,
            items: snapshot.items.iter().map(HistoryItem::from).collect(),
        }
    }

    pub fn summary(&self) -> HistorySummary {
        let mut summary = HistorySummary {
            scanned_at_ms: self.scanned_at_ms,
            item_count: self.items.len(),
            total_bytes: 0,
            bytes_by_drive: BTreeMap::new(),
            games_bytes: 0,
            programs_bytes: 0,
            store_bytes: 0,
        };
        for item in &self.items {
            let size = item.size_bytes.unwrap_or(0);
            summary.total_bytes += size;
            *summary
                .bytes_by_drive
                .entry(item.drive.clone().unwrap_or_else(|| "?".to_string()))
                .or_default() += size;
            if item.kind == ItemKind::Game {
                summary.games_bytes += size;
            } else if item.source == ItemSource::MsStore {
                summary.store_bytes += size;
            } else {
                summary.programs_bytes += size;
            }
        }
        summary
    }
}

impl From<&InstalledItem> for HistoryItem {
    fn from(item: &InstalledItem) -> Self {
        Self {
            id: item.id.clone(),
            name: item.name.clone(),
            version: item.version.clone(),
            kind: item.kind,
            source: item.source,
            drive: item.drive.clone(),
            size_bytes: item.size_bytes,
            size_source: item.size_source,
        }
    }
}

fn load(path: &Path) -> Vec<HistorySnapshot> {
    fs::read(path)
        .ok()
        .and_then(|content| serde_json::from_slice::<HistoryFile>(&content).ok())
        .filter(|file| file.schema_version == HISTORY_SCHEMA_VERSION)
        .map(|file| file.snapshots)
        .unwrap_or_default()
}

fn save(path: &Path, snapshots: Vec<HistorySnapshot>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Dossier de l'historique : {e}"))?;
    }
    let file = HistoryFile {
        schema_version: HISTORY_SCHEMA_VERSION,
        snapshots,
    };
    let payload = serde_json::to_vec(&file).map_err(|e| format!("Historique : {e}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, payload).map_err(|e| format!("Écriture de l'historique : {e}"))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("Remplacement de l'historique : {e}")
    })
}

/// Garde les `KEEP_RECENT` derniers, puis le plus récent de chaque jour, au plus `MAX_SNAPSHOTS`.
/// Les instantanés sont triés du plus ancien au plus récent.
fn prune(snapshots: &mut Vec<HistorySnapshot>) {
    snapshots.sort_by_key(|snapshot| snapshot.scanned_at_ms);
    snapshots.dedup_by_key(|snapshot| snapshot.scanned_at_ms);

    let recent_start = snapshots.len().saturating_sub(KEEP_RECENT);
    let mut seen_days = HashSet::new();
    let mut kept: Vec<HistorySnapshot> = Vec::with_capacity(snapshots.len());
    for (index, snapshot) in std::mem::take(snapshots).into_iter().enumerate().rev() {
        let day = snapshot.scanned_at_ms / MS_PER_DAY;
        if index >= recent_start || seen_days.insert(day) {
            seen_days.insert(day);
            kept.push(snapshot);
        }
    }
    kept.truncate(MAX_SNAPSHOTS);
    kept.reverse();
    *snapshots = kept;
}

/// Ajoute un instantané (en remplace un de même date) et applique la rétention.
pub fn record(path: &Path, snapshot: HistorySnapshot) -> Result<(), String> {
    let _guard = HISTORY_LOCK
        .lock()
        .map_err(|_| "Verrou de l'historique indisponible.".to_string())?;
    let mut snapshots = load(path);
    snapshots.retain(|existing| existing.scanned_at_ms != snapshot.scanned_at_ms);
    snapshots.push(snapshot);
    prune(&mut snapshots);
    save(path, snapshots)
}

/// Résumés de tous les instantanés, du plus ancien au plus récent.
pub fn summaries(path: &Path) -> Vec<HistorySummary> {
    load(path).iter().map(HistorySnapshot::summary).collect()
}

pub fn find(path: &Path, scanned_at_ms: u64) -> Option<HistorySnapshot> {
    load(path)
        .into_iter()
        .find(|snapshot| snapshot.scanned_at_ms == scanned_at_ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    const DAY: u64 = MS_PER_DAY;
    const T0: u64 = 1_800_000_000_000 - 1_800_000_000_000 % DAY;

    fn temp_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!("mokuro_history_{name}_{nanos}"))
            .join("scan-history.json")
    }

    fn item(id: &str, kind: ItemKind, source: ItemSource, drive: &str, size: u64) -> HistoryItem {
        HistoryItem {
            id: id.to_string(),
            name: id.to_string(),
            version: Some("1.0".to_string()),
            kind,
            source,
            drive: Some(drive.to_string()),
            size_bytes: Some(size),
            size_source: SizeSource::DiskExact,
        }
    }

    fn empty(at: u64) -> HistorySnapshot {
        HistorySnapshot {
            scanned_at_ms: at,
            items: Vec::new(),
        }
    }

    #[test]
    fn records_reads_back_and_replaces_the_same_scan() {
        let path = temp_path("record");
        let mut first = empty(T0);
        first
            .items
            .push(item("a", ItemKind::Program, ItemSource::Scoop, "C:", 10));
        record(&path, first.clone()).unwrap();
        record(&path, empty(T0 + 1)).unwrap();
        assert_eq!(find(&path, T0), Some(first));

        record(&path, empty(T0)).unwrap();
        assert_eq!(find(&path, T0), Some(empty(T0)));
        assert_eq!(summaries(&path).len(), 2);

        fs::write(&path, b"{ illisible").unwrap();
        assert!(summaries(&path).is_empty());
        record(&path, empty(T0 + 2)).unwrap();
        assert_eq!(summaries(&path).len(), 1);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn keeps_recent_scans_then_one_per_day_within_the_cap() {
        let mut snapshots: Vec<HistorySnapshot> = (0..100u64)
            .flat_map(|day| [empty(T0 + day * DAY + 1_000), empty(T0 + day * DAY + 5_000)])
            .collect();
        // Plusieurs scans le dernier jour : tous gardés tant qu'ils sont parmi les plus récents.
        snapshots.extend((0..5).map(|i| empty(T0 + 100 * DAY + i)));
        prune(&mut snapshots);

        assert_eq!(snapshots.len(), MAX_SNAPSHOTS);
        assert!(
            snapshots
                .windows(2)
                .all(|w| w[0].scanned_at_ms < w[1].scanned_at_ms)
        );
        let last = snapshots.last().unwrap().scanned_at_ms;
        assert_eq!(last, T0 + 100 * DAY + 4);
        // Avant les 10 récents : un seul instantané par jour, le plus tardif.
        let older = &snapshots[..MAX_SNAPSHOTS - KEEP_RECENT];
        let days: HashSet<u64> = older.iter().map(|s| s.scanned_at_ms / DAY).collect();
        assert_eq!(days.len(), older.len());
        assert!(older.iter().all(|s| s.scanned_at_ms % DAY == 5_000));
    }

    #[test]
    fn summary_splits_space_by_drive_and_category() {
        let mut snapshot = empty(T0);
        snapshot.items = vec![
            item("game", ItemKind::Game, ItemSource::Steam, "D:", 40),
            item("store", ItemKind::Program, ItemSource::MsStore, "C:", 5),
            item(
                "tool",
                ItemKind::Program,
                ItemSource::RegistryHklm64,
                "C:",
                7,
            ),
        ];
        let mut unknown = item("unknown", ItemKind::Program, ItemSource::Portable, "C:", 0);
        unknown.drive = None;
        unknown.size_bytes = None;
        snapshot.items.push(unknown);

        let summary = snapshot.summary();
        assert_eq!(summary.item_count, 4);
        assert_eq!(summary.total_bytes, 52);
        assert_eq!(
            summary.bytes_by_drive,
            BTreeMap::from([
                ("?".to_string(), 0),
                ("C:".to_string(), 12),
                ("D:".to_string(), 40)
            ])
        );
        assert_eq!(
            (
                summary.games_bytes,
                summary.programs_bytes,
                summary.store_bytes
            ),
            (40, 7, 5)
        );
    }
}
