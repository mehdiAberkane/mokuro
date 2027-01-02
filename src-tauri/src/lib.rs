pub mod actions;
pub mod autostart;
pub mod browser_clean;
pub mod browser_extensions;
pub mod cache;
pub mod disk_alerts;
pub mod disk_analyzer;
pub mod disk_size;
pub mod drivers;
pub mod duplicates;
pub mod footprint;
pub mod fs_guard;
pub mod full_disk_access;
pub mod history;
#[cfg(target_os = "macos")]
pub mod homebrew;
pub mod icon_cache;
pub mod icons;
#[cfg(target_os = "macos")]
pub mod mac_bundle;
#[cfg(target_os = "macos")]
pub mod mac_leftovers;
#[cfg(target_os = "macos")]
pub mod mac_signature;
#[cfg(target_os = "macos")]
pub mod mac_startup;
#[cfg(target_os = "macos")]
pub mod mac_uninstall;
pub mod mini_window;
pub mod models;
pub mod package_manager;
pub mod privacy;
pub mod registry_audit;
pub mod reinstall_pack;
pub mod restore_points;
pub mod saves;
pub mod scanners;
pub mod security_updates;
pub mod settings;
pub mod startup;
pub mod startup_manager;
pub mod system_activity;
pub mod system_clean;
pub mod temperatures;
pub mod tray;
pub mod usage;
pub mod virtualization;
pub mod widget_summary;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use actions::{
    UninstallPlan, build_uninstall_plan, check_plan_token, execute_uninstall_plan,
    open_item_directory, should_watch_post_exit_cleanup,
};
use cache::{InventoryCache, update_cache_file};
use disk_size::{
    MeasureLimits, MeasuredSize, SizeTarget, collect_local_drive_volumes, dedupe_size_targets,
    fan_out_measurement, measure_dir_size, measure_targets_parallel, needs_disk_measurement,
};
use footprint::{
    DEFAULT_MIN_ORPHAN_BYTES, FootprintRoots, ItemFootprint, OrphanArchiveResult, OrphanScanReport,
    OrphanStore, archive_orphan_to_zip, compute_item_footprint, default_orphan_backups_dir,
    open_orphan_directory, scan_orphan_leftovers as run_orphan_scan, send_orphan_to_recycle_bin,
};
use icon_cache::{IconCache, MAX_ICON_CACHE_BYTES};
use icons::{IconTarget, extract_icons_parallel};
use models::{
    IconUpdateBatch, InstalledItem, InventorySnapshot, ItemIconUpdate, ItemSizeUpdate, SizeSource,
    SizeUpdateBatch, UninstallFinishedEvent,
};
use package_manager::system_package_manager;
use reinstall_pack::PackageDiscoveryReport;
use scanners::PhaseTiming;
use security_updates::{
    AuthenticodeInfo, PackageUpdateStore, PackageUpdatesReport, PackageUpgradeResult,
};
use serde::Serialize;
use settings::MokuroSettings;
use tauri::{AppHandle, Emitter, Manager, State};

const CACHE_FILE_NAME: &str = "inventory-cache.json";
const HISTORY_FILE_NAME: &str = "scan-history.json";
const ICON_INDEX_FILE_NAME: &str = "icon-cache-index.json";
const SETTINGS_FILE_NAME: &str = "settings.json";
const SIZE_EVENT_NAME: &str = "inventory:sizes-updated";
const ICON_EVENT_NAME: &str = "inventory:icons-updated";
const UNINSTALL_FINISHED_EVENT: &str = "inventory:uninstall-finished";
const DUPLICATE_PROGRESS_EVENT: &str = "duplicates:progress";
const SIZE_BATCH_FLUSH: usize = 6;
/// Écriture du cache des tailles pendant le scan : toutes les N mesures…
const SIZE_CACHE_FLUSH_EVERY: usize = 25;
/// … ou au plus tard toutes les quelques secondes.
const SIZE_CACHE_FLUSH_INTERVAL: Duration = Duration::from_secs(5);
const ICON_BATCH_FLUSH: usize = 8;

/// Une seule tâche d'icônes à la fois : la purge de l'une effacerait les fichiers de l'autre.
static ICON_CACHE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Default)]
struct ScanCoordinator {
    active_cancel: Mutex<Option<Arc<AtomicBool>>>,
}

impl ScanCoordinator {
    fn start_new_generation(&self) -> Arc<AtomicBool> {
        let new_flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = self.active_cancel.lock()
            && let Some(prev) = guard.replace(Arc::clone(&new_flag))
        {
            prev.store(true, Ordering::Relaxed);
        }
        new_flag
    }

    /// Drapeau d'annulation du scan en cours (un nouveau scan le lèvera), ou un drapeau neuf.
    fn current_generation(&self) -> Arc<AtomicBool> {
        self.active_cancel
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(Arc::clone))
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)))
    }

    /// Annule immédiatement la génération active, s'il y en a une.
    fn cancel_active(&self) {
        if let Ok(mut guard) = self.active_cancel.lock()
            && let Some(prev) = guard.take()
        {
            prev.store(true, Ordering::Relaxed);
        }
    }
}

#[derive(Default)]
struct OrphanScanCoordinator(ScanCoordinator);

#[derive(Default)]
struct FootprintScanCoordinator(ScanCoordinator);

#[derive(Default)]
struct PackageUpgradeCoordinator(ScanCoordinator);

#[derive(Default)]
struct DiskAnalyzerCoordinator(ScanCoordinator);

#[derive(Default)]
struct DuplicateSearchCoordinator(ScanCoordinator);

#[derive(Default)]
struct VirtualizationScanCoordinator(ScanCoordinator);

#[derive(Default)]
struct VirtualizationStore {
    by_id: RwLock<HashMap<String, virtualization::StoredTarget>>,
}

struct PreparedSavesRestore {
    item_id: String,
    archive_path: PathBuf,
}

/// Stocke côté Rust les plans de restauration de sauvegardes préparés (MOK-97) : le frontend ne
/// transmet jamais de chemin d'archive, seulement le jeton à usage unique confirmé par l'utilisateur.
#[derive(Default)]
struct SavesRestorePlanStore {
    by_token: Mutex<HashMap<String, PreparedSavesRestore>>,
}

impl SavesRestorePlanStore {
    fn register(&self, token: String, item_id: String, archive_path: PathBuf) {
        if let Ok(mut guard) = self.by_token.lock() {
            guard.retain(|_, entry| entry.item_id != item_id);
            if guard.len() >= 16 {
                guard.clear();
            }
            guard.insert(
                token,
                PreparedSavesRestore {
                    item_id,
                    archive_path,
                },
            );
        }
    }

    fn take_for_item(&self, item_id: &str, token: &str) -> Option<PathBuf> {
        let mut guard = self.by_token.lock().ok()?;
        let matches = guard
            .get(token)
            .is_some_and(|entry| entry.item_id == item_id);
        if matches {
            guard.remove(token).map(|entry| entry.archive_path)
        } else {
            None
        }
    }
}

impl VirtualizationStore {
    fn replace_all(&self, targets: HashMap<String, virtualization::StoredTarget>) {
        if let Ok(mut map) = self.by_id.write() {
            *map = targets;
        }
    }

    fn get(&self, id: &str) -> Option<virtualization::StoredTarget> {
        self.by_id.read().ok().and_then(|map| map.get(id).cloned())
    }

    fn remove(&self, id: &str) {
        if let Ok(mut map) = self.by_id.write() {
            map.remove(id);
        }
    }
}

/// État autoritaire côté Rust indexant les éléments découverts par `ItemId` :
/// les commandes IPC sensibles n'acceptent jamais de chemin ou commande libre du frontend.
#[derive(Default)]
struct InventoryStore {
    by_id: RwLock<HashMap<String, InstalledItem>>,
}

impl InventoryStore {
    fn replace_all(&self, items: &[InstalledItem]) {
        if let Ok(mut map) = self.by_id.write() {
            map.clear();
            for item in items {
                map.insert(item.id.clone(), item.clone());
            }
        }
    }

    fn get(&self, item_id: &str) -> Option<InstalledItem> {
        self.by_id
            .read()
            .ok()
            .and_then(|map| map.get(item_id).cloned())
    }

    fn all(&self) -> Vec<InstalledItem> {
        self.by_id
            .read()
            .ok()
            .map(|map| map.values().cloned().collect())
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub platform: String,
}

fn build_app_info() -> AppInfo {
    AppInfo {
        name: env!("CARGO_PKG_NAME").to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        platform: std::env::consts::OS.to_string(),
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn resolve_cache_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_cache_dir()
        .ok()
        .map(|dir| dir.join(CACHE_FILE_NAME))
}

/// Historique des scans : dossier de données local, jamais le cache (qui peut être vidé).
fn resolve_history_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_local_data_dir()
        .ok()
        .map(|dir| dir.join(HISTORY_FILE_NAME))
}

/// Dossier du résumé lu par le widget macOS (`macos-widget/MokuroWidget.entitlements`)
/// et par la mini-fenêtre toujours au premier plan (MOK-67 / MOK-70).
fn resolve_widget_dir(app: &AppHandle) -> Option<PathBuf> {
    if !cfg!(any(target_os = "macos", windows)) {
        return None;
    }
    app.path()
        .app_local_data_dir()
        .ok()
        .map(|dir| dir.join(widget_summary::WIDGET_DIR_NAME))
}

fn resolve_settings_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join(SETTINGS_FILE_NAME))
}

/// Dossier isolé pour le cache d'icônes, aligné sur `assetProtocol.scope` (`$APPLOCALDATA/icon-cache/**`).
pub fn resolve_icon_cache_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_local_data_dir()
        .ok()
        .map(|dir| dir.join("icon-cache"))
}

