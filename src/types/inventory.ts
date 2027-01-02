export interface AppInfo {
  name: string;
  version: string;
  platform: string;
}

export type ItemKind = "program" | "game";

export type ItemSource =
  | "registry_hklm_64"
  | "registry_hklm_32"
  | "registry_hkcu"
  | "steam"
  | "launcher"
  | "scoop"
  | "chocolatey"
  | "cargo"
  | "portable"
  | "ms_store"
  | "mac_app"
  | "mac_app_store"
  | "homebrew_cask"
  | "homebrew_formula"
  | "other";

/** Façon dont un élément est désinstallé (`trash` et `brew` : portage macOS). */
export type UninstallMethod = "msiexec" | "steam_uri" | "executable" | "appx" | "trash" | "brew";

export type DiskThresholdUnit = "percent" | "gb";

export interface DiskAlertRule {
  enabled: boolean;
  unit: DiskThresholdUnit;
  /** Seuil minimal d'espace libre (en % ou en Go). */
  value: number;
}

export interface DiskAlertsConfig {
  enabled: boolean;
  defaultRule: DiskAlertRule;
  perVolume: Record<string, DiskAlertRule>;
}

export interface MokuroSettings {
  customPortableDirs: string[];
  privacyMode: boolean;
  trayIconEnabled?: boolean;
  closeToTray?: boolean;
  startMinimized?: boolean;
  dailyBackgroundScan?: boolean;
  diskAlerts?: DiskAlertsConfig;
}

export interface AutostartStatus {
  enabled: boolean;
  supported: boolean;
  scope: string;
  note: string | null;
}

export interface InstalledDriver {
  deviceName: string;
  deviceClass: string;
  manufacturer: string;
  driverVersion: string;
  driverDate: string | null;
  isSigned: boolean;
  signer: string | null;
}

export interface DriverUpdateCandidate {
  updateId: string;
  title: string;
  driverClass: string;
  driverManufacturer: string;
  driverModel: string;
  driverVerDate: string | null;
  isMandatory: boolean;
  maxDownloadBytes: number;
}

export interface DriversInventoryReport {
  supported: boolean;
  drivers: InstalledDriver[];
  totalCount: number;
  unsignedCount: number;
  scannedAtMs: number;
  error: string | null;
}

export interface DriverUpdatesReport {
  supported: boolean;
  updates: DriverUpdateCandidate[];
  checkedAtMs: number;
  error: string | null;
}

export type VirtualizationEngine =
  | "docker"
  | "vmware"
  | "virtualbox"
  | "hyperv_wsl"
  | "utm"
  | "parallels";

export type VirtualizationItemKind =
  | "vm"
  | "docker_image"
  | "docker_container"
  | "docker_disk";

export interface VirtualizationItem {
  id: string;
  engine: VirtualizationEngine;
  kind: VirtualizationItemKind;
  name: string;
  subtitle: string | null;
  sizeBytes: number;
  lastUsedDate: string | null;
  running: boolean;
  runningReason: string | null;
  path: string | null;
  canOpenLocation: boolean;
  canDelete: boolean;
  deleteMode: string;
}

export interface DockerStatus {
  installed: boolean;
  cliAvailable?: boolean;
  daemonRunning: boolean;
  diskPath: string | null;
  diskSizeBytes: number | null;
  note: string | null;
}

export type SkippedSourceReason =
  | "full_disk_access_required"
  | "permission_denied"
  | "read_error";

export interface SkippedVirtualizationSource {
  label: string;
  path: string;
  reason: SkippedSourceReason;
  detail: string;
}

export interface VirtualizationReport {
  items: VirtualizationItem[];
  totalBytes: number;
  docker: DockerStatus;
  customDirs: string[];
  skippedSources?: SkippedVirtualizationSource[];
  scannedAtMs: number;
  cancelled: boolean;
}

export interface UninstallPlan {
  executable: string;
  args: string[];
  workingDir: string;
  method: UninstallMethod;
  /** Conservés le temps de la transition vers `method`. */
  isMsiexec: boolean;
  isSteamUri: boolean;
  /** Empreinte de l'élément et de la commande, exigée à l'exécution. */
  token: string;
  /** Signature du désinstalleur ; `null` pour msiexec (binaire de Windows). */
  signatureStatus: SignatureStatus | null;
  signer: string | null;
  warnings: string[];
}

