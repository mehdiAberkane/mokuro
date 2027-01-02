import { useMemo } from "react";
import { AlertTriangle, Clock, Eraser, Flame, Gamepad2, HardDrive, Package, Sparkles } from "lucide-react";
import type {
  DiskAlertsConfig,
  DriveVolumeInfo,
  InstalledItem,
  ScanState,
  SizeScanProgress,
} from "../types/inventory";
import type { PageId } from "../types/navigation";
import {
  DEFAULT_DISK_ALERTS_CONFIG,
  evaluateDiskAlerts,
  formatDiskThreshold,
} from "../utils/diskAlerts";
import { Button } from "../components/ui/Button";
import { computeInventoryStats } from "../utils/inventoryFilter";
import {
  formatBytes,
  formatItemSize,
  formatRelativeTime,
  formatVolumeName,
} from "../utils/format";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { InventoryExplorer } from "../components/inventory/InventoryExplorer";
import { ItemIcon } from "../components/inventory/ItemIcon";
import { ActivityCard } from "../components/dashboard/ActivityCard";
import { TemperaturesCard } from "../components/dashboard/TemperaturesCard";
import { platformLabels } from "../utils/platform";

interface DashboardPageProps {
  items: InstalledItem[];
  drives?: DriveVolumeInfo[];
  diskAlertsConfig?: DiskAlertsConfig;
  onNavigate?: (page: PageId) => void;
  scannedAtMs: number | null;
  scanDurationMs: number | null;
  scanState: ScanState;
  sizeProgress: SizeScanProgress;
  searchQuery: string;
  onSearchChange?: (value: string) => void;
  selectedItemId: string | null;
  onSelectItem: (item: InstalledItem) => void;
  onRequestUninstall?: (item: InstalledItem) => void;
}