/// Dossier des icônes et fichier d'index. L'index contient des chemins locaux : il reste hors du
/// dossier que le WebView peut lire.
fn resolve_icon_cache_paths(app: &AppHandle) -> Option<(PathBuf, PathBuf)> {
    let index = app.path().app_cache_dir().ok()?.join(ICON_INDEX_FILE_NAME);
    Some((resolve_icon_cache_dir(app)?, index))
}

#[tauri::command]
fn get_app_info() -> AppInfo {
    build_app_info()
}

#[tauri::command]
async fn get_settings(app: AppHandle) -> Result<MokuroSettings, String> {
    let settings_path = resolve_settings_path(&app);
    tauri::async_runtime::spawn_blocking(move || {
        settings_path
            .as_deref()
            .map(MokuroSettings::load_from_path)
            .unwrap_or_default()
    })
    .await
    .map_err(|err| format!("Échec de lecture des paramètres : {err}"))
}

#[tauri::command]
async fn add_portable_dir(app: AppHandle, path: String) -> Result<MokuroSettings, String> {
    let settings_path = resolve_settings_path(&app)
        .ok_or_else(|| "Impossible de résoudre le dossier de configuration.".to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut current = MokuroSettings::load_from_path(&settings_path);
        current.add_portable_dir(&path)?;
        current.save_to_path(&settings_path)?;
        Ok(current)
    })
    .await
    .map_err(|err| format!("Échec de mise à jour des paramètres : {err}"))?
}

#[tauri::command]
async fn remove_portable_dir(app: AppHandle, path: String) -> Result<MokuroSettings, String> {
    let settings_path = resolve_settings_path(&app)
        .ok_or_else(|| "Impossible de résoudre le dossier de configuration.".to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut current = MokuroSettings::load_from_path(&settings_path);
        current.remove_portable_dir(&path);
        current.save_to_path(&settings_path)?;
        Ok(current)
    })
    .await
    .map_err(|err| format!("Échec de mise à jour des paramètres : {err}"))?
}

#[tauri::command]
async fn set_privacy_mode(app: AppHandle, enabled: bool) -> Result<MokuroSettings, String> {
    let settings_path = resolve_settings_path(&app)
        .ok_or_else(|| "Impossible de résoudre le dossier de configuration.".to_string())?;
    let widget_dir = resolve_widget_dir(&app);
    tauri::async_runtime::spawn_blocking(move || {
        let mut current = MokuroSettings::load_from_path(&settings_path);
        current.privacy_mode = enabled;
        current.save_to_path(&settings_path)?;
        // Les noms disparaissent du widget tout de suite ; ils reviennent au prochain scan.
        if enabled && let Some(dir) = widget_dir.as_deref() {
            widget_summary::hide_names(dir)?;
        }
        Ok(current)
    })
    .await
    .map_err(|err| format!("Échec de mise à jour du mode confidentialité : {err}"))?
}

#[tauri::command]
async fn update_tray_settings(
    app: AppHandle,
    tray_icon_enabled: bool,
    close_to_tray: bool,
    start_minimized: bool,
    daily_background_scan: bool,
) -> Result<MokuroSettings, String> {
    let settings_path = resolve_settings_path(&app)
        .ok_or_else(|| "Impossible de résoudre le dossier de configuration.".to_string())?;
    let updated = tauri::async_runtime::spawn_blocking(move || {
        let mut current = MokuroSettings::load_from_path(&settings_path);
        current.tray_icon_enabled = tray_icon_enabled;
        current.close_to_tray = close_to_tray;
        current.start_minimized = start_minimized;
        current.daily_background_scan = daily_background_scan;
        current.save_to_path(&settings_path)?;
        // Si le lancement automatique est actif, synchroniser l'argument `--minimized`.
        if let Ok(status) = autostart::get_autostart_status()
            && status.enabled
        {
            let _ = autostart::set_autostart_enabled(true, start_minimized);
        }
        Ok::<_, String>(current)
    })
    .await
    .map_err(|err| format!("Échec de mise à jour des paramètres de discrétion : {err}"))??;

    app.state::<tray::TrayRuntimeState>()
        .apply_settings(&updated);
    tray::sync_tray_icon(&app)?;
    Ok(updated)
}

#[tauri::command]
async fn update_disk_alerts_config(
    app: AppHandle,
    mut config: settings::DiskAlertsConfig,
) -> Result<MokuroSettings, String> {
    let settings_path = resolve_settings_path(&app)
        .ok_or_else(|| "Impossible de résoudre le dossier de configuration.".to_string())?;
    config.sanitize();
    let app_for_bg = app.clone();
    let updated = tauri::async_runtime::spawn_blocking(move || {
        let mut current = MokuroSettings::load_from_path(&settings_path);
        current.disk_alerts = config;
        current.save_to_path(&settings_path)?;
        let volumes = collect_local_drive_volumes();
        let state = app_for_bg.state::<disk_alerts::DiskAlertState>();
        disk_alerts::check_and_notify(&app_for_bg, &state, &volumes, &current.disk_alerts);
        Ok::<_, String>(current)
    })
    .await
    .map_err(|err| format!("Échec de mise à jour des alertes disque : {err}"))??;

    mini_window::notify_summary_changed(&app);
    Ok(updated)
}

#[tauri::command]
async fn export_anonymized_inventory(app: AppHandle) -> Result<String, String> {
    let cache_path = resolve_cache_path(&app);
    tauri::async_runtime::spawn_blocking(move || {
        let snapshot = cache_path
            .as_deref()
            .and_then(|p| InventoryCache::load_from_path(p).snapshot)
            .ok_or_else(|| "Aucun inventaire disponible à exporter.".to_string())?;

        let safe_snapshot = privacy::anonymize_snapshot(&snapshot);
        serde_json::to_string_pretty(&safe_snapshot)
            .map_err(|e| format!("Échec de sérialisation de l'export anonymisé : {e}"))
    })
    .await
    .map_err(|err| format!("Échec de la tâche d'export : {err}"))?
}

#[tauri::command]
async fn open_item_location(
    item_id: String,
    store: State<'_, InventoryStore>,
) -> Result<(), String> {
    let item = store
        .get(&item_id)
        .ok_or_else(|| "Élément introuvable dans l'inventaire courant.".to_string())?;
    tauri::async_runtime::spawn_blocking(move || open_item_directory(&item))
        .await
        .map_err(|err| format!("Échec d'ouverture du dossier : {err}"))?
}

#[tauri::command]
async fn inspect_item_uninstall(
    item_id: String,
    store: State<'_, InventoryStore>,
) -> Result<UninstallPlan, String> {
    let item = store
        .get(&item_id)
        .ok_or_else(|| "Élément introuvable dans l'inventaire courant.".to_string())?;
    tauri::async_runtime::spawn_blocking(move || build_uninstall_plan(&item, true))
        .await
        .map_err(|err| format!("Échec d'inspection du désinstalleur : {err}"))?
}

#[tauri::command]
async fn execute_item_uninstall(
    app: AppHandle,
    item_id: String,
    plan_token: String,
    store: State<'_, InventoryStore>,
) -> Result<(), String> {
    let item = store
        .get(&item_id)
        .ok_or_else(|| "Élément introuvable dans l'inventaire courant.".to_string())?;
    let item_name = item.name.clone();
    let install_location = item.install_location.clone();

    let (child, plan) = tauri::async_runtime::spawn_blocking(move || {
        let plan = build_uninstall_plan(&item, true)?;
        // La commande lancée doit être exactement celle que l'utilisateur a confirmée.
        check_plan_token(&plan, &plan_token)?;
        let child = execute_uninstall_plan(&plan)?;
        Ok::<_, String>((child, plan))
    })
    .await
    .map_err(|err| format!("Échec du lancement de la désinstallation : {err}"))??;

    // Surveillance asynchrone de la fin du désinstalleur pour rafraîchir automatiquement l'inventaire.
    tauri::async_runtime::spawn_blocking(move || {
        let started = Instant::now();
        let exit_code = child.wait();
        let elapsed_ms = started.elapsed().as_millis();

        let _ = app.emit(
            UNINSTALL_FINISHED_EVENT,
            UninstallFinishedEvent {
                item_id: item_id.clone(),
                item_name: item_name.clone(),
                exit_code,
            },
        );

        // Certains désinstalleurs (NSIS, Inno Setup) se copient dans %TEMP% et rendent
        // la main immédiatement : on surveille la disparition du binaire ou du dossier (max 90 s).
        if should_watch_post_exit_cleanup(&plan, elapsed_ms) {
            let exe_path = PathBuf::from(&plan.executable);
            let dir_path = install_location.as_deref().map(PathBuf::from);
            let exe_existed = exe_path.exists();
            let dir_existed = dir_path.as_ref().is_some_and(|p| p.exists());

            if exe_existed || dir_existed {
                for _ in 0..45 {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    let exe_gone = exe_existed && !exe_path.exists();
                    let dir_gone = dir_existed && dir_path.as_ref().is_some_and(|p| !p.exists());
                    if exe_gone || dir_gone {
                        std::thread::sleep(std::time::Duration::from_millis(600));
                        let _ = app.emit(
                            UNINSTALL_FINISHED_EVENT,
                            UninstallFinishedEvent {
                                item_id,
                                item_name,
                                exit_code,
                            },
                        );
                        break;
                    }
                }
            }
        }
    });

    Ok(())
}

#[tauri::command]
async fn get_item_footprint(
    item_id: String,
    store: State<'_, InventoryStore>,
    coordinator: State<'_, FootprintScanCoordinator>,
) -> Result<ItemFootprint, String> {
    let item = store
        .get(&item_id)
        .ok_or_else(|| "Élément introuvable dans l'inventaire courant.".to_string())?;
    let cancel = coordinator.0.start_new_generation();
    tauri::async_runtime::spawn_blocking(move || {
        let roots = FootprintRoots::detect_system();
        compute_item_footprint(&item, &roots, &cancel)
    })
    .await
    .map_err(|err| format!("Échec du calcul de l'empreinte disque : {err}"))
}

