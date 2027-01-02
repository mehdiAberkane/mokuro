import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AppInfo,
  AuthenticodeInfo,
  AutostartStatus,
  BrowserCleanExecutionReport,
  BrowserCleanReport,
  BrowserExtensionsReport,
  CloseBrowserResult,
  DiskAlertsConfig,
  DiskAnalysisReport,
  DriversInventoryReport,
  DriverUpdatesReport,
  DuplicateProgress,
  DuplicateReport,
  DuplicateSearchOptions,
  TrashDuplicatesReport,
  HistorySnapshot,
  HistorySummary,
  IconUpdateBatch,
  InventorySnapshot,
  GameSaves,
  SavesArchiveResult,
  SavesRestorePlan,
  SavesRestoreResult,
  ItemFootprint,
  ItemSizeUpdate,
  MokuroSettings,
  OrphanArchiveInfo,
  OrphanArchiveResult,
  OrphanRestoreResult,
  OrphanScanReport,
  SizeUpdateBatch,
  StartupManagerReport,
  StartupToggleResult,
  SystemActivitySnapshot,
  SystemCleanExecutionReport,
  SystemCleanReport,
  TemperaturesReport,
  UninstallFinishedEvent,
  UninstallPlan,
  PackageDiscoveryReport,
  PackageUpdatesReport,
  PackageUpgradeResult,
  RegistryAuditReport,
  RegistryBackupInfo,
  RegistryCleanResult,
  RestorePointActionResult,
  RestorePointsReport,
  VirtualizationReport,
} from "../types/inventory";

export async function fetchAppInfo(): Promise<AppInfo> {
  return invoke<AppInfo>("get_app_info");
}

export async function getSettings(): Promise<MokuroSettings> {
  return invoke<MokuroSettings>("get_settings");
}

export async function addPortableDir(path: string): Promise<MokuroSettings> {
  return invoke<MokuroSettings>("add_portable_dir", { path });
}

export async function removePortableDir(path: string): Promise<MokuroSettings> {
  return invoke<MokuroSettings>("remove_portable_dir", { path });
}

export async function setPrivacyMode(enabled: boolean): Promise<MokuroSettings> {
  return invoke<MokuroSettings>("set_privacy_mode", { enabled });
}

export async function updateTraySettings(params: {
  trayIconEnabled: boolean;
  closeToTray: boolean;
  startMinimized: boolean;
  dailyBackgroundScan: boolean;
}): Promise<MokuroSettings> {
  return invoke<MokuroSettings>("update_tray_settings", params);
}

export async function updateDiskAlertsConfig(
  config: DiskAlertsConfig,
): Promise<MokuroSettings> {
  return invoke<MokuroSettings>("update_disk_alerts_config", { config });
}

export async function exportAnonymizedInventory(): Promise<string> {
  return invoke<string>("export_anonymized_inventory");
}

export async function openItemLocation(itemId: string): Promise<void> {
  return invoke<void>("open_item_location", { itemId });
}

export async function inspectItemUninstall(itemId: string): Promise<UninstallPlan> {
  return invoke<UninstallPlan>("inspect_item_uninstall", { itemId });
}

/** Lance le plan confirmé : le jeton garantit que la commande est celle qui a été affichée. */
export async function executeItemUninstall(itemId: string, planToken: string): Promise<void> {
  return invoke<void>("execute_item_uninstall", { itemId, planToken });
}

export async function getItemFootprint(itemId: string): Promise<ItemFootprint> {
  return invoke<ItemFootprint>("get_item_footprint", { itemId });
}

export async function getGameSaves(itemId: string): Promise<GameSaves> {
  return invoke<GameSaves>("get_game_saves", { itemId });
}

/** Ouvre le choix du dossier côté système ; `null` si l'utilisateur annule. */
export async function archiveGameSaves(itemId: string): Promise<SavesArchiveResult | null> {
  return invoke<SavesArchiveResult | null>("archive_game_saves", { itemId });
}

