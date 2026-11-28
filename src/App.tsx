import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { PageId } from "./types/navigation";
import type { AppInfo, ScanState } from "./types/inventory";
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
  const [scanState, setScanState] = useState<ScanState>("idle");

  useEffect(() => {
    let active = true;
    invoke<AppInfo>("get_app_info")
      .then((info) => {
        if (active) setAppInfo(info);
      })
      .catch(() => {
        // Hors contexte Tauri (ex. aperçu navigateur Vite)
      });

    return () => {
      active = false;
    };
  }, []);

  const handleRefresh = useCallback(() => {
    setScanState("scanning");
    window.setTimeout(() => {
      setScanState("idle");
    }, 450);
  }, []);

  const renderPage = () => {
    switch (activePage) {
      case "dashboard":
        return <DashboardPage searchQuery={searchQuery} onNavigate={setActivePage} />;
      case "programs":
        return <ProgramsPage searchQuery={searchQuery} />;
      case "games":
        return <GamesPage searchQuery={searchQuery} />;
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
      onRefresh={handleRefresh}
      scanState={scanState}
      counts={{ programs: 0, games: 0 }}
      version={appInfo?.version ?? "0.1.0"}
    >
      {renderPage()}
    </AppShell>
  );
}