/// Sauvegardes probables d'un jeu de l'inventaire courant (lecture seule, résolu par ID).
#[tauri::command]
async fn get_game_saves(
    item_id: String,
    store: State<'_, InventoryStore>,
) -> Result<saves::GameSaves, String> {
    let item = store
        .get(&item_id)
        .ok_or_else(|| "Élément introuvable dans l'inventaire courant.".to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let roots = saves::SaveRoots::detect_system();
        saves::find_game_saves(&item, &roots, &AtomicBool::new(false))
    })
    .await
    .map_err(|err| format!("Échec de la recherche des sauvegardes : {err}"))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Copie les sauvegardes d'un jeu dans une archive `.zip`. Le dossier de destination est choisi
/// dans la boîte de dialogue système ouverte ici : aucun chemin ne vient du frontend.
/// `None` si l'utilisateur annule.
#[tauri::command]
async fn archive_game_saves(
    app: tauri::AppHandle,
    item_id: String,
    store: State<'_, InventoryStore>,
) -> Result<Option<saves::SavesArchiveResult>, String> {
    use tauri_plugin_dialog::DialogExt;
    let item = store
        .get(&item_id)
        .ok_or_else(|| "Élément introuvable dans l'inventaire courant.".to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let Some(picked) = app
            .dialog()
            .file()
            .set_title(format!(
                "Dossier où archiver les sauvegardes de {}",
                item.name
            ))
            .blocking_pick_folder()
        else {
            return Ok::<_, String>(None);
        };
        let destination = picked
            .into_path()
            .map_err(|_| "Dossier de destination invalide.".to_string())?;
        saves::archive_game_saves(
            &item,
            &saves::SaveRoots::detect_system(),
            &destination,
            now_secs(),
        )
        .map(Some)
    })
    .await
    .map_err(|err| format!("Échec de l'archivage des sauvegardes : {err}"))?
}

/// Étape 1 (MOK-97) : sélectionne une archive `.zip` dans la boîte de dialogue système,
/// valide toutes ses destinations et retourne le plan (dossiers + fichiers + jeton) sans rien écrire.
/// Retourne `None` si l'utilisateur annule la boîte de dialogue.
#[tauri::command]
async fn prepare_restore_game_saves(
    app: tauri::AppHandle,
    item_id: String,
    store: State<'_, InventoryStore>,
    plan_store: State<'_, SavesRestorePlanStore>,
) -> Result<Option<saves::SavesRestorePlan>, String> {
    use tauri_plugin_dialog::DialogExt;
    let item = store
        .get(&item_id)
        .ok_or_else(|| "Élément introuvable dans l'inventaire courant.".to_string())?;
    let prepared = tauri::async_runtime::spawn_blocking(move || {
        let Some(picked) = app
            .dialog()
            .file()
            .set_title(format!(
                "Archive de sauvegardes de {} à restaurer",
                item.name
            ))
            .add_filter("Archive de sauvegardes Mokuro", &["zip"])
            .blocking_pick_file()
        else {
            return Ok::<_, String>(None);
        };
        let archive = picked
            .into_path()
            .map_err(|_| "Fichier d'archive invalide.".to_string())?;
        let plan =
            saves::prepare_restore_game_saves(&item, &saves::SaveRoots::detect_system(), &archive)?;
        Ok(Some((plan, archive)))
    })
    .await
    .map_err(|err| format!("Échec de l'inspection de l'archive : {err}"))??;

    Ok(prepared.map(|(plan, archive)| {
        plan_store.register(plan.token.clone(), item_id, archive);
        plan
    }))
}

/// Étape 2 (MOK-97) : exécute un plan de restauration préalablement inspecté et confirmé par son
/// jeton à usage unique. Re-valide l'archive et les destinations avant toute écriture.
#[tauri::command]
async fn execute_restore_game_saves(
    item_id: String,
    plan_token: String,
    store: State<'_, InventoryStore>,
    plan_store: State<'_, SavesRestorePlanStore>,
) -> Result<saves::SavesRestoreResult, String> {
    let item = store
        .get(&item_id)
        .ok_or_else(|| "Élément introuvable dans l'inventaire courant.".to_string())?;
    let archive = plan_store
        .take_for_item(&item_id, &plan_token)
        .ok_or_else(|| {
            "Plan de restauration expiré ou invalide : sélectionnez à nouveau l'archive."
                .to_string()
        })?;
    tauri::async_runtime::spawn_blocking(move || {
        saves::execute_restore_game_saves(
            &item,
            &saves::SaveRoots::detect_system(),
            &archive,
            &plan_token,
            now_secs(),
        )
    })
    .await
    .map_err(|err| format!("Échec de la restauration des sauvegardes : {err}"))?
}

#[tauri::command]
async fn scan_orphan_leftovers(
    store: State<'_, InventoryStore>,
    orphan_store: State<'_, OrphanStore>,
    coordinator: State<'_, OrphanScanCoordinator>,
) -> Result<OrphanScanReport, String> {
    let installed = store.all();
    let cancel = coordinator.0.start_new_generation();
    let report = tauri::async_runtime::spawn_blocking(move || {
        let roots = FootprintRoots::detect_system();
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        run_orphan_scan(
            &installed,
            &roots,
            DEFAULT_MIN_ORPHAN_BYTES,
            now_secs,
            &cancel,
        )
    })
    .await
    .map_err(|err| format!("Échec de l'analyse des résidus orphelins : {err}"))?;

    if !report.cancelled {
        orphan_store.replace_all(&report.items);
    }
    Ok(report)
}

#[tauri::command]
fn cancel_orphan_scan(coordinator: State<'_, OrphanScanCoordinator>) {
    coordinator.0.cancel_active();
}

#[tauri::command]
async fn list_orphan_archives() -> Result<Vec<footprint::OrphanArchiveInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let backups_dir = default_orphan_backups_dir()?;
        Ok(footprint::list_orphan_archives(&backups_dir))
    })
    .await
    .map_err(|err| format!("Échec du listage des archives de résidus : {err}"))?
}

#[tauri::command]
async fn restore_orphan_archive(
    file_name: String,
) -> Result<footprint::OrphanRestoreResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let roots = FootprintRoots::detect_system();
        let backups_dir = default_orphan_backups_dir()?;
        footprint::restore_orphan_archive(&backups_dir, &file_name, &roots, now_secs())
    })
    .await
    .map_err(|err| format!("Échec de la restauration de l'archive : {err}"))?
}

#[tauri::command]
async fn open_orphan_backups_dir() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let backups_dir = default_orphan_backups_dir()?;
        footprint::open_orphan_backups_dir(&backups_dir)
    })
    .await
    .map_err(|err| format!("Échec de l'ouverture du dossier des archives : {err}"))?
}

#[tauri::command]
async fn list_registry_backups(
    app: AppHandle,
) -> Result<Vec<registry_audit::RegistryBackupInfo>, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Impossible de résoudre le dossier de données : {e}"))?;
    tauri::async_runtime::spawn_blocking(move || {
        let dir = registry_audit::registry_backups_dir(&app_data_dir);
        registry_audit::list_registry_backups(&dir)
    })
    .await
    .map_err(|err| format!("Échec du listage des sauvegardes .reg : {err}"))
}

#[tauri::command]
async fn archive_orphan_leftover(
    orphan_id: String,
    orphan_store: State<'_, OrphanStore>,
) -> Result<OrphanArchiveResult, String> {
    let orphan = orphan_store
        .get(&orphan_id)
        .ok_or_else(|| "Résidu introuvable dans l'analyse courante.".to_string())?;
    let path = orphan.path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let roots = FootprintRoots::detect_system();
        let backups_dir = default_orphan_backups_dir()?;
        archive_orphan_to_zip(&path, &roots, &backups_dir)
    })
    .await
    .map_err(|err| format!("Échec de l'archivage .zip : {err}"))?
}

#[tauri::command]
async fn open_orphan_location(
    orphan_id: String,
    orphan_store: State<'_, OrphanStore>,
) -> Result<(), String> {
    let orphan = orphan_store
        .get(&orphan_id)
        .ok_or_else(|| "Résidu introuvable dans l'analyse courante.".to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let roots = FootprintRoots::detect_system();
        open_orphan_directory(&orphan.path, &roots)
    })
    .await
    .map_err(|err| format!("Échec d'ouverture du dossier résiduel : {err}"))?
}

#[tauri::command]
async fn trash_orphan_leftover(
    orphan_id: String,
    orphan_store: State<'_, OrphanStore>,
) -> Result<(), String> {
    let orphan = orphan_store
        .get(&orphan_id)
        .ok_or_else(|| "Résidu introuvable dans l'analyse courante.".to_string())?;
    let path = orphan.path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let roots = FootprintRoots::detect_system();
        send_orphan_to_recycle_bin(&path, &roots)
    })
    .await
    .map_err(|err| format!("Échec de l'envoi vers la Corbeille : {err}"))??;

    orphan_store.remove(&orphan_id);
    Ok(())
}

