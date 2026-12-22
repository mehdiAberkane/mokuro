//! Index du cache d'icônes : décide ce qu'il faut (ré)extraire, purge et plafonne le dossier.
//!
//! - un seul fichier JSON, lu une fois par scan, rangé hors de `icon-cache/` pour rester
//!   inaccessible au WebView (`assetProtocol.scope`) ;
//! - les échecs y sont notés aussi : un élément sans icône n'est retenté qu'après quelques jours ;
//! - un nom de fichier dépend de la source et de sa date : une icône renouvelée change d'adresse,
//!   le WebView ne peut donc pas resservir l'ancienne.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::fs_guard::should_skip_entry_metadata;
use crate::icons::{ExtractedIcon, IconTarget, icon_cache_stem};
use crate::models::InstalledItem;

/// 2 sur macOS : oublie les échecs notés avant la prise en charge des `.app` (MOK-53), qui
/// retarderaient sinon leurs icônes de plusieurs jours.
const INDEX_SCHEMA_VERSION: u32 = if cfg!(target_os = "macos") { 2 } else { 1 };
/// Délai avant de retenter un élément dont aucune icône n'a pu être extraite.
const FAILURE_RETRY_MS: u64 = 3 * 24 * 60 * 60 * 1000;
/// Taille maximale du dossier `icon-cache`.
pub const MAX_ICON_CACHE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IconIndexEntry {
    /// Empreinte de ce qui détermine l'icône (version, `DisplayIcon`, dossier, AppID Steam).
    inputs: String,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    source_mtime_ms: Option<u64>,
    /// Nom du fichier dans `icon-cache/`, sans chemin.
    #[serde(default)]
    file: Option<String>,
    /// Date du dernier échec d'extraction.
    #[serde(default)]
    failed_at_ms: Option<u64>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IconIndex {
    schema_version: u32,
    #[serde(default)]
    entries: HashMap<String, IconIndexEntry>,
}

/// Index et contenu du dossier `icon-cache`, lus une fois.
pub struct IconCache {
    dir: PathBuf,
    index_path: PathBuf,
    entries: HashMap<String, IconIndexEntry>,
    files: HashMap<String, u64>,
}

/// Reconnaît les fichiers écrits par Mokuro (`<16 hex>….<ext>`), seuls candidats à la purge.
fn is_cache_file_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() > 17
        && bytes[..16].iter().all(u8::is_ascii_hexdigit)
        && matches!(bytes[16], b'.' | b'-')
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

fn list_cache_files(dir: &Path) -> HashMap<String, u64> {
    let Ok(entries) = fs::read_dir(dir) else {
        return HashMap::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_string();
            let meta = entry.metadata().ok()?;
            (is_cache_file_name(&name) && meta.is_file() && !should_skip_entry_metadata(&meta))
                .then_some((name, meta.len()))
        })
        .collect()
}

