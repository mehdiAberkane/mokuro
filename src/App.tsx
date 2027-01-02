import { memo, useCallback, useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowDownToLine,
  CheckCircle2,
  Eye,
  Gamepad2,
  Package,
  PictureInPicture2,
  RefreshCw,
  Search,
  X,
} from "lucide-react";
import type { PageId } from "./types/navigation";
import type {
  AppInfo,
  DiskAlertsConfig,
  DriveVolumeInfo,
  HistorySnapshot,
  InstalledItem,
  ItemIconUpdate,
  ItemSizeUpdate,
  ScanState,
  SizeScanProgress,
} from "./types/inventory";
import {
  addPortableDir,
  exportAnonymizedInventory,
  fetchAppInfo,
  getCachedInventory,
  getScanHistorySnapshot,
  getSettings,
  listenIconUpdates,
  listenSizeUpdates,
  listenTrayNavigate,
  listenTrayRescan,
  listenUninstallFinished,
  listScanHistory,
  removePortableDir,
  scanInstalledPrograms,
  setPrivacyMode,
} from "./services/inventoryService";
import {
  anonymizeInstalledItems,
  anonymizeItemForExport,
  anonymizePathText,
} from "./utils/privacy";
import { isMacPlatform } from "./utils/platform";
import { FullDiskAccessBanner } from "./components/FullDiskAccessBanner";
import { useMiniWindow } from "./hooks/useMiniWindow";
import { createUpdateBatcher } from "./utils/updateBatcher";
import {
  DEFAULT_DISK_ALERTS_CONFIG,
  normalizeDiskAlertsConfig,
} from "./utils/diskAlerts";
import { newItemIds, previousScan } from "./utils/scanHistory";
import { clearSessionState } from "./hooks/useSessionState";
import {
  INITIAL_UPDATE_STATE,
  checkForAppUpdate,
  downloadAndInstallAppUpdate,
  relaunchApp,
  type PendingUpdateHandle,
  type UpdateState,
} from "./services/updaterService";
import { AppShell } from "./components/layout/AppShell";
import { CommandPalette, type PaletteCommand } from "./components/layout/CommandPalette";
import { PRIMARY_NAV, SETTINGS_NAV } from "./components/layout/navEntries";
import { foldText, matchGlobalShortcut, modifierLabel } from "./utils/shortcuts";
import { ItemDetailDrawer as ItemDetailDrawerView } from "./components/inventory/ItemDetailDrawer";
import { Button } from "./components/ui/Button";
import { ErrorBoundary } from "./components/ui/ErrorBoundary";
import { DashboardPage as DashboardPageView } from "./pages/DashboardPage";
import { ProgramsPage as ProgramsPageView } from "./pages/ProgramsPage";
import { GamesPage as GamesPageView } from "./pages/GamesPage";
import { StoragePage as StoragePageView } from "./pages/StoragePage";
import { LeftoversPage as LeftoversPageView } from "./pages/LeftoversPage";
import { UpdatesPage as UpdatesPageView } from "./pages/UpdatesPage";
import { ReinstallPackPage as ReinstallPackPageView } from "./pages/ReinstallPackPage";
import { SettingsPage } from "./pages/SettingsPage";
import { EvolutionPage } from "./pages/EvolutionPage";
import { HealthCheckPage } from "./pages/HealthCheckPage";
import { UninstallQueuePage } from "./pages/UninstallQueuePage";
import { SpaceAdvisorPage } from "./pages/SpaceAdvisorPage";
import { StartupPage } from "./pages/StartupPage";
import { ExtensionsPage } from "./pages/ExtensionsPage";
import { VirtualizationPage } from "./pages/VirtualizationPage";
import { SystemCleanPage } from "./pages/SystemCleanPage";
import { RestoreCenterPage } from "./pages/RestoreCenterPage";
import type { RestoreTargetRef } from "./utils/activityJournal";
import { useUninstallQueue } from "./hooks/useUninstallQueue";

// Une frappe dans la recherche ou l'ouverture du tiroir redessine App : les pages ne suivent
// que si leurs propres données changent.
const DashboardPage = memo(DashboardPageView);
const ProgramsPage = memo(ProgramsPageView);
const GamesPage = memo(GamesPageView);
const StoragePage = memo(StoragePageView);
const LeftoversPage = memo(LeftoversPageView);
const UpdatesPage = memo(UpdatesPageView);
const ReinstallPackPage = memo(ReinstallPackPageView);
const ItemDetailDrawer = memo(ItemDetailDrawerView);

