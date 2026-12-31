use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::disk_size::MeasuredSize;
use crate::full_disk_access;
use crate::models::{InstalledItem, InventorySnapshot, SizeSource};

/// macOS : 2, tailles allouées et non plus logiques (MOK-54) ; 3, dossiers illisibles signalés
/// par une taille partielle (MOK-55).
pub const CACHE_SCHEMA_VERSION: u32 = if cfg!(target_os = "macos") { 3 } else { 1 };
/// Durée de validité maximale d'une mesure disque en cache (7 jours). Ce n'est qu'un filet :
/// une mesure est invalidée dès que l'empreinte du dossier change (voir `tree_mtime_secs`).
pub const DIR_SIZE_TTL_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// Sérialise les lectures-modifications-écritures du fichier cache entre le scan et
/// les mesures en arrière-plan (sinon la dernière écriture efface les autres).
static CACHE_FILE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CachedDirSize {
    pub size_bytes: u64,
    pub dir_mtime_secs: u64,
    pub measured_at_ms: u64,
    /// Mesure interrompue par un plafond : la taille est un minimum.
    #[serde(default)]
    pub partial: bool,
    /// Date de modification la plus récente du dossier et de ses entrées de premier niveau.
    /// Absente des caches antérieurs : ces entrées sont alors considérées comme périmées.
    #[serde(default)]
    pub tree_mtime_secs: Option<u64>,
    /// Mesure partielle faite sans l'accès complet au disque de macOS (MOK-55) : à refaire
    /// dès que l'utilisateur l'a accordé.
    #[serde(default)]
    pub without_disk_access: bool,
}

impl CachedDirSize {
    fn is_outdated_by_access(&self, can_read_protected: impl FnOnce() -> bool) -> bool {
        self.partial && self.without_disk_access && can_read_protected()
    }
}

/// Clé de cache d'un dossier : insensible à la casse sous Windows seulement
/// (APFS et ext4 peuvent être sensibles à la casse).
fn cache_key(dir_path: &str) -> String {
    if cfg!(windows) {
        dir_path.to_ascii_lowercase()
    } else {
        dir_path.to_string()
    }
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

    /// Retourne la taille en cache d'un dossier (et sa provenance : exacte ou partielle)
    /// si elle n'est ni expirée ni invalidée par un changement d'empreinte du dossier.
    pub fn get_fresh_dir_size(&self, dir_path: &str, now_ms: u64) -> Option<(u64, SizeSource)> {
        let entry = self.dir_sizes.get(&cache_key(dir_path))?;
        if now_ms.saturating_sub(entry.measured_at_ms) > DIR_SIZE_TTL_MS {
            return None;
        }
        if entry.is_outdated_by_access(|| full_disk_access::detect().can_read_protected()) {
            return None;
        }
        let path = Path::new(dir_path);
        if dir_mtime_secs(path)? != entry.dir_mtime_secs {
            return None;
        }
        if tree_mtime_secs(path)? != entry.tree_mtime_secs? {
            return None;
        }
        let source = if entry.partial {
            SizeSource::DiskPartial
        } else {
            SizeSource::DiskExact
        };
        Some((entry.size_bytes, source))
    }

    /// Enregistre une taille mesurée sur disque (exacte ou partielle) dans le cache.
    /// Une taille nulle est enregistrée comme les autres (dossier vide = mesure valide).
    pub fn record_dir_size(
        &mut self,
        dir_path: &str,
        size_bytes: u64,
        size_source: SizeSource,
        now_ms: u64,
    ) {
        let path = Path::new(dir_path);
        let partial = size_source == SizeSource::DiskPartial;
        self.dir_sizes.insert(
            cache_key(dir_path),
            CachedDirSize {
                size_bytes,
                dir_mtime_secs: dir_mtime_secs(path).unwrap_or(0),
                measured_at_ms: now_ms,
                partial,
                tree_mtime_secs: tree_mtime_secs(path),
                without_disk_access: partial && !full_disk_access::detect().can_read_protected(),
            },
        );
    }

    /// Enregistre un lot de mesures et reporte les tailles sur l'instantané en cache,
    /// pour qu'un scan interrompu ne perde pas le travail déjà fait.
    pub fn apply_measurements(&mut self, measured: &[MeasuredSize], now_ms: u64) {
        for m in measured {
            self.record_dir_size(&m.path, m.size_bytes, m.size_source, now_ms);
            if let Some(snapshot) = self.snapshot.as_mut()
                && let Some(item) = snapshot.items.iter_mut().find(|i| i.id == m.id)
            {
                item.size_bytes = Some(m.size_bytes);
                item.size_source = m.size_source;
            }
        }
    }

    /// Retire les mesures dont le dossier n'existe plus (programmes désinstallés).
    /// Retourne le nombre d'entrées supprimées.
    pub fn purge_missing_dirs(&mut self) -> usize {
        let before = self.dir_sizes.len();
        self.dir_sizes.retain(|key, _| Path::new(key).is_dir());
        before - self.dir_sizes.len()
    }

    /// Applique immédiatement les tailles disque fraîches connues dans le cache sur les items.
    pub fn apply_cached_sizes(&self, items: &mut [InstalledItem], now_ms: u64) {
        for item in items.iter_mut() {
            if item.size_source == SizeSource::SteamManifest {
                continue;
            }
            if let Some(loc) = item.install_location.as_deref()
                && let Some((cached_bytes, source)) = self.get_fresh_dir_size(loc, now_ms)
            {
                item.size_bytes = Some(cached_bytes);
                item.size_source = source;
            }
        }
    }
}

