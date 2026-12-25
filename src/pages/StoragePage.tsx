import { useMemo, useState } from "react";
import {
  BarChart3,
  Clock,
  Copy,
  FileText,
  FilterX,
  Flame,
  FolderSearch,
  HardDrive,
  Layers,
  PieChart,
  Sparkles,
} from "lucide-react";
import type { DriveVolumeInfo, InstalledItem, ItemKind } from "../types/inventory";
import {
  computeStorageAnalytics,
  type DormantThresholdDays,
} from "../utils/storageAnalytics";
import {
  formatBytes,
  formatItemSize,
  formatSourceLabel,
  formatVolumeName,
} from "../utils/format";
import { buildStorageReport, downloadTextFile, fileDateStamp } from "../utils/exportFiles";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { EmptyState } from "../components/ui/EmptyState";
import { ItemIcon } from "../components/inventory/ItemIcon";
import {
  CategoryDonutChart,
  DriveStackedBarChart,
} from "../components/storage/StorageCharts";
import { DiskAnalyzerSection } from "../components/storage/DiskAnalyzerSection";
import { DuplicateFinderSection } from "../components/storage/DuplicateFinderSection";
import { isMacPlatform, platformLabels } from "../utils/platform";

interface StoragePageProps {
  items: InstalledItem[];
  drives?: DriveVolumeInfo[];
  privacyMode?: boolean;
  onSelectItem: (item: InstalledItem) => void;
}

const DORMANT_THRESHOLD_OPTIONS: Array<{ value: DormantThresholdDays; label: string }> = [
  { value: 30, label: "30 jours" },
  { value: 90, label: "90 jours" },
  { value: 180, label: "6 mois" },
  { value: 365, label: "1 an" },
];

