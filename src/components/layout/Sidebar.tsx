import {
  ArrowLeftRight,
  ArrowUpCircle,
  FolderSearch,
  Gamepad2,
  HardDrive,
  History,
  LayoutDashboard,
  Package,
  Settings,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import type { PageId } from "../../types/navigation";
import type { ScanState, SizeScanProgress } from "../../types/inventory";
import { Badge } from "../ui/Badge";

interface NavEntry {
  id: PageId;
  label: string;
  icon: LucideIcon;
  countKey?: "programs" | "games";
}

const PRIMARY_NAV: NavEntry[] = [
  { id: "dashboard", label: "Tableau de bord", icon: LayoutDashboard },
  { id: "programs", label: "Logiciels", icon: Package, countKey: "programs" },
  { id: "games", label: "Jeux vidéo", icon: Gamepad2, countKey: "games" },
  { id: "storage", label: "Stockage", icon: HardDrive },
  { id: "evolution", label: "Évolution", icon: History },
  { id: "updates", label: "Mises à jour", icon: ArrowUpCircle },
  { id: "reinstall", label: "Pack & Diff PC", icon: ArrowLeftRight },
  { id: "leftovers", label: "Résidus", icon: FolderSearch },
];

interface SidebarProps {
  activePage: PageId;
  onNavigate: (page: PageId) => void;
  counts: {
    programs: number;
    games: number;
  };
  scanState: ScanState;
  sizeProgress: SizeScanProgress;
  version: string;
}

export function Sidebar({
  activePage,
  onNavigate,
  counts,
  scanState,
  sizeProgress,
  version,
}: SidebarProps) {
  return (
    <aside className="flex w-64 shrink-0 flex-col border-r border-zinc-800/80 bg-surface-900">
      {/* Brand header */}
      <div className="flex h-16 items-center gap-3 border-b border-zinc-800/80 px-5">
        <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-gradient-to-br from-indigo-500 to-indigo-700 shadow-md shadow-indigo-950/60">
          <svg
            viewBox="0 0 24 24"
            className="h-5 w-5 text-white"
            fill="none"
            aria-hidden="true"
          >
            <rect x="3" y="3" width="8" height="7" rx="2" fill="currentColor" />
            <rect
              x="13"
              y="3"
              width="8"
              height="7"
              rx="2"
              fill="currentColor"
              fillOpacity="0.45"
            />
            <rect
              x="3"
              y="14"
              width="8"
              height="7"
              rx="2"
              fill="currentColor"
              fillOpacity="0.45"
            />
            <rect x="13" y="14" width="8" height="7" rx="2" fill="currentColor" />
          </svg>
        </div>
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <span className="text-base font-semibold tracking-tight text-white">Mokuro</span>
            <Badge tone="indigo" className="px-1.5 py-0 text-[10px]">
              v{version}
            </Badge>
          </div>
          <p className="truncate text-xs text-zinc-500">Inventaire PC &amp; Jeux</p>
        </div>
      </div>

      {/* Primary navigation */}
      <nav className="flex-1 space-y-1 p-3" aria-label="Navigation principale">
        <p className="px-3 pb-1.5 pt-2 text-[11px] font-semibold uppercase tracking-wider text-zinc-500">
          Catalogue
        </p>
        {PRIMARY_NAV.map(({ id, label, icon: Icon, countKey }) => {
          const isActive = activePage === id;
          const count = countKey ? counts[countKey] : null;
          return (
            <button
              key={id}
              type="button"
              onClick={() => onNavigate(id)}
              aria-current={isActive ? "page" : undefined}
              className={`group flex w-full items-center justify-between rounded-lg px-3 py-2.5 text-sm font-medium transition-colors cursor-pointer ${
                isActive
                  ? "bg-indigo-500/15 text-indigo-300 border border-indigo-500/25"
                  : "text-zinc-400 hover:bg-surface-800 hover:text-zinc-100 border border-transparent"
              }`}
            >
              <span className="flex items-center gap-3">
                <Icon
                  className={`h-4 w-4 ${
                    isActive ? "text-indigo-400" : "text-zinc-500 group-hover:text-zinc-300"
                  }`}
                />
                <span>{label}</span>
              </span>
              {count !== null && count > 0 ? (
                <span
                  className={`rounded-md px-1.5 py-0.5 text-xs tabular-nums ${
                    isActive
                      ? "bg-indigo-500/20 text-indigo-200"
                      : "bg-zinc-800 text-zinc-400"
                  }`}
                >
                  {count}
                </span>
              ) : null}
            </button>
          );
        })}

        <div className="my-3 border-t border-zinc-800/80" />

        <p className="px-3 pb-1.5 pt-1 text-[11px] font-semibold uppercase tracking-wider text-zinc-500">
          Application
        </p>
        <button
          type="button"
          onClick={() => onNavigate("settings")}
          aria-current={activePage === "settings" ? "page" : undefined}
          className={`group flex w-full items-center gap-3 rounded-lg px-3 py-2.5 text-sm font-medium transition-colors cursor-pointer ${
            activePage === "settings"
              ? "bg-indigo-500/15 text-indigo-300 border border-indigo-500/25"
              : "text-zinc-400 hover:bg-surface-800 hover:text-zinc-100 border border-transparent"
          }`}
        >
          <Settings
            className={`h-4 w-4 ${
              activePage === "settings"
                ? "text-indigo-400"
                : "text-zinc-500 group-hover:text-zinc-300"
            }`}
          />
          <span>Paramètres</span>
        </button>
      </nav>

      {/* Footer status */}
      <div className="border-t border-zinc-800/80 p-3">
        <div className="rounded-lg border border-zinc-800/70 bg-surface-950/70 px-3 py-2.5 space-y-2">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2 min-w-0">
              <span
                className={`h-2 w-2 shrink-0 rounded-full ${
                  scanState === "scanning" || sizeProgress.active
                    ? "animate-pulse bg-amber-400"
                    : scanState === "error"
                      ? "bg-rose-400"
                      : scanState === "ready"
                        ? "bg-emerald-400"
                        : "bg-zinc-500"
                }`}
              />
              <span className="truncate text-xs text-zinc-400">
                {scanState === "scanning"
                  ? "Analyse en cours…"
                  : sizeProgress.active
                    ? `Tailles : ${sizeProgress.completed}/${sizeProgress.total}`
                    : scanState === "error"
                      ? "Erreur de scan"
                      : scanState === "ready"
                        ? "Inventaire à jour"
                        : "Prêt pour l'analyse"}
              </span>
            </div>
          </div>
          {sizeProgress.active && sizeProgress.total > 0 ? (
            <div className="h-1 w-full overflow-hidden rounded-full bg-zinc-800">
              <div
                className="h-full rounded-full bg-indigo-500 transition-all duration-300"
                style={{
                  width: `${Math.min(100, Math.round((sizeProgress.completed / sizeProgress.total) * 100))}%`,
                }}
              />
            </div>
          ) : null}
        </div>
      </div>
    </aside>
  );
}