/// Mesure complète (sans plafond de durée ni d'entrées) d'un élément dont la taille
/// n'est connue que partiellement. Le dossier vient de l'inventaire autoritaire, jamais du frontend.
#[tauri::command]
async fn measure_item_size_full(
    app: AppHandle,
    item_id: String,
    store: State<'_, InventoryStore>,
    coordinator: State<'_, ScanCoordinator>,
) -> Result<ItemSizeUpdate, String> {
    let item = store
        .get(&item_id)
        .ok_or_else(|| "Élément introuvable dans l'inventaire courant.".to_string())?;
    let dir = item
        .install_location
        .clone()
        .ok_or_else(|| "Aucun dossier d'installation connu pour cet élément.".to_string())?;
    let cancel = coordinator.current_generation();
    let cache_path = resolve_cache_path(&app);

    tauri::async_runtime::spawn_blocking(move || {
        let (size_bytes, size_source) = measure_dir_size(
            std::path::Path::new(&dir),
            &cancel,
            MeasureLimits::UNBOUNDED,
        )
        .as_size()
        .ok_or_else(|| {
            "Mesure impossible (dossier refusé ou illisible) ou interrompue par un nouveau scan."
                .to_string()
        })?;
        let measured = MeasuredSize {
            id: item.id.clone(),
            path: dir,
            size_bytes,
            size_source,
        };
        if let Some(path) = cache_path.as_deref() {
            let now_ms = now_unix_ms();
            let _ = update_cache_file(path, |cache| {
                cache.apply_measurements(std::slice::from_ref(&measured), now_ms);
            });
        }
        Ok(ItemSizeUpdate {
            id: measured.id,
            size_bytes,
            size_source,
        })
    })
    .await
    .map_err(|err| format!("Échec de la mesure : {err}"))?
}

#[tauri::command]
async fn verify_item_signature(
    item_id: String,
    online: Option<bool>,
    store: State<'_, InventoryStore>,
) -> Result<AuthenticodeInfo, String> {
    // Par défaut, aucune requête réseau : la révocation n'est lue que dans le cache de Windows.
    let online = online.unwrap_or(false);
    let item = store
        .get(&item_id)
        .ok_or_else(|| "Élément introuvable dans l'inventaire courant.".to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(target_os = "macos")]
        return mac_signature::verify_item(&item, online);
        #[cfg(not(target_os = "macos"))]
        Ok(security_updates::verify_item_authenticode(&item, online))
    })
    .await
    .map_err(|err| format!("Échec de vérification de la signature : {err}"))?
}

/// Arrête la vérification de signature d'une fiche qu'on vient de fermer. Sous Windows, elle ne
/// porte que sur un fichier et n'a pas besoin d'être interrompue.
#[tauri::command]
fn cancel_item_signature(item_id: String) {
    #[cfg(target_os = "macos")]
    mac_signature::cancel(&item_id);
    #[cfg(not(target_os = "macos"))]
    let _ = item_id;
}

#[tauri::command]
async fn check_package_updates(
    app: AppHandle,
    store: State<'_, InventoryStore>,
    package_store: State<'_, PackageUpdateStore>,
) -> Result<PackageUpdatesReport, String> {
    let installed = store.all();
    let report = tauri::async_runtime::spawn_blocking(move || {
        system_package_manager().check_updates(&installed)
    })
    .await
    .map_err(|err| format!("Échec de la vérification des mises à jour : {err}"))?;

    package_store.replace_all(&report.updates);
    let tray_count = if report.manager_available {
        report.updates.len()
    } else {
        0
    };
    app.state::<tray::TrayRuntimeState>()
        .set_pending_updates(tray_count);
    let _ = tray::sync_tray_icon(&app);
    if let Some(dir) = resolve_widget_dir(&app) {
        let count = report.manager_available.then_some(report.updates.len());
        if let Err(err) = widget_summary::record_updates_available(&dir, count)
            && cfg!(debug_assertions)
        {
            eprintln!("[mokuro] {err}");
        }
        mini_window::notify_summary_changed(&app);
    }
    Ok(report)
}

#[tauri::command]
async fn upgrade_package(
    package_id: String,
    accept_agreements: Option<bool>,
    package_store: State<'_, PackageUpdateStore>,
    coordinator: State<'_, PackageUpgradeCoordinator>,
) -> Result<PackageUpgradeResult, String> {
    if !package_store.contains(&package_id) {
        return Err("Paquet inconnu dans le dernier scan (relancez une vérification).".to_string());
    }

    let pkg_clone = package_id.clone();
    let accept = accept_agreements.unwrap_or(false);
    let cancel = coordinator.0.start_new_generation();
    let result = tauri::async_runtime::spawn_blocking(move || {
        system_package_manager().upgrade_with_options(&pkg_clone, accept, &cancel)
    })
    .await
    .map_err(|err| format!("Échec de la mise à jour du paquet : {err}"))??;

    if result.success {
        package_store.remove(&package_id);
    }
    Ok(result)
}

#[tauri::command]
fn cancel_package_upgrade(coordinator: State<'_, PackageUpgradeCoordinator>) {
    coordinator.0.cancel_active();
}

#[tauri::command]
async fn open_package_upgrade_log(log_path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || security_updates::open_winget_log_file(&log_path))
        .await
        .map_err(|err| format!("Échec d'ouverture du journal : {err}"))?
}

#[tauri::command]
async fn list_installed_drivers() -> Result<drivers::DriversInventoryReport, String> {
    tauri::async_runtime::spawn_blocking(drivers::list_installed_drivers)
        .await
        .map_err(|err| format!("Échec de la lecture des pilotes installés : {err}"))
}

#[tauri::command]
async fn check_driver_updates() -> Result<drivers::DriverUpdatesReport, String> {
    tauri::async_runtime::spawn_blocking(drivers::check_driver_updates)
        .await
        .map_err(|err| format!("Échec de la recherche Windows Update : {err}"))
}

#[tauri::command]
async fn open_windows_update_optional() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(drivers::open_windows_update_optional)
        .await
        .map_err(|err| format!("Impossible d'ouvrir Windows Update : {err}"))?
}

#[tauri::command]
async fn scan_virtualization(
    custom_dirs: Vec<String>,
    store: State<'_, VirtualizationStore>,
    coordinator: State<'_, VirtualizationScanCoordinator>,
) -> Result<virtualization::VirtualizationReport, String> {
    let cancel = coordinator.0.start_new_generation();
    let output = tauri::async_runtime::spawn_blocking(move || {
        virtualization::scan_virtualization(&custom_dirs, &cancel)
    })
    .await
    .map_err(|err| format!("Échec du scan de virtualisation : {err}"))?;

    if !output.report.cancelled {
        store.replace_all(output.targets);
    }
    Ok(output.report)
}

#[tauri::command]
fn cancel_virtualization_scan(coordinator: State<'_, VirtualizationScanCoordinator>) {
    coordinator.0.cancel_active();
}

#[tauri::command]
async fn open_virtualization_location(
    item_id: String,
    store: State<'_, VirtualizationStore>,
) -> Result<(), String> {
    let target = store.get(&item_id).ok_or_else(|| {
        "Élément introuvable dans le dernier scan (relancez l'analyse).".to_string()
    })?;
    tauri::async_runtime::spawn_blocking(move || virtualization::open_target_location(&target))
        .await
        .map_err(|err| format!("Impossible d'ouvrir l'emplacement : {err}"))?
}

#[tauri::command]
async fn delete_virtualization_item(
    item_id: String,
    store: State<'_, VirtualizationStore>,
) -> Result<String, String> {
    let target = store.get(&item_id).ok_or_else(|| {
        "Élément introuvable dans le dernier scan (relancez l'analyse).".to_string()
    })?;
    let message =
        tauri::async_runtime::spawn_blocking(move || virtualization::delete_target(&target))
            .await
            .map_err(|err| format!("Échec de la suppression : {err}"))??;
    store.remove(&item_id);
    Ok(message)
}

#[tauri::command]
async fn scan_system_clean() -> Result<system_clean::SystemCleanReport, String> {
    tauri::async_runtime::spawn_blocking(system_clean::scan_system_clean)
        .await
        .map_err(|err| format!("Échec de l'analyse du nettoyage système : {err}"))
}

#[tauri::command]
async fn execute_system_clean(
    category_ids: Vec<String>,
) -> Result<system_clean::SystemCleanExecutionReport, String> {
    tauri::async_runtime::spawn_blocking(move || system_clean::execute_system_clean(&category_ids))
        .await
        .map_err(|err| format!("Échec du nettoyage système : {err}"))?
}

#[tauri::command]
async fn scan_browser_clean() -> Result<browser_clean::BrowserCleanReport, String> {
    tauri::async_runtime::spawn_blocking(browser_clean::scan_browser_clean)
        .await
        .map_err(|err| format!("Échec de l'analyse des navigateurs : {err}"))
}

#[tauri::command]
async fn execute_browser_clean(
    category_ids: Vec<String>,
    keep_cookie_domains: Vec<String>,
) -> Result<browser_clean::BrowserCleanExecutionReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        browser_clean::execute_browser_clean(&category_ids, &keep_cookie_domains)
    })
    .await
    .map_err(|err| format!("Échec du nettoyage des navigateurs : {err}"))?
}

#[tauri::command]
async fn close_browser(browser_id: String) -> Result<browser_clean::CloseBrowserResult, String> {
    tauri::async_runtime::spawn_blocking(move || browser_clean::close_browser(&browser_id))
        .await
        .map_err(|err| format!("Impossible de fermer le navigateur : {err}"))?
}

#[tauri::command]
async fn list_browser_extensions() -> Result<browser_extensions::BrowserExtensionsReport, String> {
    tauri::async_runtime::spawn_blocking(browser_extensions::list_browser_extensions)
        .await
        .map_err(|err| format!("Échec de la lecture des extensions : {err}"))
}

#[tauri::command]
async fn open_browser(browser_id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || browser_extensions::open_browser(&browser_id))
        .await
        .map_err(|err| format!("Impossible d'ouvrir le navigateur : {err}"))?
}

#[tauri::command]
async fn pick_disk_analyzer_folder(app: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    tauri::async_runtime::spawn_blocking(move || {
        let Some(picked) = app
            .dialog()
            .file()
            .set_title("Choisir un dossier à analyser")
            .blocking_pick_folder()
        else {
            return Ok::<_, String>(None);
        };
        let path = picked
            .into_path()
            .map_err(|_| "Dossier sélectionné invalide.".to_string())?;
        Ok(Some(path.to_string_lossy().to_string()))
    })
    .await
    .map_err(|err| format!("Échec de la sélection du dossier : {err}"))?
}