export type FootprintCategory =
  | "appdata_roaming"
  | "appdata_local"
  | "program_data"
  | "my_games"
  | "steam_shadercache"
  | "mac_application_support"
  | "mac_caches"
  | "mac_preferences"
  | "mac_containers"
  | "mac_group_containers"
  | "mac_saved_state"
  | "mac_logs"
  | "mac_http_storages"
  | "mac_webkit";

export interface CompanionDir {
  category: FootprintCategory;
  label: string;
  path: string;
  sizeBytes: number;
}

export interface ItemFootprint {
  itemId: string;
  installBytes: number | null;
  companionDirs: CompanionDir[];
  companionTotalBytes: number;
  combinedTotalBytes: number;
  /** Des dossiers n'ont pas pu être lus : les totaux sont des minimums. */
  partial?: boolean;
}

/** Accès complet au disque de macOS (MOK-55). */
export type FullDiskAccess = "not_applicable" | "granted" | "denied" | "unknown";

export type OrphanConfidence = "high" | "medium" | "low";

export type SaveLocation =
  | "my_games"
  | "saved_games"
  | "appdata_local_low"
  | "appdata_roaming"
  | "steam_userdata";

export interface SaveFolder {
  location: SaveLocation;
  label: string;
  path: string;
  sizeBytes: number;
  lastModifiedDate: string | null;
  /** Sûreté de la correspondance entre le dossier et le jeu. */
  confidence: OrphanConfidence;
  reason: string;
  containsSensitiveFiles: boolean;
}

export interface SavesArchiveResult {
  archivePath: string;
  foldersArchived: number;
  filesArchived: number;
  archiveBytes: number;
}

export interface SavesRestoreTargetPreview {
  location: SaveLocation;
  targetPath: string;
  filesCount: number;
  sizeBytes: number;
  willSetAsideExisting: boolean;
}

export interface SavesRestorePlan {
  token: string;
  itemId: string;
  gameName: string;
  archivePath: string;
  folders: SavesRestoreTargetPreview[];
  totalFiles: number;
  totalBytes: number;
}

export interface SavesRestoreResult {
  foldersRestored: number;
  filesRestored: number;
  /** Dossiers déjà présents, renommés à côté plutôt qu'écrasés. */
  setAside: string[];
}

export interface GameSaves {
  itemId: string;
  folders: SaveFolder[];
  totalBytes: number;
  /** `true` si Steam synchronise ce jeu en ligne ; `null` si inconnu. */
  steamCloud: boolean | null;
}

export interface OrphanLeftover {
  id: string;
  name: string;
  category: FootprintCategory;
  path: string;
  sizeBytes: number;
  lastModifiedDate: string | null;
  inactiveDays: number | null;
  confidence: OrphanConfidence;
  reason: string;
  probableSaves?: boolean;
  containsSensitiveFiles?: boolean;
}

export interface OrphanScanReport {
  items: OrphanLeftover[];
  totalBytes: number;
  highConfidenceCount: number;
  /** Dossiers que le système a refusé de laisser lire (ni vides, ni comptés). */
  unreadablePaths?: string[];
  scannedAtMs: number;
  cancelled?: boolean;
}

export interface OrphanArchiveResult {
  archivePath: string;
  filesArchived: number;
  archiveBytes: number;
}

export interface OrphanArchiveInfo {
  fileName: string;
  path: string;
  sizeBytes: number;
  createdAt: string | null;
  name: string;
  originalPath: string | null;
  filesArchived: number | null;
  canRestore: boolean;
}

export interface OrphanRestoreResult {
  restoredPath: string;
  filesRestored: number;
  setAside: string | null;
}

export type SignatureStatus = "valid" | "unsigned" | "invalid" | "unavailable";

export interface AuthenticodeInfo {
  itemId: string;
  binaryPath: string | null;
  status: SignatureStatus;
  signer: string | null;
  /** Faux quand Windows n'a pas pu vérifier la révocation (liste hors ligne absente du cache). */
  revocationChecked: boolean;
  /** Signature trouvée dans un catalogue de Windows plutôt que dans le fichier. */
  viaCatalog: boolean;
  detail: string;
  /** Provenance de la signature, sur macOS seulement. */
  mac?: MacSignature;
}

export interface MacSignature {
  distribution: "apple" | "app_store" | "developer_id" | "ad_hoc" | "other";
  teamId: string | null;
  /** `null` quand la notarisation ne s'applique pas. */
  notarized: boolean | null;
}

/** Gestionnaire de paquets qui a produit un rapport (MOK-45). */
export type PackageManagerKind = "winget" | "homebrew";