export function StoragePage({
  items,
  drives = [],
  privacyMode = false,
  onSelectItem,
}: StoragePageProps) {
  const [activeTab, setActiveTab] = useState<"apps" | "files" | "duplicates">("apps");
  const [driveFilter, setDriveFilter] = useState<"all" | string>("all");
  const [kindFilter, setKindFilter] = useState<"all" | ItemKind>("all");
  const [dormantThresholdDays, setDormantThresholdDays] = useState<DormantThresholdDays>(90);

  const analytics = useMemo(
    () =>
      computeStorageAnalytics(items, {
        driveFilter,
        kindFilter,
        dormantThresholdDays,
      }),
    [items, driveFilter, kindFilter, dormantThresholdDays],
  );

  const tabsBar = (
    <div
      role="tablist"
      aria-label="Mode d'analyse du stockage"
      className="inline-flex rounded-xl border border-zinc-800 bg-surface-900/90 p-1"
    >
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === "apps"}
        onClick={() => setActiveTab("apps")}
        className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-2 text-xs font-medium transition-colors cursor-pointer ${
          activeTab === "apps"
            ? "bg-indigo-600 text-white shadow-sm"
            : "text-zinc-400 hover:text-zinc-200"
        }`}
      >
        <HardDrive className="h-3.5 w-3.5" />
        Logiciels &amp; jeux
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === "files"}
        onClick={() => setActiveTab("files")}
        className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-2 text-xs font-medium transition-colors cursor-pointer ${
          activeTab === "files"
            ? "bg-indigo-600 text-white shadow-sm"
            : "text-zinc-400 hover:text-zinc-200"
        }`}
      >
        <FolderSearch className="h-3.5 w-3.5" />
        Analyseur de fichiers
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === "duplicates"}
        onClick={() => setActiveTab("duplicates")}
        className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-2 text-xs font-medium transition-colors cursor-pointer ${
          activeTab === "duplicates"
            ? "bg-indigo-600 text-white shadow-sm"
            : "text-zinc-400 hover:text-zinc-200"
        }`}
      >
        <Copy className="h-3.5 w-3.5" />
        Fichiers en double
      </button>
    </div>
  );

  if (activeTab === "files") {
    return (
      <div className="mx-auto max-w-7xl space-y-6">
        {tabsBar}
        <DiskAnalyzerSection drives={drives} privacyMode={privacyMode} />
      </div>
    );
  }

  if (activeTab === "duplicates") {
    return (
      <div className="mx-auto max-w-7xl space-y-6">
        {tabsBar}
        <DuplicateFinderSection privacyMode={privacyMode} />
      </div>
    );
  }

  if (items.length === 0) {
    return (
      <div className="mx-auto max-w-7xl space-y-6">
        {tabsBar}
        <EmptyState
          icon={HardDrive}
          title="Analyse du stockage par disque"
          description={`Lancez un scan pour visualiser la répartition par volume (${platformLabels().volumeExamples}), le poids des logiciels face aux jeux, les plus volumineux et les programmes dormants.`}
        />
      </div>
    );
  }

  const hasActiveFilters = driveFilter !== "all" || kindFilter !== "all";

  const handleDownloadReport = () => {
    const report = buildStorageReport(analytics, {
      kindLabel: { all: "logiciels et jeux", program: "logiciels", game: "jeux" }[kindFilter],
      driveLabel: driveFilter === "all" ? "tous les volumes" : `volume ${driveFilter}`,
      dormantThresholdDays,
    });
    downloadTextFile(`mokuro-rapport-stockage-${fileDateStamp()}.md`, report, "text/markdown");
  };
  const maxTopItemBytes = Math.max(1, analytics.topHeaviest[0]?.sizeBytes ?? 1);
  const maxDormantBytes = Math.max(1, analytics.dormantHeaviest[0]?.item.sizeBytes ?? 1);
  const driveAnalyticsByLetter = new Map(
    analytics.allDrives.map((d) => [d.drive.toUpperCase(), d]),
  );

  return (
    <div className="mx-auto max-w-7xl space-y-6">
      {tabsBar}
      {/* Interactive filter toolbar */}
      <Card className="p-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-2.5">
            <span className="inline-flex items-center gap-1.5 text-xs font-medium text-zinc-400">
              <BarChart3 className="h-4 w-4 text-sky-400" />
              Périmètre d&apos;analyse
            </span>

            <div className="inline-flex rounded-lg border border-zinc-800 bg-surface-950/90 p-0.5">
              {(
                [
                  { id: "all", label: "Tous" },
                  { id: "program", label: "Logiciels" },
                  { id: "game", label: "Jeux" },
                ] as const
              ).map((tab) => (
                <button
                  key={tab.id}
                  type="button"
                  onClick={() => setKindFilter(tab.id)}
                  className={`rounded-md px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer ${
                    kindFilter === tab.id
                      ? "bg-indigo-600 text-white"
                      : "text-zinc-400 hover:text-zinc-200"
                  }`}
                >
                  {tab.label}
                </button>
              ))}
            </div>

            <select
              aria-label="Filtrer l'analyse par volume"
              value={driveFilter}
              onChange={(e) => setDriveFilter(e.target.value)}
              className="h-8 rounded-lg border border-zinc-800 bg-surface-950/90 px-2.5 text-xs text-zinc-200 focus:border-indigo-500/70 focus:outline-none cursor-pointer"
            >
              <option value="all">Tous les volumes ({analytics.allDrives.length})</option>
              {analytics.allDrives.map((entry) => (
                <option key={entry.drive} value={entry.drive}>
                  {formatVolumeName(entry.drive)} ({formatBytes(entry.totalBytes)})
                </option>
              ))}
            </select>

            {hasActiveFilters ? (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  setDriveFilter("all");
                  setKindFilter("all");
                }}
                className="h-8 px-2.5"
              >
                <FilterX className="h-3.5 w-3.5" />
                Réinitialiser
              </Button>
            ) : null}
          </div>

          <div className="flex items-center gap-3">
            <span className="text-xs text-zinc-500">
              Astuce : cliquez sur un disque ou une catégorie pour filtrer toute la vue
            </span>
            <Button
              variant="secondary"
              size="sm"
              onClick={handleDownloadReport}
              title="Rapport Markdown du périmètre affiché (sans chemins)"
              className="h-8"
            >
              <FileText className="h-3.5 w-3.5" />
              Rapport
            </Button>
          </div>
        </div>
      </Card>

      {/* Capacité réelle et espace libre des volumes */}
      {drives.length > 0 ? (
        <section
          className="grid gap-4 sm:grid-cols-2 xl:grid-cols-3"
          aria-label="Capacité réelle des volumes"
        >
          {drives.map((vol) => {
            const usedPct =
              vol.totalBytes > 0
                ? Math.min(100, Math.round((vol.usedBytes / vol.totalBytes) * 100))
                : 0;
            const tracked = driveAnalyticsByLetter.get(vol.drive.toUpperCase());
            const trackedPct =
              tracked && vol.totalBytes > 0
                ? Math.min(usedPct, Math.round((tracked.totalBytes / vol.totalBytes) * 100))
                : 0;
            const isSelected = driveFilter.toUpperCase() === vol.drive.toUpperCase();
            const barTone =
              usedPct >= 90
                ? "bg-rose-500/80"
                : usedPct >= 80
                  ? "bg-amber-500/80"
                  : "bg-sky-500/70";
            return (
              <button
                key={vol.drive}
                type="button"
                onClick={() =>
                  setDriveFilter((prev) =>
                    prev.toUpperCase() === vol.drive.toUpperCase() ? "all" : vol.drive,
                  )
                }
                className={`rounded-2xl border p-4 text-left transition-colors cursor-pointer ${
                  isSelected
                    ? "border-indigo-500/50 bg-indigo-500/10"
                    : "border-zinc-800/80 bg-surface-900/90 hover:border-zinc-700"
                }`}
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <HardDrive className="h-4 w-4 text-sky-400" />
                    <span className="text-sm font-semibold text-white">
                      {formatVolumeName(vol.drive)}
                    </span>
                  </div>
                  <Badge tone={usedPct >= 90 ? "rose" : usedPct >= 80 ? "amber" : "sky"}>
                    {usedPct}% utilisé
                  </Badge>
                </div>

                <p className="mt-2.5 text-lg font-semibold text-emerald-300 tabular-nums">
                  {formatBytes(vol.freeBytes)} libres{" "}
                  <span className="text-xs font-normal text-zinc-400">
                    sur {formatBytes(vol.totalBytes)}
                  </span>
                </p>

                <div className="relative mt-2.5 h-2 w-full overflow-hidden rounded-full bg-zinc-800/90">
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

                <p className="mt-2 text-xs text-zinc-500 tabular-nums">
                  {formatBytes(vol.usedBytes)} utilisés au total
                  {tracked
                    ? ` · dont ${formatBytes(tracked.totalBytes)} logiciels & jeux (${tracked.totalCount})`
                    : ""}
                </p>
              </button>
            );
          })}
        </section>
      ) : null}

      {isMacPlatform() ? (
        <p className="text-xs text-zinc-500">
          L&apos;espace libre inclut l&apos;espace que macOS peut récupérer, comme dans le Finder.
          Les copies instantanées (clones APFS) partagent leurs données mais comptent chacune en
          entier : la somme des tailles peut dépasser l&apos;espace réellement occupé.
        </p>
      ) : null}

      {/* KPI Row */}
      <section className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4" aria-label="Synthèse du stockage">
        <Card className="p-5">
          <p className="text-xs font-medium text-zinc-400">Logiciels &amp; jeux analysés</p>
          <p className="mt-2 text-2xl font-semibold tracking-tight text-white tabular-nums">
            {formatBytes(analytics.scopedBytes)}
          </p>
          <p className="mt-2 text-xs text-zinc-500">
            {analytics.scopedCount} élément(s) dans le périmètre
          </p>
        </Card>

        <Card className="p-5">
          <p className="text-xs font-medium text-zinc-400">Répartition Jeux / Logiciels</p>
          <p className="mt-2 text-2xl font-semibold tracking-tight text-white tabular-nums">
            {analytics.gamesPercent}% / {analytics.programsPercent}%
          </p>
          <p className="mt-2 text-xs text-zinc-500">
            {formatBytes(analytics.gamesBytes)} jeux · {formatBytes(analytics.programsBytes)} logiciels
          </p>
        </Card>

        <Card className="p-5">
          <p className="text-xs font-medium text-zinc-400">Volume le plus chargé</p>
          <p className="mt-2 text-2xl font-semibold tracking-tight text-white tabular-nums">
            {analytics.heaviestDrive ? analytics.heaviestDrive.drive : "—"}
          </p>
          <p className="mt-2 text-xs text-zinc-500">
            {analytics.heaviestDrive
              ? `${formatBytes(analytics.heaviestDrive.totalBytes)} (${analytics.heaviestDrive.percent}% du total)`
              : "Aucun volume détecté"}
          </p>
        </Card>

        <Card className="p-5">
          <div className="flex items-center justify-between">
            <p className="text-xs font-medium text-zinc-400">
              Dormants (≥ {dormantThresholdDays} j)
            </p>
            <Sparkles className="h-4 w-4 text-amber-400" />
          </div>
          <p className="mt-2 text-2xl font-semibold tracking-tight text-amber-300 tabular-nums">
            {formatBytes(analytics.dormantTotalBytes)}
          </p>
          <p className="mt-2 text-xs text-zinc-500">
            {analytics.dormantTotalCount} élément(s) potentiellement récupérable(s)
          </p>
          {analytics.unknownUsageTotalCount > 0 ? (
            <p className="mt-1 text-xs text-zinc-500">
              Usage inconnu, non compté : {analytics.unknownUsageTotalCount} (
              {formatBytes(analytics.unknownUsageTotalBytes)})
            </p>
          ) : null}
        </Card>
      </section>

      {/* Main interactive charts: Category Donut + Drive Stacked Bars */}
      <div className="grid gap-6 lg:grid-cols-2">
        <Card className="p-6 space-y-5">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2">
              <PieChart className="h-4 w-4 text-indigo-400" />
              <h2 className="text-base font-semibold text-white">Logiciels vs Jeux vidéo</h2>
            </div>
            {kindFilter !== "all" ? (
              <Badge tone={kindFilter === "game" ? "emerald" : "indigo"}>
                Filtre : {kindFilter === "game" ? "Jeux" : "Logiciels"}
              </Badge>
            ) : null}
          </div>

          <CategoryDonutChart
            programsBytes={analytics.programsBytes}
            gamesBytes={analytics.gamesBytes}
            programsCount={analytics.programsCount}
            gamesCount={analytics.gamesCount}
            activeKind={kindFilter}
            onSelectKind={setKindFilter}
          />

          {/* Source breakdown mini-bars */}
          <div className="border-t border-zinc-800/80 pt-4 space-y-2.5">
            <h3 className="text-xs font-semibold uppercase tracking-wider text-zinc-400">
              Répartition par source
            </h3>
            <div className="space-y-2">
              {analytics.sourceBreakdown.slice(0, 5).map((entry) => (
                <div key={entry.source} className="space-y-1">
                  <div className="flex items-center justify-between text-xs">
                    <span className="text-zinc-300">
                      {formatSourceLabel(entry.source)}{" "}
                      <span className="text-zinc-500">({entry.count})</span>
                    </span>
                    <span className="font-medium text-zinc-200 tabular-nums">
                      {formatBytes(entry.totalBytes)}{" "}
                      <span className="text-zinc-500">({entry.percent}%)</span>
                    </span>
                  </div>
                  <div className="h-1.5 w-full overflow-hidden rounded-full bg-zinc-800">
                    <div
                      className="h-full rounded-full bg-sky-500/80"
                      style={{ width: `${Math.max(2, entry.percent)}%` }}
                    />
                  </div>
                </div>
              ))}
            </div>
          </div>
        </Card>

        <Card className="p-6 space-y-5">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2">
              <HardDrive className="h-4 w-4 text-sky-400" />
              <h2 className="text-base font-semibold text-white">Espace occupé par volume</h2>
            </div>
            <div className="flex items-center gap-3 text-[11px] text-zinc-400">
              <span className="inline-flex items-center gap-1.5">
                <span className="h-2 w-2 rounded-full bg-indigo-500" />
                Logiciels
              </span>
              <span className="inline-flex items-center gap-1.5">
                <span className="h-2 w-2 rounded-full bg-emerald-500" />
                Jeux
              </span>
            </div>
          </div>

          <DriveStackedBarChart
            drives={analytics.allDrives}
            selectedDrive={driveFilter}
            onSelectDrive={setDriveFilter}
          />
        </Card>
      </div>

      {/* Size Distribution Buckets */}
      <Card className="p-6 space-y-4">
        <div className="flex items-center gap-2">
          <Layers className="h-4 w-4 text-indigo-400" />
          <h2 className="text-base font-semibold text-white">Distribution par tranche de taille</h2>
        </div>

        <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-5">
          {analytics.sizeDistribution.map((bucket) => (
            <div
              key={bucket.id}
              className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-3.5 space-y-1.5"
            >
              <div className="flex items-center justify-between text-xs">
                <span className="font-medium text-zinc-200">{bucket.label}</span>
                <Badge tone="neutral">{bucket.count}</Badge>
              </div>
              <p className="text-sm font-semibold text-white tabular-nums">
                {bucket.id === "unknown" ? "—" : formatBytes(bucket.totalBytes)}
              </p>
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-zinc-800">
                <div
                  className="h-full rounded-full bg-gradient-to-r from-indigo-500 to-sky-400"
                  style={{ width: `${bucket.id === "unknown" ? 0 : Math.max(bucket.count > 0 ? 4 : 0, bucket.percentOfBytes)}%` }}
                />
              </div>
            </div>
          ))}
        </div>
      </Card>

      {/* Actionable rankings: Top Heaviest & Dormant Heaviest */}
      <div className="grid gap-6 lg:grid-cols-2">
        <Card className="p-6 space-y-4">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2">
              <Flame className="h-4 w-4 text-amber-400" />
              <h2 className="text-base font-semibold text-white">Top des plus volumineux</h2>
            </div>
            <span className="text-xs text-zinc-500">Top {analytics.topHeaviest.length}</span>
          </div>

          {analytics.topHeaviest.length === 0 ? (
            <p className="text-sm text-zinc-500">Aucun programme avec taille mesurée dans ce périmètre.</p>
          ) : (
            <div className="space-y-2">
              {analytics.topHeaviest.map((item) => {
                const ratioPct = Math.max(
                  4,
                  Math.round(((item.sizeBytes ?? 0) / maxTopItemBytes) * 100),
                );
                return (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => onSelectItem(item)}
                    className="block w-full rounded-xl border border-zinc-800/70 bg-surface-950/50 p-3 text-left transition-colors hover:border-indigo-500/40 hover:bg-surface-850/70 cursor-pointer"
                  >
                    <div className="flex items-center justify-between gap-3">
                      <div className="flex items-center gap-2.5 min-w-0">
                        <ItemIcon item={item} size="sm" />
                        <div className="min-w-0">
                          <div className="truncate text-sm font-medium text-zinc-100">
                            {item.name}
                          </div>
                          <div className="truncate text-xs text-zinc-500">
                            {formatSourceLabel(item.source)}
                            {item.drive ? ` · ${item.drive}` : ""}
                          </div>
                        </div>
                      </div>
                      <span className="shrink-0 text-sm font-semibold text-zinc-100 tabular-nums">
                        {formatItemSize(item)}
                      </span>
                    </div>
                    <div className="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-zinc-800">
                      <div
                        className={`h-full rounded-full ${
                          item.kind === "game" ? "bg-emerald-500" : "bg-indigo-500"
                        }`}
                        style={{ width: `${ratioPct}%` }}
                      />
                    </div>
                  </button>
                );
              })}
            </div>
          )}
        </Card>

        <Card className="p-6 space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Clock className="h-4 w-4 text-amber-400" />
              <h2 className="text-base font-semibold text-white">
                Programmes dormants les plus lourds
              </h2>
            </div>

            <div className="inline-flex rounded-lg border border-zinc-800 bg-surface-950/90 p-0.5">
              {DORMANT_THRESHOLD_OPTIONS.map((opt) => (
                <button
                  key={opt.value}
                  type="button"
                  onClick={() => setDormantThresholdDays(opt.value)}
                  className={`rounded-md px-2 py-1 text-[11px] font-medium transition-colors cursor-pointer ${
                    dormantThresholdDays === opt.value
                      ? "bg-amber-500/25 text-amber-200"
                      : "text-zinc-400 hover:text-zinc-200"
                  }`}
                >
                  {opt.label}
                </button>
              ))}
            </div>
          </div>

          {analytics.dormantHeaviest.length === 0 ? (
            <p className="rounded-xl border border-zinc-800/70 bg-surface-950/50 p-4 text-sm text-zinc-400">
              Aucun programme ou jeu inactif depuis plus de {dormantThresholdDays} jours dans ce
              périmètre.
            </p>
          ) : (
            <div className="space-y-2">
              {analytics.dormantHeaviest.map((entry) => {
                const { item } = entry;
                const ratioPct = Math.max(
                  4,
                  Math.round(((item.sizeBytes ?? 0) / maxDormantBytes) * 100),
                );
                return (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => onSelectItem(item)}
                    className="block w-full rounded-xl border border-zinc-800/70 bg-surface-950/50 p-3 text-left transition-colors hover:border-amber-500/40 hover:bg-surface-850/70 cursor-pointer"
                  >
                    <div className="flex items-center justify-between gap-3">
                      <div className="flex items-center gap-2.5 min-w-0">
                        <ItemIcon item={item} size="sm" />
                        <div className="min-w-0">
                          <div className="truncate text-sm font-medium text-zinc-100">
                            {item.name}
                          </div>
                          <div className="truncate text-xs text-zinc-500">
                            Inactif depuis {entry.inactiveDays} j (utilisé le {entry.lastUsedAt})
                          </div>
                        </div>
                      </div>
                      <div className="flex items-center gap-2 shrink-0">
                        {item.drive ? <Badge tone="neutral">{item.drive}</Badge> : null}
                        <span className="text-sm font-semibold text-amber-300 tabular-nums">
                          {formatItemSize(item)}
                        </span>
                      </div>
                    </div>
                    <div className="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-zinc-800">
                      <div
                        className="h-full rounded-full bg-amber-500/80"
                        style={{ width: `${ratioPct}%` }}
                      />
                    </div>
                  </button>
                );
              })}
            </div>
          )}

          {analytics.unknownUsageTotalCount > 0 ? (
            <div className="space-y-2 border-t border-zinc-800/70 pt-4">
              <h3 className="text-sm font-medium text-zinc-200">
                Usage inconnu ({analytics.unknownUsageTotalCount})
              </h3>
              <p className="text-xs text-zinc-500">
                Aucune trace d&apos;utilisation trouvée : ces éléments peuvent servir tous les
                jours. Les plus lourds :
              </p>
              {analytics.unknownUsageHeaviest.map((item) => (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => onSelectItem(item)}
                  className="flex w-full items-center justify-between gap-3 rounded-xl border border-zinc-800/70 bg-surface-950/50 px-3 py-2 text-left transition-colors hover:border-zinc-600 hover:bg-surface-850/70 cursor-pointer"
                >
                  <span className="truncate text-sm text-zinc-200">{item.name}</span>
                  <span className="shrink-0 text-sm text-zinc-400 tabular-nums">
                    {formatItemSize(item)}
                  </span>
                </button>
              ))}
            </div>
          ) : null}
        </Card>
      </div>
    </div>
  );
}