#[tauri::command]
async fn analyze_disk_space(
    target: String,
    coordinator: State<'_, DiskAnalyzerCoordinator>,
    store: State<'_, disk_analyzer::DiskAnalyzerStore>,
) -> Result<disk_analyzer::DiskAnalysisReport, String> {
    let cancel = coordinator.0.start_new_generation();
    let cancel_for_scan = Arc::clone(&cancel);
    let root = disk_analyzer::resolve_analysis_target(&target)?;
    let (report, tracked_files) = tauri::async_runtime::spawn_blocking(move || {
        disk_analyzer::analyze_directory(&root, &cancel_for_scan)
    })
    .await
    .map_err(|err| format!("Échec de l'analyse d'espace disque : {err}"))?;
    let still_current = !cancel.load(Ordering::Relaxed);
    Ok(store.register(report, &tracked_files, still_current))
}

#[tauri::command]
fn cancel_disk_analysis(coordinator: State<'_, DiskAnalyzerCoordinator>) {
    coordinator.0.cancel_active();
}

#[tauri::command]
async fn open_analyzed_file_location(
    file_id: String,
    store: State<'_, disk_analyzer::DiskAnalyzerStore>,
) -> Result<(), String> {
    let entry = store
        .get(&file_id)
        .ok_or_else(|| "Fichier introuvable dans la dernière analyse.".to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        disk_analyzer::open_analyzed_file_location(&entry.path)
    })
    .await
    .map_err(|err| format!("Échec d'ouverture de l'emplacement : {err}"))?
}

#[tauri::command]
async fn trash_analyzed_file(
    file_id: String,
    store: State<'_, disk_analyzer::DiskAnalyzerStore>,
) -> Result<(), String> {
    let entry = store
        .get(&file_id)
        .ok_or_else(|| "Fichier introuvable dans la dernière analyse.".to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        disk_analyzer::trash_analyzed_file_verified(&entry.path, entry.size_bytes)
    })
    .await
    .map_err(|err| format!("Échec d'envoi vers la Corbeille : {err}"))??;
    store.remove(&file_id);
    Ok(())
}

#[tauri::command]
async fn find_duplicate_files(
    app: AppHandle,
    targets: Vec<String>,
    options: duplicates::DuplicateSearchOptions,
    coordinator: State<'_, DuplicateSearchCoordinator>,
) -> Result<duplicates::DuplicateReport, String> {
    let options = options.normalized()?;
    let cancel = coordinator.0.start_new_generation();
    tauri::async_runtime::spawn_blocking(move || {
        let roots = duplicates::resolve_roots(&targets)?;
        let outcome = duplicates::find_duplicates(&roots, &options, &cancel, &|progress| {
            let _ = app.emit(DUPLICATE_PROGRESS_EVENT, progress);
        });
        Ok(app.state::<duplicates::DuplicateStore>().register(outcome))
    })
    .await
    .map_err(|err| format!("Échec de la recherche de doublons : {err}"))?
}

#[tauri::command]
fn cancel_duplicate_search(coordinator: State<'_, DuplicateSearchCoordinator>) {
    coordinator.0.cancel_active();
}

#[tauri::command]
async fn open_duplicate_location(app: AppHandle, file_id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = app
            .state::<duplicates::DuplicateStore>()
            .path_of(&file_id)
            .ok_or_else(|| "Fichier absent de la dernière recherche.".to_string())?;
        disk_analyzer::open_analyzed_file_location(&path)
    })
    .await
    .map_err(|err| format!("Échec d'ouverture de l'emplacement : {err}"))?
}

#[tauri::command]
async fn trash_duplicate_files(
    app: AppHandle,
    file_ids: Vec<String>,
) -> Result<duplicates::TrashDuplicatesReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<duplicates::DuplicateStore>()
            .trash(&file_ids, disk_analyzer::trash_analyzed_file)
    })
    .await
    .map_err(|err| format!("Échec d'envoi vers la Corbeille : {err}"))?
}

#[tauri::command]
async fn read_temperatures() -> Result<temperatures::TemperaturesReport, String> {
    tauri::async_runtime::spawn_blocking(|| {
        temperatures::build_temperatures_report(
            &temperatures::SystemTemperatureProvider,
            now_unix_ms(),
        )
    })
    .await
    .map_err(|err| format!("Échec de lecture des températures : {err}"))
}

#[tauri::command]
async fn discover_installed_packages(
    store: State<'_, InventoryStore>,
) -> Result<PackageDiscoveryReport, String> {
    let installed = store.all();
    tauri::async_runtime::spawn_blocking(move || {
        system_package_manager().discover_installed(&installed)
    })
    .await
    .map_err(|err| format!("Échec de la découverte des paquets installés : {err}"))
}

#[tauri::command]
async fn get_cached_inventory(
    app: AppHandle,
    store: State<'_, InventoryStore>,
) -> Result<Option<InventorySnapshot>, String> {
    let cache_path = resolve_cache_path(&app);
    let icon_cache_paths = resolve_icon_cache_paths(&app);
    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        let path = cache_path?;
        let mut snap = InventoryCache::load_from_path(&path).snapshot?;
        if let Some((dir, index)) = icon_cache_paths {
            IconCache::load(&dir, &index).apply_to(&mut snap.items);
        }
        Some(snap)
    })
    .await
    .map_err(|err| format!("Échec de lecture du cache : {err}"))?;

    if let Some(ref snap) = snapshot {
        store.replace_all(&snap.items);
    }

    Ok(snapshot)
}

/// Fournisseurs (eux-mêmes en parallèle), signaux d'usage et signaux de démarrage : trois
/// collectes indépendantes, limitées par les entrées-sorties, lancées en même temps.
/// Rend les éléments fusionnés, la durée de chaque phase et les deux jeux de signaux.
fn collect_inventory_parallel(
    custom_portable_dirs: &[String],
) -> (
    Vec<InstalledItem>,
    Vec<PhaseTiming>,
    usage::UsageSignals,
    Vec<startup::RawStartupSignal>,
) {
    std::thread::scope(|scope| {
        let usage_job = scope.spawn(|| {
            let started = Instant::now();
            let signals = usage::collect_local_usage_signals();
            (signals, PhaseTiming::since("usage_signals", started))
        });
        let startup_job = scope.spawn(|| {
            let started = Instant::now();
            let signals = startup::collect_local_startup_signals();
            (signals, PhaseTiming::since("startup_signals", started))
        });
        let (items, mut timings) = scanners::scan_all_installed_timed(custom_portable_dirs);
        let skipped = |name| PhaseTiming {
            name,
            elapsed_ms: 0,
        };
        let (usage_signals, usage_timing) = usage_job
            .join()
            .unwrap_or_else(|_| (Default::default(), skipped("usage_signals")));
        let (startup_signals, startup_timing) = startup_job
            .join()
            .unwrap_or_else(|_| (Vec::new(), skipped("startup_signals")));
        timings.push(usage_timing);
        timings.push(startup_timing);
        (items, timings, usage_signals, startup_signals)
    })
}

/// Une ligne par scan en mode debug (`npm run tauri dev`) : durée de chaque fournisseur et
/// de chaque phase, pour mesurer avant et après une optimisation.
fn log_scan_timings(
    total_ms: u64,
    item_count: usize,
    size_targets: usize,
    timings: &[PhaseTiming],
) {
    if cfg!(debug_assertions) {
        let phases: Vec<String> = timings
            .iter()
            .map(|t| format!("{}={}ms", t.name, t.elapsed_ms))
            .collect();
        eprintln!(
            "[mokuro] scan {total_ms} ms, {item_count} éléments, {size_targets} dossiers à mesurer : {}",
            phases.join(" ")
        );
    }
}

/// Extrait les icônes nouvelles ou périmées, transmet les chemins qui ont changé, puis nettoie
/// le cache. Un nouveau scan interrompt l'extraction ; ce qui est déjà extrait est conservé.
fn refresh_icons(
    app: &AppHandle,
    scan_id: u64,
    icon_dir: &Path,
    index_path: &Path,
    candidates: Vec<IconTarget>,
    live_ids: &[String],
    cancel: Arc<AtomicBool>,
) {
    let Ok(_guard) = ICON_CACHE_LOCK.lock() else {
        return;
    };
    // Relu sous le verrou : la tâche du scan précédent a pu le compléter entre-temps.
    let cache = IconCache::load(icon_dir, index_path);
    let bytes_before = cache.total_bytes();
    let now_ms = now_unix_ms();

    let ready: Vec<ItemIconUpdate> = candidates
        .iter()
        .filter_map(|target| {
            let path = cache.cached_path(&target.id)?;
            (target.known_path.as_ref() != Some(&path)).then(|| ItemIconUpdate {
                id: target.id.clone(),
                icon_cache_path: path,
            })
        })
        .collect();
    let targets: Vec<IconTarget> = candidates
        .into_iter()
        .filter(|target| cache.needs_extraction(target, now_ms))
        .collect();
    let total = targets.len();

    let emit = |updates: Vec<ItemIconUpdate>, completed: usize| {
        let _ = app.emit(
            ICON_EVENT_NAME,
            IconUpdateBatch {
                scan_id,
                updates,
                completed,
                total,
                done: completed >= total,
            },
        );
    };
    if !ready.is_empty() || total == 0 {
        emit(ready, 0);
    }

    let cache = Mutex::new(cache);
    if total > 0 {
        let pending: Mutex<Vec<ItemIconUpdate>> = Mutex::new(Vec::new());
        extract_icons_parallel(
            targets,
            icon_dir.to_path_buf(),
            scanners::steam::detect_steam_root_paths(),
            Arc::clone(&cancel),
            |target, extracted, completed, _| {
                if let Ok(mut cache) = cache.lock() {
                    cache.record(target, extracted.as_ref(), now_ms);
                }
                let updates = pending
                    .lock()
                    .map(|mut batch| {
                        if let Some(icon) = extracted {
                            batch.push(ItemIconUpdate {
                                id: target.id.clone(),
                                icon_cache_path: icon.icon_cache_path,
                            });
                        }
                        if batch.len() >= ICON_BATCH_FLUSH || completed == total {
                            std::mem::take(&mut *batch)
                        } else {
                            Vec::new()
                        }
                    })
                    .unwrap_or_default();
                if !updates.is_empty() || completed == total {
                    emit(updates, completed);
                }
            },
        );
    }

    let Ok(mut cache) = cache.into_inner() else {
        return;
    };
    if !cancel.load(Ordering::Relaxed) {
        cache.cleanup(live_ids, MAX_ICON_CACHE_BYTES, now_ms);
        if cfg!(debug_assertions) {
            eprintln!(
                "[mokuro] icônes : {total} extractions, {} fichiers, {} Ko -> {} Ko",
                cache.file_count(),
                bytes_before / 1024,
                cache.total_bytes() / 1024,
            );
        }
    }
    if let Err(err) = cache.save()
        && cfg!(debug_assertions)
    {
        eprintln!("[mokuro] {err}");
    }
}