export interface PackageUpdate {
  name: string;
  packageId: string;
  currentVersion: string;
  availableVersion: string;
  source: string;
  matchedItemId: string | null;
}

export interface PackageUpdatesReport {
  manager: PackageManagerKind;
  managerAvailable: boolean;
  updates: PackageUpdate[];
  skippedCount?: number;
  checkedAtMs: number;
  indexUpdatedAtMs?: number | null;
  indexWarning?: string | null;
  error: string | null;
}

export interface PackageUpgradeResult {
  packageId: string;
  success: boolean;
  message: string;
  logPath?: string | null;
}

export type SensorKind = "cpu" | "gpu" | "disk" | "battery" | "motherboard" | "other";

export type ThermalLevel = "normal" | "warm" | "critical";

export interface TemperatureSensor {
  id: string;
  label: string;
  kind: SensorKind;
  celsius: number;
  level: ThermalLevel;
}

export interface TemperaturesReport {
  sensors: TemperatureSensor[];
  /** Tous les capteurs, quand `sensors` n'en est qu'un résumé (macOS). Vide sinon. */
  details: TemperatureSensor[];
  sampledAtMs: number;
  note: string | null;
}

export type SizeSource =
  | "disk_exact"
  | "disk_partial"
  | "steam_manifest"
  | "registry_estimated"
  | "unknown";

export type StartupImpact = "none" | "active" | "disabled";

export interface StartupEntry {
  name: string;
  source: string;
  command: string;
  enabled: boolean;
  /** Lancé à la demande ou à heure fixe, pas à l'ouverture de session (macOS). */
  onDemand?: boolean;
  /** Commun à plusieurs applications du même éditeur (macOS). */
  shared?: boolean;
}

export interface InstalledItem {
  id: string;
  name: string;
  kind: ItemKind;
  source: ItemSource;
  publisher: string | null;
  version: string | null;
  installLocation: string | null;
  drive: string | null;
  sizeBytes: number | null;
  sizeSource: SizeSource;
  installDate: string | null;
  /** Date de la version en place, sur macOS : une application copiée hier peut être ancienne. */
  versionDate?: string | null;
  lastUsedAt: string | null;
  uninstallString: string | null;
  displayIcon: string | null;
  iconCachePath?: string | null;
  steamAppId: number | null;
  startupImpact?: StartupImpact;
  startupEntries?: StartupEntry[];
  /** Interface seulement : absent du scan précédent enregistré dans l'historique. */
  isNewSinceLastScan?: boolean;
}

/** Élément tel qu'enregistré dans l'historique des scans (sans chemin). */
export interface HistoryItem {
  id: string;
  name: string;
  version: string | null;
  kind: ItemKind;
  source: ItemSource;
  drive: string | null;
  sizeBytes: number | null;
  sizeSource: SizeSource;
}

export interface HistorySnapshot {
  scannedAtMs: number;
  items: HistoryItem[];
}

export interface HistorySummary {
  scannedAtMs: number;
  itemCount: number;
  totalBytes: number;
  bytesByDrive: Record<string, number>;
  gamesBytes: number;
  programsBytes: number;
  storeBytes: number;
}

export interface DriveVolumeInfo {
  drive: string;
  totalBytes: number;
  freeBytes: number;
  usedBytes: number;
}

export interface InventorySnapshot {
  items: InstalledItem[];
  drives?: DriveVolumeInfo[];
  scannedAtMs: number;
  scanDurationMs: number;
}

export interface ItemSizeUpdate {
  id: string;
  sizeBytes: number;
  sizeSource: SizeSource;
}

export interface SizeUpdateBatch {
  scanId: number;
  updates: ItemSizeUpdate[];
  completed: number;
  total: number;
  done: boolean;
}

export interface ItemIconUpdate {
  id: string;
  iconCachePath: string;
}

export interface IconUpdateBatch {
  scanId: number;
  updates: ItemIconUpdate[];
  completed: number;
  total: number;
  done: boolean;
}

export interface UninstallFinishedEvent {
  itemId: string;
  itemName: string;
  exitCode: number | null;
}

export interface SizeScanProgress {
  completed: number;
  total: number;
  active: boolean;
}

export type ScanState = "idle" | "scanning" | "ready" | "error";

export interface DiscoveredPackage {
  packageIdentifier: string;
  source: string;
  matchedItemId: string | null;
}

/** Une ligne de `Brewfile` (macOS). */
export interface BrewfileEntry {
  kind: "brew" | "cask" | "mas";
  name: string;
  masId: number | null;
}

