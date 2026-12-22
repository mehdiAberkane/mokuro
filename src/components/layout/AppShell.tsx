import type { ReactNode, RefObject } from "react";
import { PAGE_META, type PageId } from "../../types/navigation";
import type { ScanState, SizeScanProgress } from "../../types/inventory";
import { Sidebar } from "./Sidebar";
import { TopBar } from "./TopBar";

interface AppShellProps {
  activePage: PageId;
  onNavigate: (page: PageId) => void;
  searchQuery: string;
  onSearchChange: (value: string) => void;
  onRefresh: () => void;
  scanState: ScanState;
  sizeProgress: SizeScanProgress;
  privacyMode: boolean;
  onTogglePrivacyMode: () => void;
  /** Absent là où la mini-fenêtre n'est pas proposée (MOK-70). */
  miniWindow?: { open: boolean; onToggle: () => void };
  counts: {
    programs: number;
    games: number;
  };
  version: string;
  searchInputRef: RefObject<HTMLInputElement | null>;
  onOpenPalette: () => void;
  children: ReactNode;
}

export function AppShell({
  activePage,
  onNavigate,
  searchQuery,
  onSearchChange,
  onRefresh,
  scanState,
  sizeProgress,
  privacyMode,
  onTogglePrivacyMode,
  miniWindow,
  counts,
  version,
  searchInputRef,
  onOpenPalette,
  children,
}: AppShellProps) {
  return (
    <div className="flex h-screen w-screen overflow-hidden bg-surface-950 text-zinc-100">
      <Sidebar
        activePage={activePage}
        onNavigate={onNavigate}
        counts={counts}
        scanState={scanState}
        sizeProgress={sizeProgress}
        version={version}
      />
      <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
        <TopBar
          pageMeta={PAGE_META[activePage]}
          searchQuery={searchQuery}
          onSearchChange={onSearchChange}
          onRefresh={onRefresh}
          isRefreshing={scanState === "scanning"}
          privacyMode={privacyMode}
          onTogglePrivacyMode={onTogglePrivacyMode}
          miniWindow={miniWindow}
          searchInputRef={searchInputRef}
          onOpenPalette={onOpenPalette}
        />
        <main data-scroll-container className="flex-1 overflow-y-auto p-6">{children}</main>
      </div>
    </div>
  );
}
