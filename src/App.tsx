import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArrowDownToLine, CheckCircle2, RefreshCw, X } from "lucide-react";
import type { PageId } from "./types/navigation";
import type {
  AppInfo,
  DriveVolumeInfo,
  InstalledItem,
  ItemSizeUpdate,
  ScanState,
  SizeScanProgress,
} from "./types/inventory";
import {
  addPortableDir,
  exportAnonymizedInventory,
  fetchAppInfo,
  getCachedInventory,
  getSettings,
  listenIconUpdates,
  listenSizeUpdates,
  listenUninstallFinished,
  removePortableDir,
  scanInstalledPrograms,
  setPrivacyMode,
} from "./services/inventoryService";
import { anonymizeInstalledItem } from "./utils/privacy";
import {
  INITIAL_UPDATE_STATE,
  checkForAppUpdate,
  downloadAndInstallAppUpdate,
  relaunchApp,
  type PendingUpdateHandle,
  type UpdateState,
} from "./services/updaterService";
import { AppShell } from "./components/layout/AppShell";
import { ItemDetailDrawer } from "./components/inventory/ItemDetailDrawer";
import { Button } from "./components/ui/Button";
import { ErrorBoundary } from "./components/ui/ErrorBoundary";
import { DashboardPage } from "./pages/DashboardPage";
import { ProgramsPage } from "./pages/ProgramsPage";
import { GamesPage } from "./pages/GamesPage";
import { StoragePage } from "./pages/StoragePage";
import { LeftoversPage } from "./pages/LeftoversPage";
import { UpdatesPage } from "./pages/UpdatesPage";
import { ReinstallPackPage } from "./pages/ReinstallPackPage";
import { SettingsPage } from "./pages/SettingsPage";

const INITIAL_SIZE_PROGRESS: SizeScanProgress = {
  completed: 0,
  total: 0,
  active: false,
};

