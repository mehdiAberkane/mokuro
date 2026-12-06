use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::models::{InstalledItem, InventorySnapshot, SizeSource};

pub const CACHE_SCHEMA_VERSION: u32 = 1;
/// Durée de validité d'une mesure disque en cache (24 heures).
pub const DIR_SIZE_TTL_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CachedDirSize {
    pub size_bytes: u64,
    pub dir_mtime_secs: u64,
    pub measured_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InventoryCache {
    pub schema_version: u32,
    pub snapshot: Option<InventorySnapshot>,
    #[serde(default)]
    pub dir_sizes: HashMap<String, CachedDirSize>,
}

impl Default for InventoryCache {
    fn default() -> Self {
        Self::new()
    }
}

impl InventoryCache {
    pub fn new() -> Self {
        Self {
            schema_version: CACHE_SCHEMA_VERSION,
            snapshot: None,
            dir_sizes: HashMap::new(),
        }
    }

    pub fn load_from_path(path: &Path) -> Self {
        let Ok(content) = fs::read_to_string(path) else {
            return Self::new();
        };

        match serde_json::from_str::<Self>(&content) {
            Ok(cache) if cache.schema_version == CACHE_SCHEMA_VERSION => cache,
            _ => Self::new(),
        }
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Impossible de créer le dossier cache : {e}"))?;
        }

        let payload = serde_json::to_vec(self)
            .map_err(|e| format!("Impossible de sérialiser le cache : {e}"))?;

        let tmp_path = path.with_extension("json.tmp");
        fs::write(&tmp_path, &payload)
            .map_err(|e| format!("Impossible d'écrire le fichier temporaire de cache : {e}"))?;

        if fs::rename(&tmp_path, path).is_err() {
            // Sur Windows, rename peut échouer si la cible existe : fallback sécurisé
            fs::copy(&tmp_path, path)
                .map_err(|e| format!("Impossible de mettre à jour le cache : {e}"))?;
            let _ = fs::remove_file(&tmp_path);
        }

        Ok(())
    }

    /// Retourne la taille en cache d'un dossier si elle n'est ni expirée ni invalidée par `mtime`.
    pub fn get_fresh_dir_size(&self, dir_path: &str, now_ms: u64) -> Option<u64> {
        let key = dir_path.to_ascii_lowercase();
        let entry = self.dir_sizes.get(&key)?;
        if now_ms.saturating_sub(entry.measured_at_ms) > DIR_SIZE_TTL_MS {
            return None;
        }
        let current_mtime = dir_mtime_secs(Path::new(dir_path))?;
        if current_mtime != entry.dir_mtime_secs {
            return None;
        }
        Some(entry.size_bytes)
    }

    /// Enregistre une taille mesurée sur disque dans le cache.
    pub fn record_dir_size(&mut self, dir_path: &str, size_bytes: u64, now_ms: u64) {
        let mtime = dir_mtime_secs(Path::new(dir_path)).unwrap_or(0);
        self.dir_sizes.insert(
            dir_path.to_ascii_lowercase(),
            CachedDirSize {
                size_bytes,
                dir_mtime_secs: mtime,
                measured_at_ms: now_ms,
            },
        );
    }

    /// Applique immédiatement les tailles disque fraîches connues dans le cache sur les items.
    pub fn apply_cached_sizes(&self, items: &mut [InstalledItem], now_ms: u64) {
        for item in items.iter_mut() {
            if item.size_source == SizeSource::SteamManifest {
                continue;
            }
            if let Some(loc) = item.install_location.as_deref()
                && let Some(cached_bytes) = self.get_fresh_dir_size(loc, now_ms)
            {
                item.size_bytes = Some(cached_bytes);
                item.size_source = SizeSource::DiskExact;
            }
        }
    }
}

/// Retourne le timestamp `modified()` (en secondes Unix) d'un répertoire.
pub fn dir_mtime_secs(path: &Path) -> Option<u64> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    modified
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ItemKind, ItemSource};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(prefix: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mokuro_{prefix}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn saves_and_reloads_cache_atomically() {
        let temp = unique_temp_dir("cache_roundtrip");
        let cache_file = temp.join("inventory-cache.json");

        let mut cache = InventoryCache::new();
        let now_ms = 1_700_000_000_000;
        cache.record_dir_size(temp.to_str().unwrap(), 42_000, now_ms);
        cache.snapshot = Some(InventorySnapshot {
            items: vec![InstalledItem {
                id: "reg:hklm64:TestApp".to_string(),
                name: "TestApp".to_string(),
                kind: ItemKind::Program,
                source: ItemSource::RegistryHklm64,
                publisher: Some("Mokuro Tests".to_string()),
                version: Some("1.0.0".to_string()),
                install_location: Some(temp.to_str().unwrap().to_string()),
                drive: Some("C:".to_string()),
                size_bytes: None,
                size_source: SizeSource::Unknown,
                install_date: None,
                last_used_at: None,
                uninstall_string: None,
                display_icon: None,
                icon_cache_path: None,
                steam_app_id: None,
                startup_impact: Default::default(),
                startup_entries: Vec::new(),
            }],
            drives: Vec::new(),
            scanned_at_ms: now_ms,
            scan_duration_ms: 15,
        });

        cache.save_to_path(&cache_file).expect("save cache");

        let loaded = InventoryCache::load_from_path(&cache_file);
        assert_eq!(loaded.schema_version, CACHE_SCHEMA_VERSION);
        assert_eq!(
            loaded.get_fresh_dir_size(temp.to_str().unwrap(), now_ms + 1_000),
            Some(42_000)
        );
        // Expiré au-delà du TTL
        assert_eq!(
            loaded.get_fresh_dir_size(temp.to_str().unwrap(), now_ms + DIR_SIZE_TTL_MS + 1),
            None
        );

        let mut items = loaded.snapshot.clone().unwrap().items;
        loaded.apply_cached_sizes(&mut items, now_ms + 1_000);
        assert_eq!(items[0].size_bytes, Some(42_000));
        assert_eq!(items[0].size_source, SizeSource::DiskExact);

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn falls_back_to_empty_cache_on_corrupt_json() {
        let temp = unique_temp_dir("cache_corrupt");
        let cache_file = temp.join("inventory-cache.json");
        fs::write(&cache_file, "{not-valid-json").unwrap();

        let loaded = InventoryCache::load_from_path(&cache_file);
        assert_eq!(loaded.schema_version, CACHE_SCHEMA_VERSION);
        assert!(loaded.snapshot.is_none());
        assert!(loaded.dir_sizes.is_empty());

        let _ = fs::remove_dir_all(&temp);
    }
}
