import type { RefObject } from "react";
import { Command, Eye, EyeOff, PictureInPicture2, RefreshCw, Search, X } from "lucide-react";
import { NAV_LIST_SELECTOR, focusNavEntry, modifierLabel } from "../../utils/shortcuts";
import type { PageMeta } from "../../types/navigation";
import { Button } from "../ui/Button";

interface TopBarProps {
  pageMeta: PageMeta;
  searchQuery: string;
  onSearchChange: (value: string) => void;
  onRefresh: () => void;
  isRefreshing: boolean;
  privacyMode: boolean;
  onTogglePrivacyMode: () => void;
  miniWindow?: { open: boolean; onToggle: () => void };
  searchInputRef: RefObject<HTMLInputElement | null>;
  onOpenPalette: () => void;
}

export function TopBar({
  pageMeta,
  searchQuery,
  onSearchChange,
  onRefresh,
  isRefreshing,
  privacyMode,
  onTogglePrivacyMode,
  miniWindow,
  searchInputRef,
  onOpenPalette,
}: TopBarProps) {
  const mod = modifierLabel();
  return (
    <header className="flex h-16 shrink-0 items-center justify-between gap-4 border-b border-zinc-800/80 bg-surface-900/75 px-6 backdrop-blur-md">
      <div className="min-w-0">
        <h1 className="truncate text-lg font-semibold tracking-tight text-white">
          {pageMeta.title}
        </h1>
        <p className="truncate text-xs text-zinc-400">{pageMeta.subtitle}</p>
      </div>

      <div className="flex items-center gap-3">
        {/* Global search */}
        <div className="relative w-72 lg:w-80">
          <Search
            className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-zinc-500"
            aria-hidden="true"
          />
          <input
            ref={searchInputRef}
            type="text"
            value={searchQuery}
            onChange={(e) => onSearchChange(e.target.value)}
            onKeyDown={(e) => {
              // ↓ passe de la recherche au premier élément de la liste affichée.
              if (e.key === "ArrowDown" && focusNavEntry(document.querySelector(NAV_LIST_SELECTOR), 0)) {
                e.preventDefault();
              }
            }}
            placeholder="Rechercher un logiciel, jeu, éditeur…"
            aria-label="Recherche globale"
            className="h-9 w-full rounded-lg border border-zinc-800 bg-surface-950/90 pl-9 pr-14 text-sm text-zinc-100 placeholder:text-zinc-500 transition-colors focus:border-indigo-500/70 focus:outline-none"
          />
          {searchQuery ? (
            <button
              type="button"
              onClick={() => onSearchChange("")}
              aria-label="Effacer la recherche"
              className="absolute right-2.5 top-1/2 -translate-y-1/2 rounded p-0.5 text-zinc-500 hover:bg-zinc-800 hover:text-zinc-200 cursor-pointer"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          ) : (
            <kbd className="pointer-events-none absolute right-2.5 top-1/2 -translate-y-1/2 rounded border border-zinc-800 bg-surface-900 px-1.5 py-0.5 font-mono text-[10px] text-zinc-500">
              {mod} F
            </kbd>
          )}
        </div>

        <Button
          variant="secondary"
          size="md"
          onClick={onOpenPalette}
          aria-label="Palette de commandes"
          title={`Palette de commandes (${mod}+K)`}
          className="px-2.5"
        >
          <Command className="h-4 w-4" />
        </Button>

        {miniWindow ? (
          <Button
            variant={miniWindow.open ? "primary" : "secondary"}
            size="md"
            onClick={miniWindow.onToggle}
            aria-pressed={miniWindow.open}
            aria-label="Mini-fenêtre"
            title={
              miniWindow.open
                ? "Fermer la mini-fenêtre"
                : "Ouvrir la mini-fenêtre, toujours au premier plan"
            }
            className="px-2.5"
          >
            <PictureInPicture2 className="h-4 w-4" />
          </Button>
        ) : null}

        <Button
          variant={privacyMode ? "primary" : "secondary"}
          size="md"
          onClick={onTogglePrivacyMode}
          aria-pressed={privacyMode}
          aria-label="Basculer le mode Confidentialité / Capture"
          title={
            privacyMode
              ? "Mode Confidentialité actif : les profils locaux sont remplacés par %USERPROFILE%"
              : "Activer le mode Confidentialité / Capture (%USERPROFILE%)"
          }
        >
          {privacyMode ? <EyeOff className="h-4 w-4" /> : <Eye className="h-4 w-4" />}
          <span className="hidden xl:inline">
            {privacyMode ? "Masqué" : "Capture"}
          </span>
        </Button>

        <Button
          variant="primary"
          size="md"
          onClick={onRefresh}
          disabled={isRefreshing}
          aria-label="Rafraîchir l'inventaire"
          title="Rafraîchir l'inventaire (F5)"
        >
          <RefreshCw className={`h-4 w-4 ${isRefreshing ? "animate-spin" : ""}`} />
          <span>{isRefreshing ? "Analyse…" : "Rafraîchir"}</span>
        </Button>
      </div>
    </header>
  );
}
