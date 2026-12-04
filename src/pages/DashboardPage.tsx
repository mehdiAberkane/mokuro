import { useMemo } from "react";
import { Clock, Flame, Gamepad2, HardDrive, Package } from "lucide-react";
import type { InstalledItem, ScanState, SizeScanProgress } from "../types/inventory";
import { computeInventoryStats } from "../utils/inventoryFilter";
import { formatBytes, formatRelativeTime } from "../utils/format";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { InventoryExplorer } from "../components/inventory/InventoryExplorer";
import { ItemIcon } from "../components/inventory/ItemIcon";

interface DashboardPageProps {
  items: InstalledItem[];
  scannedAtMs: number | null;
  scanDurationMs: number | null;
  scanState: ScanState;
  sizeProgress: SizeScanProgress;
  searchQuery: string;
  selectedItemId: string | null;
  onSelectItem: (item: InstalledItem) => void;
  onRequestUninstall?: (item: InstalledItem) => void;
}

export function DashboardPage({
  items,
  scannedAtMs,
  scanDurationMs,
  scanState,
  sizeProgress,
  searchQuery,
  selectedItemId,
  onSelectItem,
  onRequestUninstall,
}: DashboardPageProps) {
  const stats = useMemo(() => computeInventoryStats(items), [items]);
  const hasData = scanState === "ready" || items.length > 0;

  const kpiCards = [
    {
      label: "Logiciels",
      value: hasData ? String(stats.programsCount) : "—",
      hint: hasData
        ? stats.startupActiveCount > 0
          ? `${formatBytes(stats.programsBytes)} · ${stats.startupActiveCount} au démarrage`
          : `${formatBytes(stats.programsBytes)} cumulés`
        : "Registre Windows 32 & 64 bits",
      icon: Package,
      accent: "text-indigo-400 bg-indigo-500/15",
    },
    {
      label: "Jeux vidéo",
      value: hasData ? String(stats.gamesCount) : "—",
      hint: hasData ? `${formatBytes(stats.gamesBytes)} cumulés` : "Steam & launchers PC",
      icon: Gamepad2,
      accent: "text-emerald-400 bg-emerald-500/15",
    },
    {
      label: "Espace analysé",
      value: hasData ? formatBytes(stats.totalBytes) : "—",
      hint: sizeProgress.active
        ? `Calcul disque : ${sizeProgress.completed}/${sizeProgress.total}`
        : `${stats.exactSizedCount} taille(s) exacte(s)`,
      icon: HardDrive,
      accent: "text-sky-400 bg-sky-500/15",
    },
    {
      label: "Dernier scan",
      value:
        scanState === "scanning"
          ? "En cours…"
          : scannedAtMs
            ? formatRelativeTime(scannedAtMs)
            : "En attente",
      hint: scanDurationMs !== null ? `Analysé en ${scanDurationMs} ms` : "Cache local + scan live",
      icon: Clock,
      accent: "text-amber-400 bg-amber-500/15",
    },
  ];

  return (
    <div className="mx-auto max-w-7xl space-y-6">
      {/* KPI Row */}
      <section className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4" aria-label="Indicateurs clés">
        {kpiCards.map(({ label, value, hint, icon: Icon, accent }) => (
          <Card key={label} className="p-5">
            <div className="flex items-start justify-between gap-3">
              <div>
                <p className="text-xs font-medium text-zinc-400">{label}</p>
                <p className="mt-2 text-2xl font-semibold tracking-tight text-white tabular-nums">
                  {value}
                </p>
              </div>
              <div className={`flex h-10 w-10 items-center justify-center rounded-lg ${accent}`}>
                <Icon className="h-5 w-5" />
              </div>
            </div>
            <p className="mt-3 text-xs text-zinc-500">{hint}</p>
          </Card>
        ))}
      </section>

      {/* Drive Breakdown + Top Heaviest */}
      {items.length > 0 ? (
        <section className="grid gap-6 lg:grid-cols-2">
          <Card className="p-5 space-y-4">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2">
                <HardDrive className="h-4 w-4 text-sky-400" />
                <h2 className="text-sm font-semibold text-white">Répartition par disque</h2>
              </div>
              <span className="text-xs text-zinc-500">
                {stats.driveBreakdown.length} lecteur(s)
              </span>
            </div>

            <div className="space-y-3">
              {stats.driveBreakdown.slice(0, 5).map((entry) => (
                <div key={entry.drive} className="space-y-1.5">
                  <div className="flex items-center justify-between text-xs">
                    <div className="flex items-center gap-2">
                      <Badge tone="sky">{entry.drive}</Badge>
                      <span className="text-zinc-400">{entry.count} élément(s)</span>
                    </div>
                    <span className="font-medium text-zinc-200 tabular-nums">
                      {formatBytes(entry.totalBytes)}{" "}
                      <span className="text-zinc-500">({entry.percent}%)</span>
                    </span>
                  </div>
                  <div className="h-2 w-full overflow-hidden rounded-full bg-zinc-800/90">
                    <div
                      className="h-full rounded-full bg-gradient-to-r from-indigo-500 to-sky-400 transition-all duration-300"
                      style={{ width: `${Math.max(2, entry.percent)}%` }}
                    />
                  </div>
                </div>
              ))}
            </div>
          </Card>

          <Card className="p-5 space-y-3">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2">
                <Flame className="h-4 w-4 text-amber-400" />
                <h2 className="text-sm font-semibold text-white">Les plus volumineux</h2>
              </div>
              <span className="text-xs text-zinc-500">Cliquer pour ouvrir la fiche</span>
            </div>

            <div className="divide-y divide-zinc-800/60">
              {stats.topHeaviest.slice(0, 5).map((item) => (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => onSelectItem(item)}
                  className="flex w-full items-center justify-between gap-3 py-2.5 text-left transition-colors hover:bg-surface-850/70 rounded-lg px-2 -mx-2 cursor-pointer"
                >
                  <div className="flex items-center gap-2.5 min-w-0">
                    <ItemIcon item={item} size="sm" />
                    <span className="truncate text-sm font-medium text-zinc-100">
                      {item.name}
                    </span>
                  </div>
                  <div className="flex items-center gap-2 shrink-0">
                    {item.drive ? <Badge tone="neutral">{item.drive}</Badge> : null}
                    <span className="text-xs font-semibold text-zinc-200 tabular-nums">
                      {formatBytes(item.sizeBytes)}
                    </span>
                  </div>
                </button>
              ))}
            </div>
          </Card>
        </section>
      ) : null}

      {/* Full unified explorer */}
      <section className="space-y-3">
        <div className="flex items-center justify-between">
          <h2 className="text-base font-semibold text-white">Inventaire complet</h2>
          <span className="text-xs text-zinc-500">
            Cliquez sur une ligne ou une carte pour consulter la fiche détaillée
          </span>
        </div>
        <InventoryExplorer
          items={items}
          searchQuery={searchQuery}
          selectedItemId={selectedItemId}
          onSelectItem={onSelectItem}
          onRequestUninstall={onRequestUninstall}
          emptyTitle="Aucun logiciel ou jeu détecté"
        />
      </section>
    </div>
  );
}
