import { useCallback, useEffect, useMemo, useState } from "react";
import type { PageId } from "./types/navigation";
import type { AppInfo, InstalledItem, ScanState, SizeScanProgress } from "./types/inventory";
import {
  addPortableDir,
  fetchAppInfo,
  getCachedInventory,
  getSettings,
  listenSizeUpdates,
  removePortableDir,
  scanInstalledPrograms,
} from "./services/inventoryService";
import { AppShell } from "./components/layout/AppShell";
import { ItemDetailDrawer } from "./components/inventory/ItemDetailDrawer";
import { DashboardPage } from "./pages/DashboardPage";
import { ProgramsPage } from "./pages/ProgramsPage";
import { GamesPage } from "./pages/GamesPage";
import { StoragePage } from "./pages/StoragePage";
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
  const [selectedItemId, setSelectedItemId] = useState<string | null>(null);
  const [scannedAtMs, setScannedAtMs] = useState<number | null>(null);
  const [scanDurationMs, setScanDurationMs] = useState<number | null>(null);
  const [scanState, setScanState] = useState<ScanState>("idle");
  const [scanError, setScanError] = useState<string | null>(null);
  const [sizeProgress, setSizeProgress] = useState<SizeScanProgress>(INITIAL_SIZE_PROGRESS);
  const [portableDirs, setPortableDirs] = useState<string[]>([]);

  const runScan = useCallback(async () => {
    setScanState("scanning");
    setScanError(null);
    try {
      const snapshot = await scanInstalledPrograms();
      setItems(snapshot.items);
      setScannedAtMs(snapshot.scannedAtMs);
      setScanDurationMs(snapshot.scanDurationMs);
      setScanState("ready");
    } catch (error) {
      setScanState("error");
      setScanError(error instanceof Error ? error.message : String(error));
    }
  }, []);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | null = null;

    fetchAppInfo()
      .then((info) => {
        if (active) setAppInfo(info);
      })
      .catch(() => {
        // Hors contexte Tauri (ex. aperçu navigateur Vite)
      });

    getSettings()
      .then((settings) => {
        if (active) setPortableDirs(settings.customPortableDirs);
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
          unlisten = fn;
        } else {
          fn();
        }
      })
      .catch(() => {
        // Hors contexte Tauri
      });

    getCachedInventory()
      .then((cached) => {
        if (active && cached && cached.items.length > 0) {
          setItems(cached.items);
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

    return () => {
      active = false;
      unlisten?.();
    };
  }, [runScan]);

  const programs = useMemo(() => items.filter((item) => item.kind === "program"), [items]);
  const games = useMemo(() => items.filter((item) => item.kind === "game"), [items]);
  const selectedItem = useMemo(
    () => (selectedItemId ? (items.find((item) => item.id === selectedItemId) ?? null) : null),
    [items, selectedItemId],
  );

  const handleSelectItem = useCallback((item: InstalledItem) => {
    setSelectedItemId(item.id);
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

  const renderPage = () => {
    switch (activePage) {
      case "dashboard":
        return (
          <DashboardPage
            items={items}
            scannedAtMs={scannedAtMs}
            scanDurationMs={scanDurationMs}
            scanState={scanState}
            sizeProgress={sizeProgress}
            searchQuery={searchQuery}
            selectedItemId={selectedItemId}
            onSelectItem={handleSelectItem}
          />
        );
      case "programs":
        return (
          <ProgramsPage
            items={programs}
            searchQuery={searchQuery}
            selectedItemId={selectedItemId}
            onSelectItem={handleSelectItem}
          />
        );
      case "games":
        return (
          <GamesPage
            items={games}
            searchQuery={searchQuery}
            selectedItemId={selectedItemId}
            onSelectItem={handleSelectItem}
          />
        );
      case "storage":
        return <StoragePage items={items} onSelectItem={handleSelectItem} />;
      case "settings":
        return (
          <SettingsPage
            appInfo={appInfo}
            portableDirs={portableDirs}
            onAddPortableDir={handleAddPortableDir}
            onRemovePortableDir={handleRemovePortableDir}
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
        counts={{ programs: programs.length, games: games.length }}
        version={appInfo?.version ?? "0.1.0"}
      >
        {scanError ? (
          <div className="mx-auto mb-4 max-w-7xl rounded-xl border border-rose-500/30 bg-rose-500/10 px-4 py-3 text-sm text-rose-200">
            Impossible de scanner le système : {scanError}
          </div>
        ) : null}
        {renderPage()}
      </AppShell>

      <ItemDetailDrawer item={selectedItem} onClose={() => setSelectedItemId(null)} />
    </>
  );
}