/** Étape 1 (MOK-97) : ouvre le choix de l'archive et retourne l'aperçu validé sans écrire ; `null` si annulé. */
export async function prepareRestoreGameSaves(itemId: string): Promise<SavesRestorePlan | null> {
  return invoke<SavesRestorePlan | null>("prepare_restore_game_saves", { itemId });
}

/** Étape 2 (MOK-97) : exécute le plan de restauration confirmé via son jeton à usage unique. */
export async function executeRestoreGameSaves(
  itemId: string,
  planToken: string,
): Promise<SavesRestoreResult> {
  return invoke<SavesRestoreResult>("execute_restore_game_saves", { itemId, planToken });
}

export async function scanOrphanLeftovers(): Promise<OrphanScanReport> {
  return invoke<OrphanScanReport>("scan_orphan_leftovers");
}

export async function cancelOrphanScan(): Promise<void> {
  return invoke<void>("cancel_orphan_scan");
}

export async function openOrphanLocation(orphanId: string): Promise<void> {
  return invoke<void>("open_orphan_location", { orphanId });
}

export async function archiveOrphanLeftover(orphanId: string): Promise<OrphanArchiveResult> {
  return invoke<OrphanArchiveResult>("archive_orphan_leftover", { orphanId });
}

export async function listOrphanArchives(): Promise<OrphanArchiveInfo[]> {
  return invoke<OrphanArchiveInfo[]>("list_orphan_archives");
}

export async function restoreOrphanArchive(fileName: string): Promise<OrphanRestoreResult> {
  return invoke<OrphanRestoreResult>("restore_orphan_archive", { fileName });
}

export async function openOrphanBackupsDir(): Promise<void> {
  return invoke<void>("open_orphan_backups_dir");
}

export async function listRegistryBackups(): Promise<RegistryBackupInfo[]> {
  return invoke<RegistryBackupInfo[]>("list_registry_backups");
}

export async function trashOrphanLeftover(orphanId: string): Promise<void> {
  return invoke<void>("trash_orphan_leftover", { orphanId });
}

/** Mesure complète (sans limite de temps ni de fichiers) d'un élément mesuré partiellement. */
export async function measureItemSizeFull(itemId: string): Promise<ItemSizeUpdate> {
  return invoke<ItemSizeUpdate>("measure_item_size_full", { itemId });
}

/**
 * `online` autorise Windows à télécharger les listes de révocation, et macOS à demander à Apple si
 * l'application est notarisée. Sinon, rien ne passe par le réseau.
 */
export async function verifyItemSignature(
  itemId: string,
  online = false,
): Promise<AuthenticodeInfo> {
  return invoke<AuthenticodeInfo>("verify_item_signature", { itemId, online });
}

/** Arrête la vérification de signature en cours pour cet élément (fiche fermée ou changée). */
export async function cancelItemSignature(itemId: string): Promise<void> {
  await invoke("cancel_item_signature", { itemId });
}

export async function checkPackageUpdates(): Promise<PackageUpdatesReport> {
  return invoke<PackageUpdatesReport>("check_package_updates");
}

export async function upgradePackage(
  packageId: string,
  acceptAgreements = false,
): Promise<PackageUpgradeResult> {
  return invoke<PackageUpgradeResult>("upgrade_package", {
    packageId,
    acceptAgreements,
  });
}

export async function cancelPackageUpgrade(): Promise<void> {
  return invoke<void>("cancel_package_upgrade");
}

export async function openPackageUpgradeLog(logPath: string): Promise<void> {
  return invoke<void>("open_package_upgrade_log", { logPath });
}

export async function listInstalledDrivers(): Promise<DriversInventoryReport> {
  return invoke<DriversInventoryReport>("list_installed_drivers");
}

export async function checkDriverUpdates(): Promise<DriverUpdatesReport> {
  return invoke<DriverUpdatesReport>("check_driver_updates");
}