export default function App() {
  const [activePage, setActivePage] = useState<PageId>("dashboard");
  const [searchQuery, setSearchQuery] = useState("");
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [items, setItems] = useState<InstalledItem[]>([]);
  const [drives, setDrives] = useState<DriveVolumeInfo[]>([]);
  const [selectedItemId, setSelectedItemId] = useState<string | null>(null);
  const [autoInspectUninstall, setAutoInspectUninstall] = useState(false);
  const [scannedAtMs, setScannedAtMs] = useState<number | null>(null);
  const [scanDurationMs, setScanDurationMs] = useState<number | null>(null);
  const [scanState, setScanState] = useState<ScanState>("idle");
  const [scanError, setScanError] = useState<string | null>(null);
  const [sizeProgress, setSizeProgress] = useState<SizeScanProgress>(INITIAL_SIZE_PROGRESS);
  const [portableDirs, setPortableDirs] = useState<string[]>([]);
  const [privacyMode, setPrivacyModeState] = useState(false);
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

  const runScan = useCallback(async () => {
    setScanState("scanning");
    setScanError(null);
    try {
      const snapshot = await scanInstalledPrograms();
      setItems(snapshot.items);
      setDrives(snapshot.drives ?? []);
      setScannedAtMs(snapshot.scannedAtMs);
      setScanDurationMs(snapshot.scanDurationMs);
      setScanState("ready");
    } catch (error) {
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
        }
      })
      .catch(() => {
        // Hors contexte Tauri
      });

    listenSizeUpdates((batch) => {
      if (!active) return;

      if (batch.updates.length > 0) {
        const byId = new Map(batch.updates.map((u) => [u.id, u]));
        setItems((prev) =>
          prev.map((item) => {
            const update = byId.get(item.id);
            if (!update) return item;
            return {
              ...item,
              sizeBytes: update.sizeBytes,
              sizeSource: update.sizeSource,
            };
          }),
        );
      }

      setSizeProgress({
        completed: batch.completed,
        total: batch.total,
        active: !batch.done && batch.total > 0,
      });
    })
      .then((fn) => {
        if (active) {
          unlistenSizes = fn;
        } else {
          fn();
        }
      })
      .catch(() => {
        // Hors contexte Tauri
      });

    listenIconUpdates((batch) => {
      if (!active || batch.updates.length === 0) return;

      const byId = new Map(batch.updates.map((u) => [u.id, u.iconCachePath]));
      setItems((prev) =>
        prev.map((item) => {
          const iconCachePath = byId.get(item.id);
          if (!iconCachePath) return item;
          return {
            ...item,
            iconCachePath,
          };
        }),
      );
    })
      .then((fn) => {
        if (active) {
          unlistenIcons = fn;
        } else {
          fn();
        }
      })
      .catch(() => {
        // Hors contexte Tauri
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
        // Hors contexte Tauri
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
      window.clearTimeout(updateTimer);
      window.removeEventListener("focus", handleWindowFocus);
      unlistenSizes?.();
      unlistenIcons?.();
      unlistenUninstall?.();
    };
  }, [runScan, checkForUpdates]);

  const displayItems = useMemo(
    () => (privacyMode ? items.map(anonymizeInstalledItem) : items),
    [items, privacyMode],
  );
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
    setPrivacyModeState((prev) => {
      const next = !prev;
      void setPrivacyMode(next).catch(() => {
        // Hors contexte Tauri
      });
      return next;
    });
  }, []);

  const handleExportAnonymizedJson = useCallback(async () => {
    try {
      return await exportAnonymizedInventory();
    } catch {
      return JSON.stringify(
        {
          items: items.map(anonymizeInstalledItem),
          scannedAtMs,
          scanDurationMs,
        },
        null,
        2,
      );
    }
  }, [items, scannedAtMs, scanDurationMs]);

  const handleSelectItem = useCallback((item: InstalledItem) => {
    setAutoInspectUninstall(false);
    setSelectedItemId(item.id);
  }, []);

  const handleRequestUninstall = useCallback((item: InstalledItem) => {
    setAutoInspectUninstall(true);
    setSelectedItemId(item.id);
  }, []);

  const handleItemSizeUpdated = useCallback((update: ItemSizeUpdate) => {
    setItems((prev) =>
      prev.map((item) =>
        item.id === update.id
          ? { ...item, sizeBytes: update.sizeBytes, sizeSource: update.sizeSource }
          : item,
      ),
    );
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
            scannedAtMs={scannedAtMs}
            scanDurationMs={scanDurationMs}
            scanState={scanState}
            sizeProgress={sizeProgress}
            searchQuery={searchQuery}
            selectedItemId={selectedItemId}
            onSelectItem={handleSelectItem}
            onRequestUninstall={handleRequestUninstall}
          />
        );
      case "programs":
        return (
          <ProgramsPage
            items={programs}
            searchQuery={searchQuery}
            selectedItemId={selectedItemId}
            onSelectItem={handleSelectItem}
            onRequestUninstall={handleRequestUninstall}
          />
        );
      case "games":
        return (
          <GamesPage
            items={games}
            searchQuery={searchQuery}
            selectedItemId={selectedItemId}
            onSelectItem={handleSelectItem}
            onRequestUninstall={handleRequestUninstall}
          />
        );
      case "storage":
        return (
          <StoragePage
            items={displayItems}
            drives={drives}
            onSelectItem={handleSelectItem}
          />
        );
      case "leftovers":
        return <LeftoversPage privacyMode={privacyMode} />;
      case "updates":
        return (
          <UpdatesPage
            items={displayItems}
            onSelectItem={handleSelectItem}
            onRefreshInventory={() => void runScan()}
          />
        );
      case "reinstall":
        return (
          <ReinstallPackPage
            items={displayItems}
            onSelectItem={handleSelectItem}
          />
        );
      case "settings":
        return (
          <SettingsPage
            appInfo={appInfo}
            portableDirs={portableDirs}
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
        onRefresh={() => void runScan()}
        scanState={scanState}
        sizeProgress={sizeProgress}
        privacyMode={privacyMode}
        onTogglePrivacyMode={handleTogglePrivacyMode}
        counts={{ programs: programs.length, games: games.length }}
        version={appInfo?.version ?? "0.1.0"}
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
            Impossible de scanner le système : {scanError}
          </div>
        ) : null}
        <ErrorBoundary key={activePage} onReset={() => void runScan()}>
          {renderPage()}
        </ErrorBoundary>
      </AppShell>

      <ItemDetailDrawer
        item={selectedItem}
        privacyMode={privacyMode}
        autoInspectUninstall={autoInspectUninstall}
        onRefreshInventory={() => void runScan()}
        onUninstallStarted={handleUninstallStarted}
        onItemSizeUpdated={handleItemSizeUpdated}
        onClose={() => {
          setSelectedItemId(null);
          setAutoInspectUninstall(false);
        }}
      />
    </>
  );
}