#[tauri::command]
async fn list_scan_history(app: AppHandle) -> Result<Vec<history::HistorySummary>, String> {
    let Some(path) = resolve_history_path(&app) else {
        return Ok(Vec::new());
    };
    tauri::async_runtime::spawn_blocking(move || history::summaries(&path))
        .await
        .map_err(|err| format!("Lecture de l'historique : {err}"))
}

#[tauri::command]
async fn get_scan_history_snapshot(
    app: AppHandle,
    scanned_at_ms: u64,
) -> Result<Option<history::HistorySnapshot>, String> {
    let Some(path) = resolve_history_path(&app) else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move || history::find(&path, scanned_at_ms))
        .await
        .map_err(|err| format!("Lecture de l'historique : {err}"))
}

/// Fin d'un scan : historique et résumé du widget macOS, avec les tailles mesurées pendant le scan.
struct ScanOutputs {
    history_path: Option<PathBuf>,
    /// `Some` sur macOS seulement : le widget n'existe pas ailleurs.
    widget_dir: Option<PathBuf>,
    settings_path: Option<PathBuf>,
}

impl ScanOutputs {
    fn resolve(app: &AppHandle) -> Self {
        Self {
            history_path: resolve_history_path(app),
            widget_dir: resolve_widget_dir(app),
            settings_path: resolve_settings_path(app),
        }
    }

    fn record(
        &self,
        mut snapshot: history::HistorySnapshot,
        measured: Vec<(String, u64, SizeSource)>,
    ) {
        let by_id: HashMap<String, (u64, SizeSource)> = measured
            .into_iter()
            .map(|(id, size, source)| (id, (size, source)))
            .collect();
        for item in &mut snapshot.items {
            if let Some((size, source)) = by_id.get(&item.id) {
                item.size_bytes = Some(*size);
                item.size_source = *source;
            }
        }

        if let Some(dir) = self.widget_dir.as_deref() {
            let privacy_mode = self
                .settings_path
                .as_deref()
                .map(MokuroSettings::load_from_path)
                .unwrap_or_default()
                .privacy_mode;
            if let Err(err) = widget_summary::record_scan(dir, &snapshot, privacy_mode)
                && cfg!(debug_assertions)
            {
                eprintln!("[mokuro] {err}");
            }
        }

        if let Some(path) = self.history_path.as_deref()
            && let Err(err) = history::record(path, snapshot)
            && cfg!(debug_assertions)
        {
            eprintln!("[mokuro] {err}");
        }
    }
}

#[tauri::command]
async fn scan_installed_programs(
    app: AppHandle,
    coordinator: State<'_, ScanCoordinator>,
    store: State<'_, InventoryStore>,
    scan_id: u64,
) -> Result<InventorySnapshot, String> {
    let cancel_flag = coordinator.start_new_generation();
    let superseded = Arc::clone(&cancel_flag);
    let cache_path = resolve_cache_path(&app);
    let cache_path_for_bg = cache_path.clone();
    let settings_path = resolve_settings_path(&app);
    let icon_cache_paths = resolve_icon_cache_paths(&app);
    let icon_cache_paths_for_bg = icon_cache_paths.clone();
    let app_for_alert = app.clone();

    let (snapshot, size_targets, icon_candidates) =
        tauri::async_runtime::spawn_blocking(move || {
            let start = Instant::now();
            let now_ms = now_unix_ms();

            let cache = cache_path
                .as_deref()
                .map(InventoryCache::load_from_path)
                .unwrap_or_default();

            let settings = settings_path
                .as_deref()
                .map(MokuroSettings::load_from_path)
                .unwrap_or_default();

            let (mut items, mut timings, usage_signals, startup_signals) =
                collect_inventory_parallel(&settings.custom_portable_dirs);
            timings.push(PhaseTiming::since("collect_total", start));

            let enrich_started = Instant::now();
            usage::enrich_items_with_usage(&mut items, &usage_signals, true);
            #[cfg(target_os = "macos")]
            mac_startup::enrich_items(&mut items, &startup_signals);
            #[cfg(not(target_os = "macos"))]
            startup::enrich_items_with_startup(&mut items, &startup_signals);
            cache.apply_cached_sizes(&mut items, now_ms);
            if let Some((dir, index)) = icon_cache_paths {
                IconCache::load(&dir, &index).apply_to(&mut items);
            }

            // Un dossier partagé par plusieurs éléments n'est mesuré qu'une fois.
            let (targets, shared) = dedupe_size_targets(
                items
                    .iter()
                    .filter(|item| needs_disk_measurement(item))
                    .filter_map(|item| {
                        item.install_location.as_ref().map(|path| SizeTarget {
                            id: item.id.clone(),
                            path: path.clone(),
                        })
                    })
                    .collect(),
            );

            let icon_candidates: Vec<IconTarget> = items
                .iter()
                .filter(|item| {
                    item.steam_app_id.is_some()
                        || item.display_icon.is_some()
                        || item.install_location.is_some()
                })
                .map(|item| IconTarget {
                    id: item.id.clone(),
                    name: item.name.clone(),
                    version: item.version.clone(),
                    steam_app_id: item.steam_app_id,
                    display_icon: item.display_icon.clone(),
                    install_location: item.install_location.clone(),
                    known_path: item.icon_cache_path.clone(),
                })
                .collect();

            timings.push(PhaseTiming::since("enrich_and_cache", enrich_started));
            let scan_duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
            log_scan_timings(scan_duration_ms, items.len(), targets.len(), &timings);
            let drives = collect_local_drive_volumes();
            let alert_state = app_for_alert.state::<disk_alerts::DiskAlertState>();
            disk_alerts::check_and_notify(
                &app_for_alert,
                &alert_state,
                &drives,
                &settings.disk_alerts,
            );
            let snapshot = InventorySnapshot {
                items,
                drives,
                scanned_at_ms: now_ms,
                scan_duration_ms,
            };

            if let Some(path) = cache_path.as_deref()
                && !superseded.load(Ordering::Relaxed)
            {
                let _ = update_cache_file(path, |cache| {
                    // Fin d'un scan d'inventaire complet : oublier les dossiers disparus.
                    cache.purge_missing_dirs();
                    cache.snapshot = Some(snapshot.clone());
                });
            }

            (snapshot, (targets, shared), icon_candidates)
        })
        .await
        .map_err(|err| format!("Échec de la tâche de scan : {err}"))?;

    // Un scan plus récent a pris la suite : ne pas remplacer son inventaire par celui-ci.
    if cancel_flag.load(Ordering::Relaxed) {
        return Ok(snapshot);
    }

    store.replace_all(&snapshot.items);
    let (targets, shared) = size_targets;
    let scan_outputs = ScanOutputs::resolve(&app);
    let history_snapshot = history::HistorySnapshot::from_inventory(&snapshot);

    if let Some((icon_dir, icon_index_path)) = icon_cache_paths_for_bg {
        let app_icons = app.clone();
        let cancel_icons = Arc::clone(&cancel_flag);
        let live_ids: Vec<String> = snapshot.items.iter().map(|item| item.id.clone()).collect();
        tauri::async_runtime::spawn_blocking(move || {
            refresh_icons(
                &app_icons,
                scan_id,
                &icon_dir,
                &icon_index_path,
                icon_candidates,
                &live_ids,
                cancel_icons,
            );
        });
    }

    if !targets.is_empty() {
        let app_bg = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let total = targets.len();
            let pending_batch: Mutex<Vec<ItemSizeUpdate>> = Mutex::new(Vec::new());
            let measured_sizes: Mutex<Vec<(String, u64, SizeSource)>> = Mutex::new(Vec::new());
            // Mesures pas encore écrites dans le cache, et date de la dernière écriture.
            let pending_cache: Mutex<(Vec<MeasuredSize>, Instant)> =
                Mutex::new((Vec::new(), Instant::now()));
            let flush_cache = |force: bool| {
                let Some(path) = cache_path_for_bg.as_deref() else {
                    return;
                };
                let to_write = {
                    let Ok(mut pending) = pending_cache.lock() else {
                        return;
                    };
                    let due = force
                        || pending.0.len() >= SIZE_CACHE_FLUSH_EVERY
                        || pending.1.elapsed() >= SIZE_CACHE_FLUSH_INTERVAL;
                    if !due || pending.0.is_empty() {
                        return;
                    }
                    pending.1 = Instant::now();
                    std::mem::take(&mut pending.0)
                };
                let now_ms = now_unix_ms();
                let _ =
                    update_cache_file(path, |cache| cache.apply_measurements(&to_write, now_ms));
            };

            let _ = app_bg.emit(
                SIZE_EVENT_NAME,
                SizeUpdateBatch {
                    scan_id,
                    updates: Vec::new(),
                    completed: 0,
                    total,
                    done: false,
                },
            );

            measure_targets_parallel(
                targets,
                Arc::clone(&cancel_flag),
                |measured, completed, total_count| {
                    if let Some(m) = measured {
                        for m in fan_out_measurement(m, &shared) {
                            if let Ok(mut batch) = pending_batch.lock() {
                                batch.push(ItemSizeUpdate {
                                    id: m.id.clone(),
                                    size_bytes: m.size_bytes,
                                    size_source: m.size_source,
                                });
                            }
                            if let Ok(mut sizes) = measured_sizes.lock() {
                                sizes.push((m.id.clone(), m.size_bytes, m.size_source));
                            }
                            if let Ok(mut pending) = pending_cache.lock() {
                                pending.0.push(m);
                            }
                        }
                        flush_cache(false);
                    }

                    let should_flush = completed == total_count
                        || pending_batch
                            .lock()
                            .map(|b| b.len() >= SIZE_BATCH_FLUSH)
                            .unwrap_or(false);

                    if should_flush {
                        let updates = pending_batch
                            .lock()
                            .map(|mut b| std::mem::take(&mut *b))
                            .unwrap_or_default();

                        let _ = app_bg.emit(
                            SIZE_EVENT_NAME,
                            SizeUpdateBatch {
                                scan_id,
                                updates,
                                completed,
                                total: total_count,
                                done: completed >= total_count,
                            },
                        );
                    }
                },
            );

            // Même après une annulation, les mesures terminées sont valides : on les garde
            // pour que le scan suivant ne les recalcule pas.
            flush_cache(true);

            // Un scan interrompu n'a pas de tailles complètes : il n'entre pas dans l'historique.
            if !cancel_flag.load(Ordering::Relaxed) {
                scan_outputs.record(
                    history_snapshot,
                    measured_sizes.into_inner().unwrap_or_default(),
                );
                mini_window::notify_summary_changed(&app_bg);
            }
        });
    } else {
        let app_bg = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            scan_outputs.record(history_snapshot, Vec::new());
            mini_window::notify_summary_changed(&app_bg);
        });
        let _ = app.emit(
            SIZE_EVENT_NAME,
            SizeUpdateBatch {
                scan_id,
                updates: Vec::new(),
                completed: 0,
                total: 0,
                done: true,
            },
        );
    }

    Ok(snapshot)
}