/** Applique des mises à jour par id ; les éléments inchangés gardent la même référence. */
function applySizeUpdates(
  items: InstalledItem[],
  updatesById: Map<string, ItemSizeUpdate>,
): InstalledItem[] {
  return items.map((item) => {
    const update = updatesById.get(item.id);
    return update
      ? { ...item, sizeBytes: update.sizeBytes, sizeSource: update.sizeSource }
      : item;
  });
}

function applyIconUpdates(
  items: InstalledItem[],
  updatesById: Map<string, ItemIconUpdate>,
): InstalledItem[] {
  return items.map((item) => {
    const iconCachePath = updatesById.get(item.id)?.iconCachePath;
    return iconCachePath ? { ...item, iconCachePath } : item;
  });
}

/** Scan dont les résultats sont attendus ; tout ce qui vient d'un autre scan est ignoré. */
interface CurrentScan {
  id: number;
  /** Lots arrivés avant l'inventaire de ce scan, à appliquer avec lui ; `null` ensuite. */
  early: { sizes: Map<string, ItemSizeUpdate>; icons: Map<string, ItemIconUpdate> } | null;
}

const INITIAL_SIZE_PROGRESS: SizeScanProgress = {
  completed: 0,
  total: 0,
  active: false,
};

export default function App() {
  const [activePage, setActivePage] = useState<PageId>("dashboard");
  const [restoreHighlight, setRestoreHighlight] = useState<RestoreTargetRef | null>(null);
  const [searchQuery, setSearchQuery] = useState("");
  // Le champ suit la frappe ; les listes filtrent ensuite, en rendu interruptible.
  const deferredSearchQuery = useDeferredValue(searchQuery);
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [items, setItems] = useState<InstalledItem[]>([]);
  const [drives, setDrives] = useState<DriveVolumeInfo[]>([]);
  const [selectedItemId, setSelectedItemId] = useState<string | null>(null);
  const [autoInspectUninstall, setAutoInspectUninstall] = useState(false);
  const [scannedAtMs, setScannedAtMs] = useState<number | null>(null);
  const [scanDurationMs, setScanDurationMs] = useState<number | null>(null);
  const [scanState, setScanState] = useState<ScanState>("idle");
  const [scanError, setScanError] = useState<string | null>(null);
  // Scan précédent enregistré dans l'historique : sert à repérer les éléments nouveaux.
  const [previousSnapshot, setPreviousSnapshot] = useState<HistorySnapshot | null>(null);
  const [sizeProgress, setSizeProgress] = useState<SizeScanProgress>(INITIAL_SIZE_PROGRESS);
  const [portableDirs, setPortableDirs] = useState<string[]>([]);
  const [diskAlertsConfig, setDiskAlertsConfig] = useState<DiskAlertsConfig>(
    DEFAULT_DISK_ALERTS_CONFIG,
  );
  // Tant que le réglage n'est pas chargé (`null`), on masque les chemins pour éviter tout flash au démarrage (MOK-33).
  const [privacyModeSetting, setPrivacyModeState] = useState<boolean | null>(null);
  const privacyMode = privacyModeSetting ?? true;
  const [updateState, setUpdateState] = useState<UpdateState>(INITIAL_UPDATE_STATE);
  const [uninstallBanner, setUninstallBanner] = useState<{
    status: "running" | "done";
    itemName: string;
  } | null>(null);
  const pendingUpdateRef = useRef<PendingUpdateHandle | null>(null);
  const pendingUninstallRef = useRef<{
    itemId: string;
    itemName: string;
    startedAt: number;
    lastFocusScanAt: number;
  } | null>(null);

  const currentScanRef = useRef<CurrentScan>({ id: 0, early: null });

  // Un scan demandé pendant un autre le remplace : il peut porter de nouveaux réglages.
  const runScan = useCallback(async () => {
    // L'horloge évite de reprendre un identifiant déjà servi avant un rechargement de la page.
    const id = Math.max(currentScanRef.current.id + 1, Date.now());
    const early = { sizes: new Map(), icons: new Map() };
    currentScanRef.current = { id, early };
    setScanState("scanning");
    setScanError(null);
    setSizeProgress(INITIAL_SIZE_PROGRESS);
    try {
      const snapshot = await scanInstalledPrograms(id);
      if (currentScanRef.current.id !== id) return;
      currentScanRef.current = { id, early: null };
      setItems(applyIconUpdates(applySizeUpdates(snapshot.items, early.sizes), early.icons));
      setDrives(snapshot.drives ?? []);
      setScannedAtMs(snapshot.scannedAtMs);
      setScanDurationMs(snapshot.scanDurationMs);
      setScanState("ready");
    } catch (error) {
      if (currentScanRef.current.id !== id) return;
      setScanState("error");
      setScanError(error instanceof Error ? error.message : String(error));
    }
  }, []);

  const checkForUpdates = useCallback(async (manual: boolean) => {
    setUpdateState((prev) => ({
      ...prev,
      status: "checking",
      error: null,
      bannerDismissed: manual ? false : prev.bannerDismissed,
    }));

    try {
      const update = await checkForAppUpdate();
      if (update) {
        pendingUpdateRef.current = update;
        setUpdateState({
          status: "available",
          availableUpdate: {
            version: update.version,
            currentVersion: update.currentVersion,
            date: update.date,
            body: update.body,
          },
          downloadedBytes: 0,
          totalBytes: null,
          progressPercent: null,
          error: null,
          bannerDismissed: false,
        });
      } else {
        pendingUpdateRef.current = null;
        setUpdateState((prev) => ({
          ...prev,
          status: manual ? "up-to-date" : "idle",
          availableUpdate: null,
          error: null,
        }));
      }
    } catch (error) {
      if (!manual) {
        // Vérification silencieuse au démarrage : ne pas déranger hors-ligne ou en mode dev
        setUpdateState((prev) => ({ ...prev, status: "idle" }));
        return;
      }
      setUpdateState((prev) => ({
        ...prev,
        status: "error",
        error:
          error instanceof Error
            ? error.message
            : "Impossible de vérifier les mises à jour pour le moment.",
      }));
    }
  }, []);

  const installAvailableUpdate = useCallback(async () => {
    const handle = pendingUpdateRef.current;
    if (!handle) return;

    setUpdateState((prev) => ({
      ...prev,
      status: "downloading",
      downloadedBytes: 0,
      totalBytes: null,
      progressPercent: 0,
      error: null,
    }));

    let downloaded = 0;
    let total: number | null = null;

    try {
      await downloadAndInstallAppUpdate(handle, (event) => {
        if (event.event === "Started") {
          total = event.data.contentLength ?? null;
          setUpdateState((prev) => ({
            ...prev,
            status: "downloading",
            totalBytes: total,
            progressPercent: total ? 0 : null,
          }));
        } else if (event.event === "Progress") {
          downloaded += event.data.chunkLength;
          const pct = total && total > 0 ? Math.min(100, Math.round((downloaded / total) * 100)) : null;
          setUpdateState((prev) => ({
            ...prev,
            downloadedBytes: downloaded,
            progressPercent: pct,
          }));
        } else if (event.event === "Finished") {
          setUpdateState((prev) => ({
            ...prev,
            status: "installing",
            progressPercent: 100,
          }));
        }
      });

      await relaunchApp();
    } catch (error) {
      setUpdateState((prev) => ({
        ...prev,
        status: "error",
        error:
          error instanceof Error
            ? error.message
            : "Échec du téléchargement ou de l'installation de la mise à jour.",
      }));
    }
  }, []);

  useEffect(() => {
    let active = true;
    let unlistenSizes: (() => void) | null = null;
    let unlistenIcons: (() => void) | null = null;
    let unlistenUninstall: (() => void) | null = null;

    fetchAppInfo()
      .then((info) => {
        if (active) setAppInfo(info);
      })
      .catch(() => {
        // Hors contexte Tauri (ex. aperçu navigateur Vite)
      });

    getSettings()
      .then((settings) => {
        if (active) {
          setPortableDirs(settings.customPortableDirs);
          setPrivacyModeState(Boolean(settings.privacyMode));
          setDiskAlertsConfig(normalizeDiskAlertsConfig(settings.diskAlerts));
        }
      })
      .catch(() => {
        // Hors contexte Tauri : désactiver le masquage par défaut une fois le chargement échoué
        if (active) {
          setPrivacyModeState((prev) => (prev === null ? false : prev));
        }
      });

    // Pendant un scan, les lots arrivent en rafale : un rendu au plus toutes les 250 ms.
    let latestProgress: SizeScanProgress = INITIAL_SIZE_PROGRESS;
    const sizeBatcher = createUpdateBatcher<ItemSizeUpdate>((updatesById) => {
      setItems((prev) => applySizeUpdates(prev, updatesById));
      setSizeProgress(latestProgress);
    });
    const iconBatcher = createUpdateBatcher<ItemIconUpdate>((updatesById) => {
      setItems((prev) => applyIconUpdates(prev, updatesById));
    });

    listenSizeUpdates((batch) => {
      const { id, early } = currentScanRef.current;
      if (!active || batch.scanId !== id) return;

      const wasActive = latestProgress.active;
      latestProgress = {
        completed: batch.completed,
        total: batch.total,
        active: !batch.done && batch.total > 0,
      };
      if (early) {
        for (const update of batch.updates) early.sizes.set(update.id, update);
      } else {
        sizeBatcher.push(batch.updates);
      }

      // Début et fin du calcul affichés sans attendre le prochain regroupement.
      if (early || latestProgress.active !== wasActive || !latestProgress.active) {
        sizeBatcher.flush();
        setSizeProgress(latestProgress);
      }
    })
      .then((fn) => {
        if (active) {
          unlistenSizes = fn;
        } else {
          fn();
        }
      })
      .catch(() => {
        // Hors contexte Tauri : désactiver le masquage par défaut une fois le chargement échoué
        if (active) {
          setPrivacyModeState((prev) => (prev === null ? false : prev));
        }
      });

    listenIconUpdates((batch) => {
      const { id, early } = currentScanRef.current;
      if (!active || batch.scanId !== id || batch.updates.length === 0) return;

      if (early) {
        for (const update of batch.updates) early.icons.set(update.id, update);
        return;
      }
      iconBatcher.push(batch.updates);
      if (batch.done) iconBatcher.flush();
    })
      .then((fn) => {
        if (active) {
          unlistenIcons = fn;
        } else {
          fn();
        }
      })
      .catch(() => {
        // Hors contexte Tauri : désactiver le masquage par défaut une fois le chargement échoué
        if (active) {
          setPrivacyModeState((prev) => (prev === null ? false : prev));
        }
      });

    listenUninstallFinished((event) => {
      if (!active) return;
      pendingUninstallRef.current = null;
      setUninstallBanner({ status: "done", itemName: event.itemName });
      void runScan();
    })
      .then((fn) => {
        if (active) {
          unlistenUninstall = fn;
        } else {
          fn();
        }
      })
      .catch(() => {
        // Hors contexte Tauri : désactiver le masquage par défaut une fois le chargement échoué
        if (active) {
          setPrivacyModeState((prev) => (prev === null ? false : prev));
        }
      });

    // Secours pour les désinstalleurs détachés (Steam, UAC) : actualiser au retour sur la fenêtre
    const handleWindowFocus = () => {
      const pending = pendingUninstallRef.current;
      if (!active || !pending) return;
      const now = Date.now();
      if (now - pending.startedAt > 5 * 60 * 1000) {
        pendingUninstallRef.current = null;
        return;
      }
      if (now - pending.lastFocusScanAt < 3000) return;
      pending.lastFocusScanAt = now;
      void runScan();
    };
    window.addEventListener("focus", handleWindowFocus);

    getCachedInventory()
      .then((cached) => {
        if (active && cached && cached.items.length > 0) {
          setItems(cached.items);
          setDrives(cached.drives ?? []);
          setScannedAtMs(cached.scannedAtMs);
          setScanDurationMs(cached.scanDurationMs);
          setScanState("ready");
        }
      })
      .catch(() => {
        // Cache absent ou hors contexte Tauri
      })
      .finally(() => {
        if (active) {
          void runScan();
        }
      });

    // Vérification silencieuse de mise à jour quelques secondes après l'ouverture
    const updateTimer = window.setTimeout(() => {
      if (active) {
        void checkForUpdates(false);
      }
    }, 2500);

    return () => {
      active = false;
      sizeBatcher.cancel();
      iconBatcher.cancel();
      window.clearTimeout(updateTimer);
      window.removeEventListener("focus", handleWindowFocus);
      unlistenSizes?.();
      unlistenIcons?.();
      unlistenUninstall?.();
    };
  }, [runScan, checkForUpdates]);

  useEffect(() => {
    let active = true;
    let unlistenNav: (() => void) | null = null;
    let unlistenScan: (() => void) | null = null;
    listenTrayNavigate((page) => {
      if (!active) return;
      if (page === "updates") {
        setActivePage("updates");
      }
    })
      .then((fn) => {
        if (active) unlistenNav = fn;
        else fn();
      })
      .catch(() => {});
    listenTrayRescan(() => {
      if (!active) return;
      void runScan();
    })
      .then((fn) => {
        if (active) unlistenScan = fn;
        else fn();
      })
      .catch(() => {});
    return () => {
      active = false;
      unlistenNav?.();
      unlistenScan?.();
    };
  }, [runScan]);

  useEffect(() => {
    if (scannedAtMs === null) return;
    let active = true;
    listScanHistory()
      .then((history) => {
        const previous = previousScan(history, scannedAtMs);
        return previous === null ? null : getScanHistorySnapshot(previous);
      })
      .then((snapshot) => {
        if (active) setPreviousSnapshot(snapshot);
      })
      .catch(() => {
        // Historique illisible ou hors contexte Tauri : pas de pastille « Nouveau ».
      });
    return () => {
      active = false;
    };
  }, [scannedAtMs]);

  const displayItems = useMemo(() => {
    const visible = privacyMode ? anonymizeInstalledItems(items) : items;
    const fresh = previousSnapshot ? newItemIds(visible, previousSnapshot) : null;
    if (!fresh || fresh.size === 0) return visible;
    return visible.map((item) =>
      fresh.has(item.id) ? { ...item, isNewSinceLastScan: true } : item,
    );
  }, [items, privacyMode, previousSnapshot]);
  const programs = useMemo(
    () => displayItems.filter((item) => item.kind === "program"),
    [displayItems],
  );
  const games = useMemo(
    () => displayItems.filter((item) => item.kind === "game"),
    [displayItems],
  );
  const selectedItem = useMemo(
    () =>
      selectedItemId ? (displayItems.find((item) => item.id === selectedItemId) ?? null) : null,
    [displayItems, selectedItemId],
  );

  const handleTogglePrivacyMode = useCallback(() => {
    const next = !privacyMode;
    setPrivacyModeState(next);
    void setPrivacyMode(next).catch(() => {
      // Hors contexte Tauri
    });
  }, [privacyMode]);

  const handleExportAnonymizedJson = useCallback(async () => {
    try {
      return await exportAnonymizedInventory();
    } catch {
      return JSON.stringify(
        {
          items: items.map(anonymizeItemForExport),
          scannedAtMs,
          scanDurationMs,
        },
        null,
        2,
      );
    }
  }, [items, scannedAtMs, scanDurationMs]);

  const handleRefresh = useCallback(() => void runScan(), [runScan]);

  const handleCloseDrawer = useCallback(() => {
    setSelectedItemId(null);
    setAutoInspectUninstall(false);
  }, []);

  // « Réessayer » repart d'un état de page neuf : sinon la même donnée referait échouer le rendu.
  const handleErrorReset = useCallback(() => {
    clearSessionState();
    void runScan();
  }, [runScan]);

  const handleSelectItem = useCallback((item: InstalledItem) => {
    setAutoInspectUninstall(false);
    setSelectedItemId(item.id);
  }, []);

  const handleRequestUninstall = useCallback((item: InstalledItem) => {
    setAutoInspectUninstall(true);
    setSelectedItemId(item.id);
  }, []);

  const uninstallQueue = useUninstallQueue({
    onQueueCompleted: () => {
      void runScan();
    },
  });

  const handleBatchUninstall = useCallback(
    (selectedItems: InstalledItem[]) => {
      void uninstallQueue.prepareBatch(selectedItems);
      setActivePage("uninstall");
    },
    [uninstallQueue],
  );

  const handleItemSizeUpdated = useCallback((update: ItemSizeUpdate) => {
    setItems((prev) => applySizeUpdates(prev, new Map([[update.id, update]])));
  }, []);

  const handleUninstallStarted = useCallback((item: InstalledItem) => {
    const now = Date.now();
    pendingUninstallRef.current = {
      itemId: item.id,
      itemName: item.name,
      startedAt: now,
      lastFocusScanAt: now,
    };
    setUninstallBanner({ status: "running", itemName: item.name });
  }, []);

  const handleUninstallCompleted = useCallback(
    (item: InstalledItem) => {
      const wasPending = pendingUninstallRef.current?.itemId === item.id;
      pendingUninstallRef.current = null;
      setUninstallBanner({ status: "done", itemName: item.name });
      if (wasPending) {
        void runScan();
      }
    },
    [runScan],
  );

  const handleUninstallFailed = useCallback((item: InstalledItem) => {
    if (pendingUninstallRef.current?.itemId === item.id) {
      pendingUninstallRef.current = null;
    }
    setUninstallBanner((prev) =>
      prev && prev.status === "running" && prev.itemName === item.name ? null : prev,
    );
  }, []);

  const handleAddPortableDir = useCallback(
    async (path: string) => {
      const updated = await addPortableDir(path);
      setPortableDirs(updated.customPortableDirs);
      await runScan();
    },
    [runScan],
  );

  const handleRemovePortableDir = useCallback(
    async (path: string) => {
      const updated = await removePortableDir(path);
      setPortableDirs(updated.customPortableDirs);
      await runScan();
    },
    [runScan],
  );

  const isScanning = scanState === "scanning";

  // Mini-fenêtre toujours au premier plan disponible sur Windows (MOK-67) et macOS (MOK-70).
  const mini = useMiniWindow(true);

  const searchInputRef = useRef<HTMLInputElement>(null);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const openPalette = useCallback(() => setPaletteOpen(true), []);
  const closePalette = useCallback(() => setPaletteOpen(false), []);
  const focusSearch = useCallback(() => {
    searchInputRef.current?.focus();
    searchInputRef.current?.select();
  }, []);

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      const shortcut = matchGlobalShortcut(event);
      if (!shortcut) return;
      event.preventDefault();
      if (shortcut === "palette") {
        setPaletteOpen((open) => !open);
        return;
      }
      setPaletteOpen(false);
      if (shortcut === "search") focusSearch();
      // F5 et Ctrl+R ne rechargent jamais la page, même pendant un scan.
      else if (!isScanning) void runScan();
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [focusSearch, isScanning, runScan]);

  const paletteCommands = useMemo<PaletteCommand[]>(() => {
    const mod = modifierLabel();
    return [
      ...[...PRIMARY_NAV, SETTINGS_NAV].map((entry) => ({
        id: `page:${entry.id}`,
        label: entry.label,
        group: "Aller à",
        icon: entry.icon,
        run: () => setActivePage(entry.id),
      })),
      {
        id: "action:rescan",
        label: "Rafraîchir l'inventaire",
        group: "Actions",
        icon: RefreshCw,
        shortcut: "F5",
        keywords: "scan rescanner analyser",
        run: () => {
          if (!isScanning) void runScan();
        },
      },
      {
        id: "action:search",
        label: "Rechercher dans l'inventaire",
        group: "Actions",
        icon: Search,
        shortcut: `${mod} F`,
        run: focusSearch,
      },
      {
        id: "action:privacy",
        label: privacyMode ? "Désactiver le mode Confidentialité" : "Activer le mode Confidentialité",
        group: "Actions",
        icon: Eye,
        keywords: "capture anonymiser masquer",
        run: handleTogglePrivacyMode,
      },
      ...(mini
        ? [
            {
              id: "action:mini-window",
              label: mini.open ? "Fermer la mini-fenêtre" : "Ouvrir la mini-fenêtre",
              group: "Actions",
              icon: PictureInPicture2,
              keywords: "widget premier plan compact",
              run: mini.onToggle,
            },
          ]
        : []),
    ];
  }, [focusSearch, handleTogglePrivacyMode, isScanning, mini, privacyMode, runScan]);

  const paletteEntries = useCallback(
    (query: string): PaletteCommand[] => {
      const folded = foldText(query);
      const matches: PaletteCommand[] = [];
      for (const item of displayItems) {
        if (!foldText(`${item.name} ${item.publisher ?? ""}`).includes(folded)) continue;
        matches.push({
          id: `item:${item.id}`,
          label: item.name,
          group: "Éléments",
          icon: item.kind === "game" ? Gamepad2 : Package,
          run: () => handleSelectItem(item),
        });
        if (matches.length === 8) break;
      }
      return matches;
    },
    [displayItems, handleSelectItem],
  );

  const showUpdateBanner =
    updateState.availableUpdate !== null &&
    !updateState.bannerDismissed &&
    activePage !== "settings";

  const renderPage = () => {
    switch (activePage) {
      case "dashboard":
        return (
          <DashboardPage
            items={displayItems}
            drives={drives}
            diskAlertsConfig={diskAlertsConfig}
            onNavigate={setActivePage}
            scannedAtMs={scannedAtMs}
            scanDurationMs={scanDurationMs}
            scanState={scanState}
            sizeProgress={sizeProgress}
            searchQuery={deferredSearchQuery}
            onSearchChange={setSearchQuery}
            selectedItemId={selectedItemId}
            onSelectItem={handleSelectItem}
            onRequestUninstall={handleRequestUninstall}
          />
        );
      case "health":
        return (
          <HealthCheckPage
            items={displayItems}
            privacyMode={privacyMode}
            onNavigate={setActivePage}
            onSelectItem={handleSelectItem}
          />
        );
      case "programs":
        return (
          <ProgramsPage
            items={programs}
            searchQuery={deferredSearchQuery}
            onSearchChange={setSearchQuery}
            freezeOrder={sizeProgress.active}
            selectedItemId={selectedItemId}
            onSelectItem={handleSelectItem}
            onRequestUninstall={handleRequestUninstall}
            onBatchUninstall={handleBatchUninstall}
          />
        );
      case "games":
        return (
          <GamesPage
            items={games}
            searchQuery={deferredSearchQuery}
            onSearchChange={setSearchQuery}
            freezeOrder={sizeProgress.active}
            selectedItemId={selectedItemId}
            onSelectItem={handleSelectItem}
            onRequestUninstall={handleRequestUninstall}
            onBatchUninstall={handleBatchUninstall}
          />
        );
      case "storage":
        return (
          <StoragePage
            items={displayItems}
            drives={drives}
            privacyMode={privacyMode}
            onSelectItem={handleSelectItem}
          />
        );
      case "cleanup":
        return (
          <SpaceAdvisorPage
            items={displayItems}
            drives={drives}
            privacyMode={privacyMode}
            onSelectItem={handleSelectItem}
            onBatchUninstall={handleBatchUninstall}
          />
        );
      case "evolution":
        return <EvolutionPage scannedAtMs={scannedAtMs} />;
      case "leftovers":
        return <LeftoversPage privacyMode={privacyMode} />;
      case "system-clean":
        return <SystemCleanPage privacyMode={privacyMode} />;
      case "startup":
        return <StartupPage privacyMode={privacyMode} />;
      case "extensions":
        return <ExtensionsPage privacyMode={privacyMode} />;
      case "virtualization":
        return <VirtualizationPage privacyMode={privacyMode} />;
      case "updates":
        return (
          <UpdatesPage
            items={displayItems}
            onSelectItem={handleSelectItem}
            onRefreshInventory={handleRefresh}
            isScanning={isScanning}
            privacyMode={privacyMode}
          />
        );
      case "reinstall":
        return (
          <ReinstallPackPage
            items={displayItems}
            onSelectItem={handleSelectItem}
          />
        );
      case "uninstall":
        return (
          <UninstallQueuePage
            queue={uninstallQueue}
            privacyMode={privacyMode}
            isScanning={isScanning}
            onRefreshInventory={handleRefresh}
            onOpenLeftovers={() => setActivePage("leftovers")}
            onOpenRestoreTarget={(target) => {
              setRestoreHighlight(target);
              setActivePage("restore");
            }}
          />
        );
      case "restore":
        return (
          <RestoreCenterPage
            items={displayItems}
            privacyMode={privacyMode}
            highlightedRef={restoreHighlight}
            onClearHighlight={() => setRestoreHighlight(null)}
            onSelectItem={handleSelectItem}
            onOpenStartup={() => setActivePage("startup")}
            onOpenSystemClean={() => setActivePage("system-clean")}
          />
        );
      case "settings":
        return (
          <SettingsPage
            appInfo={appInfo}
            portableDirs={portableDirs}
            drives={drives}
            onDiskAlertsChange={setDiskAlertsConfig}
            onAddPortableDir={handleAddPortableDir}
            onRemovePortableDir={handleRemovePortableDir}
            privacyMode={privacyMode}
            onTogglePrivacyMode={handleTogglePrivacyMode}
            onExportAnonymizedJson={handleExportAnonymizedJson}
            updateState={updateState}
            onCheckForUpdates={() => void checkForUpdates(true)}
            onInstallUpdate={() => void installAvailableUpdate()}
          />
        );
    }
  };

  return (
    <>
      <AppShell
        activePage={activePage}
        onNavigate={setActivePage}
        searchQuery={searchQuery}
        onSearchChange={setSearchQuery}
        onRefresh={handleRefresh}
        scanState={scanState}
        sizeProgress={sizeProgress}
        privacyMode={privacyMode}
        onTogglePrivacyMode={handleTogglePrivacyMode}
        miniWindow={mini}
        counts={{ programs: programs.length, games: games.length }}
        version={appInfo?.version ?? "0.1.0"}
        searchInputRef={searchInputRef}
        onOpenPalette={openPalette}
      >
        {showUpdateBanner && updateState.availableUpdate ? (
          <div className="mx-auto mb-4 flex max-w-7xl flex-wrap items-center justify-between gap-3 rounded-xl border border-sky-500/35 bg-sky-500/12 px-4 py-3 text-sm text-sky-100">
            <div className="flex items-center gap-2.5">
              <ArrowDownToLine className="h-4 w-4 shrink-0 text-sky-400" />
              <span>
                Nouvelle version{" "}
                <strong className="font-semibold">v{updateState.availableUpdate.version}</strong>{" "}
                disponible !
              </span>
            </div>
            <div className="flex items-center gap-2">
              <Button variant="primary" size="sm" onClick={() => setActivePage("settings")}>
                Mettre à jour
              </Button>
              <button
                type="button"
                aria-label="Masquer la notification de mise à jour"
                onClick={() =>
                  setUpdateState((prev) => ({ ...prev, bannerDismissed: true }))
                }
                className="rounded-lg p-1 text-sky-300/70 hover:bg-sky-500/20 hover:text-white cursor-pointer"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
          </div>
        ) : null}

        {isMacPlatform() ? <FullDiskAccessBanner /> : null}

        {uninstallBanner ? (
          <div
            className={`mx-auto mb-4 flex max-w-7xl flex-wrap items-center justify-between gap-3 rounded-xl border px-4 py-3 text-sm ${
              uninstallBanner.status === "done"
                ? "border-emerald-500/35 bg-emerald-500/12 text-emerald-100"
                : "border-amber-500/35 bg-amber-500/12 text-amber-100"
            }`}
          >
            <div className="flex items-center gap-2.5">
              {uninstallBanner.status === "done" ? (
                <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-400" />
              ) : (
                <RefreshCw className="h-4 w-4 shrink-0 animate-spin text-amber-400" />
              )}
              <span>
                {uninstallBanner.status === "done" ? (
                  <>
                    Désinstallation de{" "}
                    <strong className="font-semibold">« {uninstallBanner.itemName} »</strong>{" "}
                    terminée — liste actualisée automatiquement.
                  </>
                ) : (
                  <>
                    Désinstallation de{" "}
                    <strong className="font-semibold">« {uninstallBanner.itemName} »</strong> en
                    cours… La liste s&apos;actualisera automatiquement dès la fin.
                  </>
                )}
              </span>
            </div>
            <div className="flex items-center gap-2">
              <Button
                variant="secondary"
                size="sm"
                disabled={isScanning}
                onClick={() => {
                  pendingUninstallRef.current = null;
                  void runScan();
                }}
              >
                <RefreshCw className="h-3.5 w-3.5" />
                Actualiser la liste
              </Button>
              <button
                type="button"
                aria-label="Fermer la notification de désinstallation"
                onClick={() => setUninstallBanner(null)}
                className="rounded-lg p-1 text-zinc-300/70 hover:bg-white/10 hover:text-white cursor-pointer"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
          </div>
        ) : null}

        {scanError ? (
          <div className="mx-auto mb-4 max-w-7xl rounded-xl border border-rose-500/30 bg-rose-500/10 px-4 py-3 text-sm text-rose-200">
            Impossible de scanner le système :{" "}
            {privacyMode ? anonymizePathText(scanError) : scanError}
          </div>
        ) : null}
        <ErrorBoundary key={activePage} onReset={handleErrorReset}>
          {renderPage()}
        </ErrorBoundary>
      </AppShell>

      <CommandPalette
        open={paletteOpen}
        onClose={closePalette}
        commands={paletteCommands}
        searchEntries={paletteEntries}
      />
      <ItemDetailDrawer
        item={selectedItem}
        scanId={scannedAtMs}
        privacyMode={privacyMode}
        autoInspectUninstall={autoInspectUninstall}
        onRefreshInventory={handleRefresh}
        isScanning={isScanning}
        onUninstallStarted={handleUninstallStarted}
        onUninstallCompleted={handleUninstallCompleted}
        onUninstallFailed={handleUninstallFailed}
        onItemSizeUpdated={handleItemSizeUpdated}
        onClose={handleCloseDrawer}
      />
    </>
  );
}
