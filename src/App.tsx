import { useCallback, useEffect, useMemo, useState } from "react";
import type { PageId } from "./types/navigation";
import type { AppInfo, InstalledItem, ScanState } from "./types/inventory";
import { fetchAppInfo, scanInstalledPrograms } from "./services/inventoryService";
import { AppShell } from "./components/layout/AppShell";
import { DashboardPage } from "./pages/DashboardPage";
import { ProgramsPage } from "./pages/ProgramsPage";
import { GamesPage } from "./pages/GamesPage";
import { StoragePage } from "./pages/StoragePage";
import { SettingsPage } from "./pages/SettingsPage";

export default function App() {
  const [activePage, setActivePage] = useState<PageId>("dashboard");
  const [searchQuery, setSearchQuery] = useState("");
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [items, setItems] = useState<InstalledItem[]>([]);
  const [scannedAtMs, setScannedAtMs] = useState<number | null>(null);
  const [scanDurationMs, setScanDurationMs] = useState<number | null>(null);
  const [scanState, setScanState] = useState<ScanState>("idle");
  const [scanError, setScanError] = useState<string | null>(null);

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
    fetchAppInfo()
      .then((info) => {
        if (active) setAppInfo(info);
      })
      .catch(() => {
        // Hors contexte Tauri (ex. aperçu navigateur Vite)
      });

    void runScan();

    return () => {
      active = false;
    };
  }, [runScan]);

  const programs = useMemo(() => items.filter((item) => item.kind === "program"), [items]);
  const games = useMemo(() => items.filter((item) => item.kind === "game"), [items]);

  const renderPage = () => {
    switch (activePage) {
      case "dashboard":
        return (
          <DashboardPage
            items={items}
            scannedAtMs={scannedAtMs}
            scanDurationMs={scanDurationMs}
            scanState={scanState}
            searchQuery={searchQuery}
            onNavigate={setActivePage}
          />
        );
      case "programs":
        return <ProgramsPage items={programs} searchQuery={searchQuery} />;
      case "games":
        return <GamesPage items={games} searchQuery={searchQuery} />;
      case "storage":
        return <StoragePage />;
      case "settings":
        return <SettingsPage appInfo={appInfo} />;
    }
  };

  return (
    <AppShell
      activePage={activePage}
      onNavigate={setActivePage}
      searchQuery={searchQuery}
      onSearchChange={setSearchQuery}
      onRefresh={() => void runScan()}
      scanState={scanState}
      counts={{ programs: programs.length, games: games.length }}
      version={appInfo?.version ?? "0.1.0"}
    >
      {scanError ? (
        <div className="mx-auto mb-4 max-w-6xl rounded-xl border border-rose-500/30 bg-rose-500/10 px-4 py-3 text-sm text-rose-200">
          Impossible de scanner le système : {scanError}
        </div>
      ) : null}
      {renderPage()}
    </AppShell>
  );
}