// Commandes asynchrones : créer une fenêtre depuis une commande synchrone bloque sous Windows.
#[tauri::command]
async fn toggle_mini_window(app: AppHandle) -> Result<bool, String> {
    mini_window::toggle(&app)
}

/// État de l'accès complet au disque de macOS (MOK-55), sans jamais rien demander.
#[tauri::command]
fn get_full_disk_access() -> full_disk_access::FullDiskAccess {
    full_disk_access::detect()
}

/// Ouvre la page de Réglages Système où l'utilisateur accorde lui-même cet accès.
#[tauri::command]
async fn open_full_disk_access_settings() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(full_disk_access::open_settings)
        .await
        .map_err(|e| format!("Impossible d'ouvrir Réglages Système : {e}"))?
}

#[tauri::command]
fn is_mini_window_open(app: AppHandle) -> bool {
    mini_window::is_open(&app)
}

#[tauri::command]
async fn get_mini_summary(app: AppHandle) -> Result<mini_window::MiniSummary, String> {
    let widget_dir = resolve_widget_dir(&app);
    let settings_path = resolve_settings_path(&app);
    let app_for_bg = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let disk_alerts = settings_path
            .as_deref()
            .map(MokuroSettings::load_from_path)
            .unwrap_or_default()
            .disk_alerts;
        let (summary, volumes) = mini_window::load_summary(widget_dir.as_deref(), &disk_alerts);
        let state = app_for_bg.state::<disk_alerts::DiskAlertState>();
        disk_alerts::check_and_notify(&app_for_bg, &state, &volumes, &disk_alerts);
        summary
    })
    .await
    .map_err(|err| format!("Lecture du résumé : {err}"))
}

#[tauri::command]
async fn list_startup_entries(
    store: State<'_, Arc<startup_manager::StartupManagerStore>>,
) -> Result<startup_manager::StartupManagerReport, String> {
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        startup_manager::list_managed_startup_entries(&store)
    })
    .await
    .map_err(|err| format!("Échec de lecture des éléments au démarrage : {err}"))
}

#[tauri::command]
async fn toggle_startup_entry(
    store: State<'_, Arc<startup_manager::StartupManagerStore>>,
    id: String,
    enable: bool,
) -> Result<startup_manager::StartupToggleResult, String> {
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        startup_manager::toggle_startup_entry(&store, &id, enable)
    })
    .await
    .map_err(|err| format!("Échec de modification de l'élément au démarrage : {err}"))?
}

#[tauri::command]
async fn open_macos_login_items_settings() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(startup_manager::open_macos_login_items_settings)
        .await
        .map_err(|err| format!("Impossible d'ouvrir les Réglages Système : {err}"))?
}

#[tauri::command]
async fn get_autostart_status() -> Result<autostart::AutostartStatus, String> {
    tauri::async_runtime::spawn_blocking(autostart::get_autostart_status)
        .await
        .map_err(|err| format!("Impossible de lire le statut du démarrage automatique : {err}"))?
}

#[tauri::command]
async fn set_autostart_enabled(
    app: AppHandle,
    enable: bool,
) -> Result<autostart::AutostartStatus, String> {
    let settings_path = resolve_settings_path(&app);
    tauri::async_runtime::spawn_blocking(move || {
        let start_minimized = settings_path
            .as_deref()
            .map(MokuroSettings::load_from_path)
            .unwrap_or_default()
            .start_minimized;
        autostart::set_autostart_enabled(enable, start_minimized)
    })
    .await
    .map_err(|err| format!("Impossible de modifier le démarrage automatique : {err}"))?
}

#[tauri::command]
async fn scan_registry_audit(
    app: AppHandle,
    store: State<'_, Arc<registry_audit::RegistryAuditStore>>,
) -> Result<registry_audit::RegistryAuditReport, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Dossier de données introuvable : {err}"))?;
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        registry_audit::scan_registry_audit(&store, &app_data_dir)
    })
    .await
    .map_err(|err| format!("Échec de l'audit du Registre : {err}"))
}

#[tauri::command]
async fn clean_registry_entries(
    app: AppHandle,
    store: State<'_, Arc<registry_audit::RegistryAuditStore>>,
    ids: Vec<String>,
) -> Result<registry_audit::RegistryCleanResult, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Dossier de données introuvable : {err}"))?;
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        registry_audit::clean_registry_entries(&store, &app_data_dir, &ids)
    })
    .await
    .map_err(|err| format!("Échec du nettoyage du Registre : {err}"))?
}

#[tauri::command]
async fn open_registry_backups_dir(app: AppHandle) -> Result<(), String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Dossier de données introuvable : {err}"))?;
    tauri::async_runtime::spawn_blocking(move || {
        registry_audit::open_registry_backups_dir(&app_data_dir)
    })
    .await
    .map_err(|err| format!("Impossible d'ouvrir le dossier de sauvegardes : {err}"))?
}

#[tauri::command]
async fn restore_registry_backup(app: AppHandle, file_name: String) -> Result<(), String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Dossier de données introuvable : {err}"))?;
    tauri::async_runtime::spawn_blocking(move || {
        registry_audit::restore_registry_backup(&app_data_dir, &file_name)
    })
    .await
    .map_err(|err| format!("Impossible de lancer la restauration .reg : {err}"))?
}

#[tauri::command]
async fn list_restore_points(
    store: State<'_, Arc<restore_points::RestorePointStore>>,
    elevate: Option<bool>,
) -> Result<restore_points::RestorePointsReport, String> {
    let store = Arc::clone(&store);
    let elevate = elevate.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        restore_points::list_restore_points(&store, elevate)
    })
    .await
    .map_err(|err| format!("Échec de lecture des points de restauration : {err}"))?
}

#[tauri::command]
async fn create_restore_point(
    description: String,
) -> Result<restore_points::RestorePointActionResult, String> {
    tauri::async_runtime::spawn_blocking(move || restore_points::create_restore_point(&description))
        .await
        .map_err(|err| format!("Échec de création du point de restauration : {err}"))?
}

#[tauri::command]
async fn delete_restore_point(
    store: State<'_, Arc<restore_points::RestorePointStore>>,
    sequence_number: u32,
) -> Result<restore_points::RestorePointActionResult, String> {
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        restore_points::delete_restore_point(&store, sequence_number)
    })
    .await
    .map_err(|err| format!("Échec de suppression du point de restauration : {err}"))?
}

#[tauri::command]
async fn open_system_protection_settings() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(restore_points::open_system_protection_settings)
        .await
        .map_err(|err| format!("Impossible d'ouvrir la Protection du système : {err}"))?
}

#[tauri::command]
async fn read_system_activity(
    monitor: State<'_, Arc<system_activity::SystemActivityMonitor>>,
) -> Result<system_activity::SystemActivitySnapshot, String> {
    let monitor = Arc::clone(&monitor);
    tauri::async_runtime::spawn_blocking(move || system_activity::read_system_activity(&monitor))
        .await
        .map_err(|err| format!("Échec de lecture de l'activité système : {err}"))?
}

#[tauri::command]
async fn show_main_window(app: AppHandle) -> Result<(), String> {
    mini_window::show_main_window(&app)
}

/// Drapeaux de persistance de la fenêtre principale (MOK-62) : taille, position et état maximisé,
/// sans `VISIBLE`, `FULLSCREEN` ni `DECORATIONS` (ne restaure jamais une fenêtre cachée ou minimisée).
fn window_state_flags() -> tauri_plugin_window_state::StateFlags {
    use tauri_plugin_window_state::StateFlags;
    StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED
}