export interface CaskSuggestion {
  token: string;
  homepage: string | null;
}

export interface BrewfileHints {
  /** Par identifiant d'élément de l'inventaire. */
  entries: Record<string, BrewfileEntry>;
  /** Casks qui installent une application posée à la main : proposés, jamais ajoutés d'office. */
  suggestions: Record<string, CaskSuggestion>;
}

export interface PackageDiscoveryReport {
  manager: PackageManagerKind;
  managerAvailable: boolean;
  packages: DiscoveredPackage[];
  matchedByItemId: Record<string, string>;
  /** Présent sur macOS seulement. */
  brewfile?: BrewfileHints;
  checkedAtMs: number;
  error: string | null;
}

export type CleanCategoryGroup = "system" | "dev";

export interface CleanSampleEntry {
  name: string;
  sizeBytes: number;
  isDir: boolean;
}

export interface CleanCategorySummary {
  id: string;
  group: CleanCategoryGroup;
  label: string;
  description: string;
  path: string;
  sizeBytes: number;
  fileCount: number;
  available: boolean;
  requiresAdmin: boolean;
  defaultSelected: boolean;
  sampleEntries: CleanSampleEntry[];
}

export interface SystemCleanReport {
  categories: CleanCategorySummary[];
  totalBytes: number;
  totalFiles: number;
  scannedAtMs: number;
  runningAsAdmin?: boolean;
}

export interface CleanCategoryExecution {
  id: string;
  label: string;
  freedBytes: number;
  removedCount: number;
  skippedCount: number;
  error: string | null;
}

export interface SystemCleanExecutionReport {
  results: CleanCategoryExecution[];
  totalFreedBytes: number;
  totalRemovedCount: number;
  totalSkippedCount: number;
}

export type BrowserCleanCategoryKind = "cache" | "history" | "cookies";

export interface BrowserCategorySummary {
  id: string;
  browserId: string;
  kind: BrowserCleanCategoryKind;
  label: string;
  description: string;
  sizeBytes: number;
  fileCount: number;
  defaultSelected: boolean;
  note: string | null;
}

export interface BrowserSummary {
  id: string;
  name: string;
  isRunning: boolean;
  /** Processus actifs sans fenêtre visible (ex. Startup Boost / extensions en arrière-plan). */
  runningInBackground?: boolean;
  accessLimited: boolean;
  accessNote: string | null;
  profileCount: number;
  totalBytes: number;
  categories: BrowserCategorySummary[];
}

export interface CloseBrowserResult {
  browserId: string;
  browserName: string;
  closed: boolean;
  stillRunning: boolean;
}

export interface BrowserCleanReport {
  browsers: BrowserSummary[];
  totalBytes: number;
  scannedAtMs: number;
}

export type ExtensionSource =
  | "store"
  | "outside_store"
  | "external"
  | "policy"
  | "unpacked"
  | "app"
  | "unknown";

export interface BrowserExtension {
  key: string;
  extensionId: string;
  name: string;
  version: string | null;
  description: string | null;
  browserId: string;
  profileId: string;
  /** `null` : le navigateur ne donne pas l'information. */
  enabled: boolean | null;
  source: ExtensionSource;
  provider: string | null;
  unsigned: boolean;
  permissions: string[];
  allSites: boolean;
  hosts: string[];
  hostCount: number;
  permissionsKnown: boolean;
}

export interface ExtensionBrowser {
  id: string;
  name: string;
  accessDenied: boolean;
  profiles: { id: string; name: string }[];
  extensionsPage: string | null;
}

export interface BrowserExtensionsReport {
  browsers: ExtensionBrowser[];
  extensions: BrowserExtension[];
}

export interface BrowserCleanCategoryResult {
  id: string;
  label: string;
  freedBytes: number;
  removedCount: number;
  skippedCount: number;
  protectedDomains: string[];
  note: string | null;
}

export interface BrowserCleanExecutionReport {
  results: BrowserCleanCategoryResult[];
  totalFreedBytes: number;
  totalRemovedCount: number;
  totalSkippedCount: number;
}

export type FileTypeCategory = "video" | "archive" | "image" | "document" | "audio" | "other";

export interface FileCategoryStat {
  category: FileTypeCategory;
  label: string;
  totalBytes: number;
  fileCount: number;
  percent: number;
}

export interface AnalyzedFileEntry {
  id: string;
  name: string;
  path: string;
  sizeBytes: number;
  category: FileTypeCategory;
  modifiedDate: string | null;
  isPackage?: boolean;
  canTrash?: boolean;
}