export async function openWindowsUpdateOptional(): Promise<void> {
  return invoke<void>("open_windows_update_optional");
}

export async function scanVirtualization(customDirs: string[]): Promise<VirtualizationReport> {
  return invoke<VirtualizationReport>("scan_virtualization", { customDirs });
}

export async function cancelVirtualizationScan(): Promise<void> {
  return invoke<void>("cancel_virtualization_scan");
}

export async function openVirtualizationLocation(itemId: string): Promise<void> {
  return invoke<void>("open_virtualization_location", { itemId });
}

export async function deleteVirtualizationItem(itemId: string): Promise<string> {
  return invoke<string>("delete_virtualization_item", { itemId });
}

export async function scanSystemClean(): Promise<SystemCleanReport> {
  return invoke<SystemCleanReport>("scan_system_clean");
}

export async function executeSystemClean(
  categoryIds: string[],
): Promise<SystemCleanExecutionReport> {
  return invoke<SystemCleanExecutionReport>("execute_system_clean", { categoryIds });
}

export async function scanBrowserClean(): Promise<BrowserCleanReport> {
  return invoke<BrowserCleanReport>("scan_browser_clean");
}

export async function listBrowserExtensions(): Promise<BrowserExtensionsReport> {
  return invoke<BrowserExtensionsReport>("list_browser_extensions");
}

export async function openBrowser(browserId: string): Promise<void> {
  return invoke<void>("open_browser", { browserId });
}

export async function executeBrowserClean(
  categoryIds: string[],
  keepCookieDomains: string[],
): Promise<BrowserCleanExecutionReport> {
  return invoke<BrowserCleanExecutionReport>("execute_browser_clean", {
    categoryIds,
    keepCookieDomains,
  });
}

export async function closeBrowser(browserId: string): Promise<CloseBrowserResult> {
  return invoke<CloseBrowserResult>("close_browser", { browserId });
}

export async function pickDiskAnalyzerFolder(): Promise<string | null> {
  return invoke<string | null>("pick_disk_analyzer_folder");
}

export async function analyzeDiskSpace(target: string): Promise<DiskAnalysisReport> {
  return invoke<DiskAnalysisReport>("analyze_disk_space", { target });
}

export async function cancelDiskAnalysis(): Promise<void> {
  return invoke<void>("cancel_disk_analysis");
}

export async function openAnalyzedFileLocation(fileId: string): Promise<void> {
  return invoke<void>("open_analyzed_file_location", { fileId });
}

export async function trashAnalyzedFile(fileId: string): Promise<void> {
  return invoke<void>("trash_analyzed_file", { fileId });
}

export async function findDuplicateFiles(
  targets: string[],
  options: DuplicateSearchOptions,
): Promise<DuplicateReport> {
  return invoke<DuplicateReport>("find_duplicate_files", { targets, options });
}

export async function cancelDuplicateSearch(): Promise<void> {
  return invoke<void>("cancel_duplicate_search");
}

export async function openDuplicateLocation(fileId: string): Promise<void> {
  return invoke<void>("open_duplicate_location", { fileId });
}

export async function trashDuplicateFiles(fileIds: string[]): Promise<TrashDuplicatesReport> {
  return invoke<TrashDuplicatesReport>("trash_duplicate_files", { fileIds });
}

export async function listenDuplicateProgress(
  handler: (progress: DuplicateProgress) => void,
): Promise<UnlistenFn> {
  return listen<DuplicateProgress>("duplicates:progress", (event) => {
    handler(event.payload);
  });
}

export async function readTemperatures(): Promise<TemperaturesReport> {
  return invoke<TemperaturesReport>("read_temperatures");
}

export async function discoverInstalledPackages(): Promise<PackageDiscoveryReport> {
  return invoke<PackageDiscoveryReport>("discover_installed_packages");
}

export async function getCachedInventory(): Promise<InventorySnapshot | null> {
  return invoke<InventorySnapshot | null>("get_cached_inventory");
}