/// Boucle légère d'arrière-plan (MOK-123) : vérifie périodiquement si l'option
/// « scan quotidien en arrière-plan » est active et enregistre au plus un point par 24 h
/// dans l'historique sans jamais ouvrir la fenêtre.
fn spawn_daily_background_scan_loop(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(60));
        loop {
            let runtime = app.state::<tray::TrayRuntimeState>();
            if runtime.is_quitting() {
                break;
            }
            if runtime.daily_scan_enabled()
                && let Some(history_path) = resolve_history_path(&app)
            {
                let last_ms = history::summaries(&history_path)
                    .first()
                    .map(|s| s.scanned_at_ms);
                let now_ms = now_unix_ms();
                if tray::should_run_daily_scan(last_ms, now_ms) {
                    let settings = resolve_settings_path(&app)
                        .as_deref()
                        .map(MokuroSettings::load_from_path)
                        .unwrap_or_default();
                    let cache_path = resolve_cache_path(&app);
                    let cache = cache_path
                        .as_deref()
                        .map(InventoryCache::load_from_path)
                        .unwrap_or_default();
                    let started = Instant::now();
                    let (mut items, _, usage_signals, startup_signals) =
                        collect_inventory_parallel(&settings.custom_portable_dirs);
                    usage::enrich_items_with_usage(&mut items, &usage_signals, true);
                    #[cfg(target_os = "macos")]
                    mac_startup::enrich_items(&mut items, &startup_signals);
                    #[cfg(not(target_os = "macos"))]
                    startup::enrich_items_with_startup(&mut items, &startup_signals);
                    cache.apply_cached_sizes(&mut items, now_ms);
                    let drives = collect_local_drive_volumes();
                    let alert_state = app.state::<disk_alerts::DiskAlertState>();
                    disk_alerts::check_and_notify(
                        &app,
                        &alert_state,
                        &drives,
                        &settings.disk_alerts,
                    );
                    let snapshot = InventorySnapshot {
                        items,
                        drives,
                        scanned_at_ms: now_ms,
                        scan_duration_ms: started.elapsed().as_millis() as u64,
                    };
                    if let Some(path) = cache_path.as_deref() {
                        let _ = update_cache_file(path, |c| {
                            c.purge_missing_dirs();
                            c.snapshot = Some(snapshot.clone());
                        });
                    }
                    app.state::<InventoryStore>().replace_all(&snapshot.items);
                    let history_snap = history::HistorySnapshot::from_inventory(&snapshot);
                    ScanOutputs::resolve(&app).record(history_snap, Vec::new());
                    mini_window::notify_summary_changed(&app);
                }
            }
            std::thread::sleep(Duration::from_secs(15 * 60));
        }
    });
}

pub fn run() {
    tauri::Builder::default()
        // Instance unique (MOK-38) : enregistré en premier afin qu'une seconde ouverture
        // ramène la fenêtre existante au premier plan sans concurrence sur le cache ni les actions.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Err(err) = mini_window::show_main_window(app)
                && cfg!(debug_assertions)
            {
                eprintln!("[mokuro] single-instance: {err}");
            }
        }))
        .manage(tray::TrayRuntimeState::default())
        .manage(disk_alerts::DiskAlertState::default())
        .manage(ScanCoordinator::default())
        .manage(OrphanScanCoordinator::default())
        .manage(FootprintScanCoordinator::default())
        .manage(PackageUpgradeCoordinator::default())
        .manage(DiskAnalyzerCoordinator::default())
        .manage(InventoryStore::default())
        .manage(OrphanStore::default())
        .manage(PackageUpdateStore::default())
        .manage(disk_analyzer::DiskAnalyzerStore::default())
        .manage(DuplicateSearchCoordinator::default())
        .manage(duplicates::DuplicateStore::default())
        .manage(VirtualizationScanCoordinator::default())
        .manage(VirtualizationStore::default())
        .manage(SavesRestorePlanStore::default())
        .manage(Arc::new(startup_manager::StartupManagerStore::default()))
        .manage(Arc::new(registry_audit::RegistryAuditStore::default()))
        .manage(Arc::new(restore_points::RestorePointStore::default()))
        .manage(Arc::new(system_activity::SystemActivityMonitor::default()))
        // Boîtes de dialogue ouvertes côté Rust seulement : aucune permission `dialog:` n'est
        // accordée au WebView, qui ne peut donc pas en ouvrir lui-même.
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_filename("window-state.json")
                .with_state_flags(window_state_flags())
                .build(),
        )
        .on_window_event(tray::handle_window_event)
        .setup(|app| {
            let settings = resolve_settings_path(app.handle())
                .as_deref()
                .map(MokuroSettings::load_from_path)
                .unwrap_or_default();
            app.state::<tray::TrayRuntimeState>()
                .apply_settings(&settings);
            if let Err(err) = tray::sync_tray_icon(app.handle())
                && cfg!(debug_assertions)
            {
                eprintln!("[mokuro] tray setup: {err}");
            }
            let launched_minimized = tray::is_minimized_launch_arg(std::env::args());
            if launched_minimized
                && settings.tray_icon_enabled
                && let Some(win) = app.get_webview_window("main")
            {
                let _ = win.hide();
            }
            spawn_daily_background_scan_loop(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            get_settings,
            add_portable_dir,
            remove_portable_dir,
            set_privacy_mode,
            update_tray_settings,
            update_disk_alerts_config,
            export_anonymized_inventory,
            open_item_location,
            inspect_item_uninstall,
            execute_item_uninstall,
            get_item_footprint,
            get_game_saves,
            archive_game_saves,
            prepare_restore_game_saves,
            execute_restore_game_saves,
            scan_orphan_leftovers,
            cancel_orphan_scan,
            open_orphan_location,
            archive_orphan_leftover,
            trash_orphan_leftover,
            list_orphan_archives,
            restore_orphan_archive,
            open_orphan_backups_dir,
            list_registry_backups,
            verify_item_signature,
            cancel_item_signature,
            measure_item_size_full,
            check_package_updates,
            upgrade_package,
            cancel_package_upgrade,
            open_package_upgrade_log,
            list_installed_drivers,
            check_driver_updates,
            open_windows_update_optional,
            scan_virtualization,
            cancel_virtualization_scan,
            open_virtualization_location,
            delete_virtualization_item,
            scan_system_clean,
            execute_system_clean,
            scan_browser_clean,
            execute_browser_clean,
            close_browser,
            list_browser_extensions,
            open_browser,
            pick_disk_analyzer_folder,
            analyze_disk_space,
            cancel_disk_analysis,
            open_analyzed_file_location,
            trash_analyzed_file,
            find_duplicate_files,
            cancel_duplicate_search,
            open_duplicate_location,
            trash_duplicate_files,
            list_startup_entries,
            toggle_startup_entry,
            open_macos_login_items_settings,
            get_autostart_status,
            set_autostart_enabled,
            scan_registry_audit,
            clean_registry_entries,
            open_registry_backups_dir,
            restore_registry_backup,
            list_restore_points,
            create_restore_point,
            delete_restore_point,
            open_system_protection_settings,
            read_system_activity,
            read_temperatures,
            discover_installed_packages,
            get_cached_inventory,
            scan_installed_programs,
            list_scan_history,
            get_scan_history_snapshot,
            toggle_mini_window,
            is_mini_window_open,
            get_mini_summary,
            show_main_window,
            get_full_disk_access,
            open_full_disk_access_settings
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|_app, _event| {
            // Clic sur l'icône du Dock : la mini-fenêtre peut être la seule encore ouverte.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event
                && let Err(err) = mini_window::show_main_window(_app)
                && cfg!(debug_assertions)
            {
                eprintln!("[mokuro] {err}");
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_info_returns_package_metadata() {
        let info = build_app_info();
        assert_eq!(info.name, "mokuro");
        assert!(!info.version.is_empty());
        assert!(!info.platform.is_empty());
    }

    #[test]
    fn window_state_flags_persist_size_position_and_maximized_only() {
        use tauri_plugin_window_state::StateFlags;
        let flags = window_state_flags();
        assert!(flags.contains(StateFlags::SIZE));
        assert!(flags.contains(StateFlags::POSITION));
        assert!(flags.contains(StateFlags::MAXIMIZED));
        assert!(!flags.contains(StateFlags::VISIBLE));
        assert!(!flags.contains(StateFlags::FULLSCREEN));
        assert!(!flags.contains(StateFlags::DECORATIONS));
    }

    /// Tauri refuse à l'exécution toute commande absente de `build.rs` ou des capabilities :
    /// la compilation et les tests frontend ne voient pas cet oubli.
    #[test]
    fn every_ipc_command_is_declared_and_allowed() {
        let handler = include_str!("lib.rs")
            .split_once("tauri::generate_handler![")
            .and_then(|(_, rest)| rest.split_once(']'))
            .map(|(list, _)| list)
            .expect("generate_handler! présent");
        let build_script = include_str!("../build.rs");
        let allowed: Vec<serde_json::Value> = [
            include_str!("../capabilities/default.json"),
            include_str!("../capabilities/mini.json"),
        ]
        .into_iter()
        .flat_map(|json| {
            let capability: serde_json::Value =
                serde_json::from_str(json).expect("capability JSON valide");
            capability["permissions"]
                .as_array()
                .expect("permissions")
                .clone()
        })
        .collect();

        let commands: Vec<&str> = handler
            .split(',')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .collect();
        assert!(commands.contains(&"scan_installed_programs"));

        for command in commands {
            assert!(
                build_script.contains(&format!("\"{command}\"")),
                "`{command}` absente de build.rs"
            );
            let permission = format!("allow-{}", command.replace('_', "-"));
            assert!(
                allowed.iter().any(|p| p.as_str() == Some(&permission)),
                "`{permission}` absente de capabilities/"
            );
        }
    }
}