export function DashboardPage({
  items,
  drives = [],
  diskAlertsConfig = DEFAULT_DISK_ALERTS_CONFIG,
  onNavigate,
  scannedAtMs,
  scanDurationMs,
  scanState,
  sizeProgress,
  searchQuery,
  onSearchChange,
  selectedItemId,
  onSelectItem,
  onRequestUninstall,
}: DashboardPageProps) {
  const stats = useMemo(() => computeInventoryStats(items), [items]);
  const hasData = scanState === "ready" || items.length > 0;
  const breakdownByDrive = useMemo(
    () => new Map(stats.driveBreakdown.map((entry) => [entry.drive.toUpperCase(), entry])),
    [stats.driveBreakdown],
  );
  const triggeredAlerts = useMemo(
    () => evaluateDiskAlerts(drives, diskAlertsConfig),
    [drives, diskAlertsConfig],
  );
  const alertDriveKeys = useMemo(
    () => new Set(triggeredAlerts.map((a) => a.volume.drive.toUpperCase())),
    [triggeredAlerts],
  );

  const kpiCards = [
    {
      label: "Logiciels",
      value: hasData ? String(stats.programsCount) : "—",
      hint: hasData
        ? stats.startupActiveCount > 0
          ? `${formatBytes(stats.programsBytes)} · ${stats.startupActiveCount} au démarrage`
          : `${formatBytes(stats.programsBytes)} cumulés`
        : platformLabels().systemSources,
      icon: Package,
      accent: "text-indigo-400 bg-indigo-500/15",
    },
    {
      label: "Jeux vidéo",
      value: hasData ? String(stats.gamesCount) : "—",
      hint: hasData ? `${formatBytes(stats.gamesBytes)} cumulés` : "Steam et autres launchers",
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
      {triggeredAlerts.length > 0 ? (
        <div
          role="alert"
          className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-rose-500/40 bg-rose-500/12 px-4 py-3 text-sm text-rose-100"
        >
          <div className="flex items-start gap-2.5">
            <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-rose-400" />
            <div className="space-y-0.5">
              <p className="font-medium">
                Espace disque faible sur{" "}
                {triggeredAlerts
                  .map(
                    ({ volume, rule }) =>
                      `${formatVolumeName(volume.drive)} (${formatBytes(volume.freeBytes)} libres, seuil ${formatDiskThreshold(rule)})`,
                  )
                  .join(" · ")}
              </p>
              <p className="text-xs text-rose-200/80">
                Libérez de l&apos;espace ou ajustez vos seuils dans Paramètres.
              </p>
            </div>
          </div>
          {onNavigate ? (
            <div className="flex flex-wrap items-center gap-2">
              <Button variant="primary" size="sm" onClick={() => onNavigate("cleanup")}>
                <Sparkles className="h-3.5 w-3.5" />
                Libérer de l&apos;espace
              </Button>
              <Button variant="secondary" size="sm" onClick={() => onNavigate("system-clean")}>
                <Eraser className="h-3.5 w-3.5" />
                Nettoyage système
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}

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
                <h2 className="text-sm font-semibold text-white">
                  {drives.length > 0 ? "État des disques" : "Répartition par disque"}
                </h2>
              </div>
              <span className="text-xs text-zinc-500">
                {drives.length > 0 ? drives.length : stats.driveBreakdown.length} volume(s)
              </span>
            </div>

            {drives.length > 0 ? (
              <div className="space-y-3.5">
                {drives.slice(0, 5).map((vol) => {
                  const usedPct =
                    vol.totalBytes > 0
                      ? Math.min(100, Math.round((vol.usedBytes / vol.totalBytes) * 100))
                      : 0;
                  const tracked = breakdownByDrive.get(vol.drive.toUpperCase());
                  const trackedPct =
                    tracked && vol.totalBytes > 0
                      ? Math.min(usedPct, Math.round((tracked.totalBytes / vol.totalBytes) * 100))
                      : 0;
                  const isBelowThreshold = alertDriveKeys.has(vol.drive.toUpperCase());
                  const barTone = isBelowThreshold
                    ? "bg-rose-500/80"
                    : usedPct >= 80
                      ? "bg-amber-500/80"
                      : "bg-sky-500/70";
                  return (
                    <div key={vol.drive} className="space-y-1.5">
                      <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                        <div className="flex items-center gap-2">
                          <Badge tone="sky">{formatVolumeName(vol.drive)}</Badge>
                          <span className="font-medium text-emerald-300 tabular-nums">
                            {formatBytes(vol.freeBytes)} libres
                          </span>
                          <span className="text-zinc-500 tabular-nums">
                            sur {formatBytes(vol.totalBytes)}
                          </span>
                        </div>
                        <span className="text-zinc-400 tabular-nums">{usedPct}% utilisé</span>
                      </div>
                      <div className="relative h-2 w-full overflow-hidden rounded-full bg-zinc-800/90">
                        <div
                          className={`h-full rounded-full transition-all duration-300 ${barTone}`}
                          style={{ width: `${Math.max(2, usedPct)}%` }}
                        />
                        {trackedPct > 0 ? (
                          <div
                            className="absolute inset-y-0 left-0 rounded-full bg-indigo-400"
                            style={{ width: `${Math.max(1, trackedPct)}%` }}
                          />
                        ) : null}
                      </div>
                      <p className="text-[11px] text-zinc-500 tabular-nums">
                        {tracked
                          ? `Dont ${formatBytes(tracked.totalBytes)} de logiciels & jeux Mokuro (${tracked.count} éléments)`
                          : "Aucun logiciel ou jeu inventorié sur ce volume"}
                      </p>
                    </div>
                  );
                })}
              </div>
            ) : (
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
            )}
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
                      {formatItemSize(item)}
                    </span>
                  </div>
                </button>
              ))}
            </div>
          </Card>
        </section>
      ) : null}

      {/* Live PC activity (RAM, CPU, swap, top apps) & hardware temperatures */}
      <ActivityCard />
      <TemperaturesCard />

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
          onSearchChange={onSearchChange}
          freezeOrder={sizeProgress.active}
          selectedItemId={selectedItemId}
          onSelectItem={onSelectItem}
          onRequestUninstall={onRequestUninstall}
          emptyTitle="Aucun logiciel ou jeu détecté"
        />
      </section>
    </div>
  );
}