/// Charge le cache, applique `update` puis le réécrit de façon atomique, sous un verrou
/// commun au processus pour ne jamais perdre l'écriture d'une autre tâche.
pub fn update_cache_file<F>(path: &Path, update: F) -> Result<(), String>
where
    F: FnOnce(&mut InventoryCache),
{
    let _guard = CACHE_FILE_LOCK
        .lock()
        .map_err(|_| "Verrou du cache indisponible.".to_string())?;
    let mut cache = InventoryCache::load_from_path(path);
    update(&mut cache);
    cache.save_to_path(path)
}

/// Retourne le timestamp `modified()` (en secondes Unix) d'un répertoire.
pub fn dir_mtime_secs(path: &Path) -> Option<u64> {
    let meta = fs::metadata(path).ok()?;
    metadata_mtime_secs(&meta)
}

fn metadata_mtime_secs(meta: &fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

/// Empreinte peu coûteuse d'un dossier : date de modification la plus récente parmi le dossier
/// et ses entrées de premier niveau (fichiers et sous-dossiers, liens non suivis).
/// La date d'un dossier ne change que si une entrée directe est créée, supprimée ou renommée :
/// regarder le premier niveau attrape la plupart des mises à jour d'un programme ou d'un jeu
/// sans reparcourir toute l'arborescence.
pub fn tree_mtime_secs(path: &Path) -> Option<u64> {
    let mut latest = dir_mtime_secs(path)?;
    for entry in fs::read_dir(path).ok()?.flatten() {
        if let Ok(meta) = fs::symlink_metadata(entry.path())
            && let Some(secs) = metadata_mtime_secs(&meta)
        {
            latest = latest.max(secs);
        }
    }
    Some(latest)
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
        cache.record_dir_size(
            temp.to_str().unwrap(),
            42_000,
            SizeSource::DiskExact,
            now_ms,
        );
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
                version_date: None,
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
            Some((42_000, SizeSource::DiskExact))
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
    fn caches_partial_and_zero_sizes_with_their_provenance() {
        let temp = unique_temp_dir("cache_partial_zero");
        let partial_dir = temp.join("partial");
        let empty_dir = temp.join("empty");
        fs::create_dir_all(&partial_dir).unwrap();
        fs::create_dir_all(&empty_dir).unwrap();
        let now_ms = 1_700_000_000_000;

        let mut cache = InventoryCache::new();
        cache.record_dir_size(
            partial_dir.to_str().unwrap(),
            9_000,
            SizeSource::DiskPartial,
            now_ms,
        );
        cache.record_dir_size(
            empty_dir.to_str().unwrap(),
            0,
            SizeSource::DiskExact,
            now_ms,
        );

        assert_eq!(
            cache.get_fresh_dir_size(partial_dir.to_str().unwrap(), now_ms + 1),
            Some((9_000, SizeSource::DiskPartial))
        );
        assert_eq!(
            cache.get_fresh_dir_size(empty_dir.to_str().unwrap(), now_ms + 1),
            Some((0, SizeSource::DiskExact))
        );

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn partial_size_is_outdated_once_disk_access_is_granted() {
        let entry = |partial, without_disk_access| CachedDirSize {
            size_bytes: 1,
            dir_mtime_secs: 0,
            measured_at_ms: 0,
            partial,
            tree_mtime_secs: None,
            without_disk_access,
        };
        assert!(entry(true, true).is_outdated_by_access(|| true));
        assert!(!entry(true, true).is_outdated_by_access(|| false));
        assert!(!entry(true, false).is_outdated_by_access(|| true));
        assert!(!entry(false, false).is_outdated_by_access(|| true));
    }

    #[test]
    fn invalidates_when_a_first_level_entry_changes() {
        let temp = unique_temp_dir("cache_tree_mtime");
        let sub = temp.join("bin");
        fs::create_dir_all(&sub).unwrap();
        let file = temp.join("game.pak");
        fs::write(&file, b"v1").unwrap();
        let now_ms = 1_700_000_000_000;

        let mut cache = InventoryCache::new();
        cache.record_dir_size(temp.to_str().unwrap(), 2, SizeSource::DiskExact, now_ms);
        assert!(
            cache
                .get_fresh_dir_size(temp.to_str().unwrap(), now_ms + 1)
                .is_some()
        );

        // Fichier de premier niveau réécrit (mise à jour) : la date du dossier parent
        // ne bouge pas, mais l'empreinte, si.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(120);
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert_eq!(
            cache.get_fresh_dir_size(temp.to_str().unwrap(), now_ms + 1),
            None
        );

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn entries_from_older_caches_without_fingerprint_are_stale() {
        let temp = unique_temp_dir("cache_legacy_entry");
        let now_ms = 1_700_000_000_000;
        let mut cache = InventoryCache::new();
        cache.record_dir_size(temp.to_str().unwrap(), 10, SizeSource::DiskExact, now_ms);
        for entry in cache.dir_sizes.values_mut() {
            entry.tree_mtime_secs = None;
        }
        assert_eq!(
            cache.get_fresh_dir_size(temp.to_str().unwrap(), now_ms + 1),
            None
        );

        // Un ancien fichier cache (sans les nouveaux champs) se relit sans erreur.
        let legacy = r#"{"schemaVersion":1,"snapshot":null,"dirSizes":{"/x":{"sizeBytes":1,"dirMtimeSecs":2,"measuredAtMs":3}}}"#;
        let parsed: InventoryCache = serde_json::from_str(legacy).unwrap();
        assert!(!parsed.dir_sizes["/x"].partial);
        assert_eq!(parsed.dir_sizes["/x"].tree_mtime_secs, None);

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn purges_entries_whose_directory_no_longer_exists() {
        let temp = unique_temp_dir("cache_purge");
        let kept = temp.join("kept");
        let removed = temp.join("removed");
        fs::create_dir_all(&kept).unwrap();
        fs::create_dir_all(&removed).unwrap();
        let mut cache = InventoryCache::new();
        cache.record_dir_size(kept.to_str().unwrap(), 1, SizeSource::DiskExact, 1);
        cache.record_dir_size(removed.to_str().unwrap(), 1, SizeSource::DiskExact, 1);
        fs::remove_dir_all(&removed).unwrap();

        assert_eq!(cache.purge_missing_dirs(), 1);
        assert_eq!(cache.dir_sizes.len(), 1);
        assert!(
            cache
                .get_fresh_dir_size(kept.to_str().unwrap(), 2)
                .is_some()
        );

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn batched_measurements_are_persisted_and_reported_on_the_snapshot() {
        let temp = unique_temp_dir("cache_batches");
        let cache_file = temp.join("inventory-cache.json");
        let dir = temp.join("App");
        fs::create_dir_all(&dir).unwrap();
        let dir_str = dir.to_str().unwrap().to_string();

        let mut item = InstalledItem {
            id: "portable:App".to_string(),
            name: "App".to_string(),
            kind: ItemKind::Program,
            source: ItemSource::Portable,
            publisher: None,
            version: None,
            install_location: Some(dir_str.clone()),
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
        };
        update_cache_file(&cache_file, |cache| {
            cache.snapshot = Some(InventorySnapshot {
                items: vec![item.clone()],
                drives: Vec::new(),
                scanned_at_ms: 1,
                scan_duration_ms: 1,
            });
        })
        .unwrap();

        // Premier lot écrit pendant le scan, avant toute annulation.
        update_cache_file(&cache_file, |cache| {
            cache.apply_measurements(
                &[MeasuredSize {
                    id: "portable:App".to_string(),
                    path: dir_str.clone(),
                    size_bytes: 5_000,
                    size_source: SizeSource::DiskPartial,
                }],
                1_700_000_000_000,
            );
        })
        .unwrap();

        let reloaded = InventoryCache::load_from_path(&cache_file);
        let snap_item = &reloaded.snapshot.as_ref().unwrap().items[0];
        assert_eq!(snap_item.size_bytes, Some(5_000));
        assert_eq!(snap_item.size_source, SizeSource::DiskPartial);

        // Au scan suivant, la mesure est reprise du cache au lieu d'être recalculée.
        reloaded.apply_cached_sizes(std::slice::from_mut(&mut item), 1_700_000_001_000);
        assert_eq!(item.size_bytes, Some(5_000));
        assert_eq!(item.size_source, SizeSource::DiskPartial);
        assert!(!crate::disk_size::needs_disk_measurement(&item));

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