/** `scanId` revient dans chaque lot de tailles et d'icônes émis par ce scan. */
export async function scanInstalledPrograms(scanId: number): Promise<InventorySnapshot> {
  return invoke<InventorySnapshot>("scan_installed_programs", { scanId });
}

export async function listenSizeUpdates(
  handler: (batch: SizeUpdateBatch) => void,
): Promise<UnlistenFn> {
  return listen<SizeUpdateBatch>("inventory:sizes-updated", (event) => {
    handler(event.payload);
  });
}

export async function listenIconUpdates(
  handler: (batch: IconUpdateBatch) => void,
): Promise<UnlistenFn> {
  return listen<IconUpdateBatch>("inventory:icons-updated", (event) => {
    handler(event.payload);
  });
}

export async function listenUninstallFinished(
  handler: (event: UninstallFinishedEvent) => void,
): Promise<UnlistenFn> {
  return listen<UninstallFinishedEvent>("inventory:uninstall-finished", (event) => {
    handler(event.payload);
  });
}

export async function listenTrayNavigate(
  handler: (page: string) => void,
): Promise<UnlistenFn> {
  return listen<string>("tray:navigate", (event) => {
    handler(event.payload);
  });
}

export async function listenTrayRescan(handler: () => void): Promise<UnlistenFn> {
  return listen<void>("tray:rescan", () => {
    handler();
  });
}

/** Résumés des scans enregistrés, du plus ancien au plus récent. */
export async function listScanHistory(): Promise<HistorySummary[]> {
  return invoke<HistorySummary[]>("list_scan_history");
}

export async function getScanHistorySnapshot(
  scannedAtMs: number,
): Promise<HistorySnapshot | null> {
  return invoke<HistorySnapshot | null>("get_scan_history_snapshot", { scannedAtMs });
}

export async function listStartupEntries(): Promise<StartupManagerReport> {
  return invoke<StartupManagerReport>("list_startup_entries");
}

export async function toggleStartupEntry(
  id: string,
  enable: boolean,
): Promise<StartupToggleResult> {
  return invoke<StartupToggleResult>("toggle_startup_entry", { id, enable });
}

export async function openMacosLoginItemsSettings(): Promise<void> {
  return invoke<void>("open_macos_login_items_settings");
}

export async function getAutostartStatus(): Promise<AutostartStatus> {
  return invoke<AutostartStatus>("get_autostart_status");
}

export async function setAutostartEnabled(enable: boolean): Promise<AutostartStatus> {
  return invoke<AutostartStatus>("set_autostart_enabled", { enable });
}

export async function scanRegistryAudit(): Promise<RegistryAuditReport> {
  return invoke<RegistryAuditReport>("scan_registry_audit");
}

export async function cleanRegistryEntries(ids: string[]): Promise<RegistryCleanResult> {
  return invoke<RegistryCleanResult>("clean_registry_entries", { ids });
}

export async function openRegistryBackupsDir(): Promise<void> {
  return invoke<void>("open_registry_backups_dir");
}

export async function restoreRegistryBackup(fileName: string): Promise<void> {
  return invoke<void>("restore_registry_backup", { fileName });
}

export async function listRestorePoints(elevate = false): Promise<RestorePointsReport> {
  return invoke<RestorePointsReport>("list_restore_points", { elevate });
}

export async function createRestorePoint(
  description: string,
): Promise<RestorePointActionResult> {
  return invoke<RestorePointActionResult>("create_restore_point", { description });
}

export async function deleteRestorePoint(
  sequenceNumber: number,
): Promise<RestorePointActionResult> {
  return invoke<RestorePointActionResult>("delete_restore_point", { sequenceNumber });
}

export async function openSystemProtectionSettings(): Promise<void> {
  return invoke<void>("open_system_protection_settings");
}

export async function readSystemActivity(): Promise<SystemActivitySnapshot> {
  return invoke<SystemActivitySnapshot>("read_system_activity");
}