export interface AnalyzedDirEntry {
  name: string;
  path: string;
  totalBytes: number;
  fileCount: number;
}

export interface DiskAnalysisReport {
  rootPath: string;
  totalBytes: number;
  totalFiles: number;
  skippedCount: number;
  truncated: boolean;
  cancelled: boolean;
  durationMs: number;
  categories: FileCategoryStat[];
  largestFiles: AnalyzedFileEntry[];
  largestDirs: AnalyzedDirEntry[];
}

export interface DuplicateSearchOptions {
  minSizeBytes: number;
  /** Vide : toutes les extensions. */
  extensions: string[];
  includeHidden: boolean;
}

export interface DuplicateFile {
  id: string;
  name: string;
  path: string;
  /** Au sein d'un groupe, deux fichiers de même valeur partagent leurs blocs sur le disque. */
  storageId: number;
  modifiedDate: string | null;
}

export interface DuplicateGroup {
  id: string;
  sizeBytes: number;
  reclaimableBytes: number;
  /** Du plus ancien au plus récent. */
  files: DuplicateFile[];
}

export interface DuplicateReport {
  roots: string[];
  groups: DuplicateGroup[];
  totalGroups: number;
  scannedFiles: number;
  skippedCount: number;
  truncated: boolean;
  cancelled: boolean;
  durationMs: number;
}

export interface DuplicateProgress {
  phase: "listing" | "comparing";
  scannedFiles: number;
  doneBytes: number;
  totalBytes: number;
}

export interface TrashDuplicatesReport {
  trashedIds: string[];
  failures: Array<{ fileId: string; name: string; reason: string }>;
}

export type StartupEntryKind =
  | "registry_run_hkcu"
  | "registry_run_hklm"
  | "registry_run32_hklm"
  | "startup_folder_user"
  | "startup_folder_common"
  | "scheduled_task"
  | "launch_agent_user"
  | "launch_agent_system"
  | "launch_daemon";

export interface ManagedStartupEntry {
  id: string;
  name: string;
  source: StartupEntryKind;
  scope: "user" | "system" | string;
  command: string;
  executablePath: string | null;
  enabled: boolean;
  onDemand: boolean;
  canToggle: boolean;
  requiresAdmin: boolean;
  protected: boolean;
  protectedReason: string | null;
  readonlyReason: string | null;
}

export interface StartupManagerReport {
  entries: ManagedStartupEntry[];
  platform: string;
  supportsLoginItemsShortcut: boolean;
  notes: string[];
}

export interface StartupToggleResult {
  id: string;
  name: string;
  enabled: boolean;
  message: string;
}

export type RegistryIssueCategory =
  | "uninstall_orphan"
  | "app_paths_orphan"
  | "mui_cache_orphan";

export interface RegistryAuditEntry {
  id: string;
  category: RegistryIssueCategory;
  categoryLabel: string;
  hive: string;
  keyPath: string;
  valueName: string | null;
  displayName: string;
  missingTarget: string;
  reason: string;
  requiresAdmin: boolean;
}

export interface RegistryBackupInfo {
  fileName: string;
  path: string;
  sizeBytes: number;
  createdAt: string | null;
}

export interface RegistryAuditReport {
  supported: boolean;
  entries: RegistryAuditEntry[];
  backupsDir: string;
  backups: RegistryBackupInfo[];
  scannedKeys: number;
  durationMs: number;
}

export interface RegistryCleanResult {
  backupPath: string;
  removedCount: number;
  errors: string[];
}

export interface RestorePointEntry {
  sequenceNumber: number;
  description: string;
  restorePointType: string;
  createdAt: string;
  locked: boolean;
  lockedReason: string | null;
}

export interface RestorePointsReport {
  supported: boolean;
  protectionEnabled: boolean;
  requiresElevation: boolean;
  entries: RestorePointEntry[];
  message: string | null;
}

export interface RestorePointActionResult {
  message: string;
}

export interface TopAppUsage {
  name: string;
  memoryBytes: number;
  cpuPercent: number | null;
  processCount: number;
}

export interface SystemActivitySnapshot {
  ramUsedBytes: number | null;
  ramTotalBytes: number | null;
  ramPercent: number | null;
  cpuPercent: number | null;
  swapUsedBytes: number | null;
  swapTotalBytes: number | null;
  topRam: TopAppUsage[];
  topCpu: TopAppUsage[];
  cpuReady: boolean;
  sampledAtMs: number;
}