pub fn file_mtime_ms(path: &Path) -> Option<u64> {
    let modified = fs::symlink_metadata(path).ok()?.modified().ok()?;
    u64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

fn target_inputs(target: &IconTarget) -> String {
    icon_cache_stem(&format!(
        "{:?}",
        (
            &target.version,
            &target.display_icon,
            &target.install_location,
            target.steam_app_id,
        )
    ))
}

impl IconCache {
    pub fn load(dir: &Path, index_path: &Path) -> Self {
        let entries = fs::read(index_path)
            .ok()
            .and_then(|content| serde_json::from_slice::<IconIndex>(&content).ok())
            .filter(|index| index.schema_version == INDEX_SCHEMA_VERSION)
            .map(|index| index.entries)
            .unwrap_or_default();

        Self {
            dir: dir.to_path_buf(),
            index_path: index_path.to_path_buf(),
            entries,
            files: list_cache_files(dir),
        }
    }

    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    pub fn total_bytes(&self) -> u64 {
        self.files.values().sum()
    }

    /// Chemin de l'icône en cache. Le nom lu dans l'index n'est accepté que s'il désigne un
    /// fichier réellement listé dans le dossier : il ne peut pas en sortir.
    pub fn cached_path(&self, item_id: &str) -> Option<String> {
        let file = self.entries.get(&icon_cache_stem(item_id))?.file.as_ref()?;
        if self.files.get(file).is_none_or(|len| *len == 0) {
            return None;
        }
        self.dir.join(file).to_str().map(ToString::to_string)
    }

    /// L'index fait autorité : une icône absente efface un chemin périmé venu de l'inventaire.
    pub fn apply_to(&self, items: &mut [InstalledItem]) {
        for item in items {
            item.icon_cache_path = self.cached_path(&item.id);
        }
    }

    /// Vrai si l'icône est inconnue, périmée, ou si un échec est assez ancien pour être retenté.
    pub fn needs_extraction(&self, target: &IconTarget, now_ms: u64) -> bool {
        let Some(entry) = self.entries.get(&icon_cache_stem(&target.id)) else {
            return true;
        };
        if entry.inputs != target_inputs(target) {
            return true;
        }
        if let Some(failed_at) = entry.failed_at_ms {
            // Une date dans le futur (horloge corrigée) ne doit pas bloquer les tentatives.
            return failed_at > now_ms || now_ms - failed_at >= FAILURE_RETRY_MS;
        }
        if self.cached_path(&target.id).is_none() {
            return true;
        }
        // Source disparue (disque externe débranché…) : on garde l'icône déjà extraite.
        entry
            .source
            .as_deref()
            .and_then(|source| file_mtime_ms(Path::new(source)))
            .is_some_and(|mtime| Some(mtime) != entry.source_mtime_ms)
    }

    /// Enregistre le résultat d'une extraction. Après un échec, l'ancienne icône reste affichée.
    pub fn record(&mut self, target: &IconTarget, extracted: Option<&ExtractedIcon>, now_ms: u64) {
        let entry = self.entries.entry(icon_cache_stem(&target.id)).or_default();
        entry.inputs = target_inputs(target);
        match extracted {
            Some(icon) => {
                entry.source = icon.source.to_str().map(ToString::to_string);
                entry.source_mtime_ms = icon.source_mtime_ms;
                entry.file = Some(icon.file_name.clone());
                entry.failed_at_ms = None;
                self.files.insert(icon.file_name.clone(), icon.bytes);
            }
            None => entry.failed_at_ms = Some(now_ms),
        }
    }

    /// Fin d'un scan complet : oublie les éléments disparus, supprime les fichiers qui ne servent
    /// plus, puis ramène le dossier sous `max_bytes` en retirant d'abord les plus gros.
    /// Un inventaire vide trahit plutôt un scan raté : rien n'est alors supprimé.
    pub fn cleanup(&mut self, live_ids: &[String], max_bytes: u64, now_ms: u64) {
        if live_ids.is_empty() {
            return;
        }

        let live: HashSet<String> = live_ids.iter().map(|id| icon_cache_stem(id)).collect();
        self.entries.retain(|stem, _| live.contains(stem));

        let used: HashSet<String> = self
            .entries
            .values()
            .filter_map(|entry| entry.file.clone())
            .collect();
        let unused: Vec<String> = self
            .files
            .keys()
            .filter(|name| !used.contains(*name))
            .cloned()
            .collect();
        for name in unused {
            self.remove_file(&name);
        }

        let mut total = self.total_bytes();
        if total > max_bytes {
            let mut by_size: Vec<(u64, String)> = self
                .files
                .iter()
                .map(|(name, len)| (*len, name.clone()))
                .collect();
            by_size.sort_unstable_by(|a, b| b.cmp(a));
            for (len, name) in by_size {
                if total <= max_bytes {
                    break;
                }
                if !self.remove_file(&name) {
                    continue;
                }
                total -= len;
                // Noté comme un échec, sinon le prochain scan l'extrairait de nouveau.
                for entry in self.entries.values_mut() {
                    if entry.file.as_deref() == Some(&name) {
                        entry.file = None;
                        entry.failed_at_ms = Some(now_ms);
                    }
                }
            }
        }
    }

    fn remove_file(&mut self, name: &str) -> bool {
        let removed = fs::remove_file(self.dir.join(name)).is_ok();
        if removed {
            self.files.remove(name);
        }
        removed
    }

    pub fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.index_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Dossier de l'index : {e}"))?;
        }
        let index = IconIndex {
            schema_version: INDEX_SCHEMA_VERSION,
            entries: self.entries.clone(),
        };
        let payload = serde_json::to_vec(&index).map_err(|e| format!("Index d'icônes : {e}"))?;
        let tmp = self.index_path.with_extension("json.tmp");
        fs::write(&tmp, payload).map_err(|e| format!("Écriture de l'index d'icônes : {e}"))?;
        fs::rename(&tmp, &self.index_path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("Remplacement de l'index d'icônes : {e}")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons::extract_icon_for_target;
    use std::time::{Duration, SystemTime};

    const NOW: u64 = 1_800_000_000_000;

    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!("mokuro_icon_cache_{name}_{nanos}"));
            fs::create_dir_all(root.join("Steam/appcache/librarycache")).unwrap();
            Self { root }
        }

        fn load(&self) -> IconCache {
            IconCache::load(&self.root.join("icon-cache"), &self.root.join("index.json"))
        }

        fn steam_icon(&self, app_id: u32) -> PathBuf {
            self.root
                .join("Steam/appcache/librarycache")
                .join(format!("{app_id}_icon.jpg"))
        }

        /// Un scan : extrait ce qui doit l'être et rend le nombre d'extractions tentées.
        fn scan(&self, targets: &[IconTarget], now_ms: u64) -> usize {
            let mut cache = self.load();
            let mut attempts = 0;
            for target in targets {
                if cache.needs_extraction(target, now_ms) {
                    attempts += 1;
                    let icon = extract_icon_for_target(
                        target,
                        &self.root.join("icon-cache"),
                        &[self.root.join("Steam")],
                    );
                    cache.record(target, icon.as_ref(), now_ms);
                }
            }
            let ids: Vec<String> = targets.iter().map(|t| t.id.clone()).collect();
            cache.cleanup(&ids, MAX_ICON_CACHE_BYTES, now_ms);
            cache.save().unwrap();
            attempts
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn steam_target(app_id: u32) -> IconTarget {
        IconTarget {
            id: format!("steam:{app_id}"),
            name: format!("Game {app_id}"),
            version: Some("1.0".to_string()),
            steam_app_id: Some(app_id),
            display_icon: None,
            install_location: None,
            known_path: None,
        }
    }

    fn write_jpeg(path: &Path, width: u32, height: u32) {
        image::RgbImage::from_fn(width, height, |x, y| image::Rgb([x as u8, y as u8, 90]))
            .save_with_format(path, image::ImageFormat::Jpeg)
            .unwrap();
    }

    #[test]
    fn second_scan_attempts_nothing_for_unchanged_items_even_after_failures() {
        let fx = Fixture::new("second_scan");
        write_jpeg(&fx.steam_icon(10), 32, 32);
        let targets = [steam_target(10), steam_target(11)];

        assert_eq!(fx.scan(&targets, NOW), 2);
        assert!(fx.load().cached_path("steam:10").is_some());
        assert!(fx.load().cached_path("steam:11").is_none());
        assert_eq!(fx.scan(&targets, NOW + 1_000), 0);

        // L'échec est retenté après expiration, ou si l'application change de version.
        assert_eq!(fx.scan(&targets, NOW + FAILURE_RETRY_MS), 1);
        let mut updated = targets.clone();
        updated[1].version = Some("2.0".to_string());
        assert_eq!(fx.scan(&updated, NOW + FAILURE_RETRY_MS + 1), 1);
    }

    #[test]
    fn changed_source_gets_a_new_file_and_missing_source_keeps_the_icon() {
        let fx = Fixture::new("invalidate");
        let source = fx.steam_icon(20);
        write_jpeg(&source, 32, 32);
        let targets = [steam_target(20)];
        fx.scan(&targets, NOW);
        let first = fx.load().cached_path("steam:20").unwrap();

        write_jpeg(&source, 48, 48);
        fs::File::options()
            .write(true)
            .open(&source)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(60))
            .unwrap();
        assert_eq!(fx.scan(&targets, NOW + 1), 1);
        let second = fx.load().cached_path("steam:20").unwrap();
        assert_ne!(first, second);
        assert!(!Path::new(&first).exists());

        fs::remove_file(&source).unwrap();
        assert_eq!(fx.scan(&targets, NOW + 2), 0);
        assert_eq!(fx.load().cached_path("steam:20"), Some(second));
    }

    #[test]
    fn cleanup_removes_orphans_but_never_foreign_files() {
        let fx = Fixture::new("orphans");
        write_jpeg(&fx.steam_icon(30), 32, 32);
        write_jpeg(&fx.steam_icon(31), 32, 32);
        fx.scan(&[steam_target(30), steam_target(31)], NOW);

        let dir = fx.root.join("icon-cache");
        // Ancien format, sans index : remplacé puis purgé.
        let legacy = dir.join(format!("{}.jpg", icon_cache_stem("steam:30")));
        fs::write(&legacy, vec![1u8; 5_000]).unwrap();
        let foreign = dir.join("notes.txt");
        fs::write(&foreign, b"garder").unwrap();

        let removed = fx.load().cached_path("steam:31").unwrap();
        fx.scan(&[steam_target(30)], NOW + 1);

        assert!(!Path::new(&removed).exists());
        assert!(!legacy.exists());
        assert!(foreign.exists());
        assert!(fx.load().cached_path("steam:30").is_some());

        // Scan vide : on ne vide pas le cache.
        fx.scan(&[], NOW + 2);
        assert!(fx.load().cached_path("steam:30").is_some());
    }

    #[test]
    fn size_cap_drops_the_largest_icons_without_retrying_them() {
        let fx = Fixture::new("cap");
        write_jpeg(&fx.steam_icon(40), 16, 16);
        write_jpeg(&fx.steam_icon(41), 90, 90);
        let targets = [steam_target(40), steam_target(41)];
        fx.scan(&targets, NOW);

        let mut cache = fx.load();
        let total = cache.total_bytes();
        let ids = ["steam:40".to_string(), "steam:41".to_string()];
        cache.cleanup(&ids, total - 1, NOW + 1);
        cache.save().unwrap();

        assert_eq!(cache.file_count(), 1);
        assert!(cache.total_bytes() < total);
        assert!(fx.load().cached_path("steam:40").is_some());
        assert!(fx.load().cached_path("steam:41").is_none());
        assert_eq!(fx.scan(&targets, NOW + 2), 0);
    }

    #[test]
    fn tampered_index_cannot_point_outside_the_cache_dir() {
        let fx = Fixture::new("tampered");
        fs::write(fx.root.join("secret.png"), b"x").unwrap();
        let stem = icon_cache_stem("steam:50");
        let index = serde_json::json!({
            "schemaVersion": INDEX_SCHEMA_VERSION,
            "entries": { stem: { "inputs": "", "file": "../secret.png" } }
        });
        fs::write(fx.root.join("index.json"), index.to_string()).unwrap();
        assert_eq!(fx.load().cached_path("steam:50"), None);

        fs::write(fx.root.join("index.json"), b"{ illisible").unwrap();
        assert!(fx.load().needs_extraction(&steam_target(50), NOW));
    }
}
