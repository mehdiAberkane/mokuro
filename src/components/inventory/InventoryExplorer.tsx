import { useMemo, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  ArrowUpDown,
  Check,
  Copy,
  FilterX,
  FolderOpen,
  Gamepad2,
  LayoutGrid,
  List,
  Package,
  ShieldAlert,
  SlidersHorizontal,
  Trash2,
  Zap,
} from "lucide-react";
import type { InstalledItem, ItemKind, ItemSource } from "../../types/inventory";
import { openItemLocation } from "../../services/inventoryService";
import {
  extractFilterFacets,
  filterAndSortItems,
  isItemObsolete,
  type ActivityFilter,
  type SizeBucket,
  type SortDirection,
  type SortField,
  type StartupFilter,
  type ViewMode,
} from "../../utils/inventoryFilter";
import { daysSinceIsoDate } from "../../utils/storageAnalytics";
import {
  formatBytes,
  formatItemSize,
  formatSizeSourceLabel,
  formatSourceLabel,
} from "../../utils/format";
import { Card } from "../ui/Card";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { EmptyState } from "../ui/EmptyState";
import { ItemIcon } from "./ItemIcon";

interface InventoryExplorerProps {
  items: InstalledItem[];
  searchQuery: string;
  lockedKind?: ItemKind;
  initialDriveFilter?: string;
  selectedItemId: string | null;
  onSelectItem: (item: InstalledItem) => void;
  onRequestUninstall?: (item: InstalledItem) => void;
  emptyTitle?: string;
  emptyDescription?: string;
}

const SIZE_BUCKET_OPTIONS: Array<{ value: SizeBucket; label: string }> = [
  { value: "all", label: "Toutes les tailles" },
  { value: "gt_10gb", label: "> 10 Go" },
  { value: "1gb_10gb", label: "1 Go – 10 Go" },
  { value: "100mb_1gb", label: "100 Mo – 1 Go" },
  { value: "lt_100mb", label: "< 100 Mo" },
  { value: "unknown", label: "Taille inconnue" },
];

const ACTIVITY_FILTER_OPTIONS: Array<{ value: ActivityFilter; label: string }> = [
  { value: "all", label: "Toute activité" },
  { value: "recent_30d", label: "Actifs (< 30 j)" },
  { value: "dormant_90d", label: "Dormants (≥ 90 j)" },
  { value: "obsolete_2y", label: "Obsolètes (> 2 ans)" },
  { value: "never_detected", label: "Non détectée" },
];

const STARTUP_FILTER_OPTIONS: Array<{ value: StartupFilter; label: string }> = [
  { value: "all", label: "Tout démarrage" },
  { value: "active", label: "Actif au démarrage" },
  { value: "disabled", label: "Démarrage désactivé" },
  { value: "any", label: "Au démarrage (tous)" },
];

const SORT_OPTIONS: Array<{ value: SortField; label: string }> = [
  { value: "size", label: "Taille" },
  { value: "name", label: "Nom" },
  { value: "installDate", label: "Date d'installation" },
  { value: "lastUsed", label: "Dernière utilisation" },
  { value: "publisher", label: "Éditeur" },
];

export function InventoryExplorer({
  items,
  searchQuery,
  lockedKind,
  initialDriveFilter = "all",
  selectedItemId,
  onSelectItem,
  onRequestUninstall,
  emptyTitle = "Aucun élément trouvé",
  emptyDescription = "Ajustez vos filtres ou cliquez sur « Rafraîchir » pour lancer un nouveau scan.",
}: InventoryExplorerProps) {
  const [kindFilter, setKindFilter] = useState<"all" | ItemKind>(lockedKind ?? "all");
  const [sourceFilter, setSourceFilter] = useState<"all" | ItemSource>("all");
  const [driveFilter, setDriveFilter] = useState<"all" | string>(initialDriveFilter);
  const [publisherFilter, setPublisherFilter] = useState<"all" | string>("all");
  const [sizeBucket, setSizeBucket] = useState<SizeBucket>("all");
  const [activityFilter, setActivityFilter] = useState<ActivityFilter>("all");
  const [startupFilter, setStartupFilter] = useState<StartupFilter>("all");
  const [sortField, setSortField] = useState<SortField>("size");
  const [sortDirection, setSortDirection] = useState<SortDirection>("desc");
  const [viewMode, setViewMode] = useState<ViewMode>("table");
  const [copiedPathId, setCopiedPathId] = useState<string | null>(null);
  const [quickActionError, setQuickActionError] = useState<string | null>(null);

  const handleQuickOpenFolder = async (item: InstalledItem) => {
    setQuickActionError(null);
    try {
      await openItemLocation(item.id);
    } catch (err) {
      setQuickActionError(
        `${item.name} : ${err instanceof Error ? err.message : String(err)}`,
      );
    }
  };

  const handleQuickCopyPath = async (item: InstalledItem) => {
    if (!item.installLocation) return;
    try {
      await navigator.clipboard.writeText(item.installLocation);
      setCopiedPathId(item.id);
      window.setTimeout(() => {
        setCopiedPathId((prev) => (prev === item.id ? null : prev));
      }, 1800);
    } catch {
      // Presse-papiers indisponible
    }
  };

  const handleQuickUninstall = (item: InstalledItem) => {
    if (onRequestUninstall) {
      onRequestUninstall(item);
    } else {
      onSelectItem(item);
    }
  };

  // Synchronise un éventuel filtre de lecteur externe (ex. clic sur un disque dans Dashboard)
  const effectiveKind = lockedKind ?? kindFilter;

  const baseItems = useMemo(
    () => (lockedKind ? items.filter((i) => i.kind === lockedKind) : items),
    [items, lockedKind],
  );

  const facets = useMemo(() => extractFilterFacets(baseItems), [baseItems]);

  const filteredItems = useMemo(
    () =>
      filterAndSortItems(baseItems, {
        searchQuery,
        kind: effectiveKind,
        source: sourceFilter,
        drive: driveFilter,
        publisher: publisherFilter,
        sizeBucket,
        activity: activityFilter,
        startup: startupFilter,
        sortField,
        sortDirection,
      }),
    [
      baseItems,
      searchQuery,
      effectiveKind,
      sourceFilter,
      driveFilter,
      publisherFilter,
      sizeBucket,
      activityFilter,
      startupFilter,
      sortField,
      sortDirection,
    ],
  );

  const filteredBytes = useMemo(
    () => filteredItems.reduce((acc, item) => acc + (item.sizeBytes ?? 0), 0),
    [filteredItems],
  );

  const hasActiveFilters =
    (!lockedKind && kindFilter !== "all") ||
    sourceFilter !== "all" ||
    driveFilter !== "all" ||
    publisherFilter !== "all" ||
    sizeBucket !== "all" ||
    activityFilter !== "all" ||
    startupFilter !== "all";

  const resetFilters = () => {
    if (!lockedKind) setKindFilter("all");
    setSourceFilter("all");
    setDriveFilter("all");
    setPublisherFilter("all");
    setSizeBucket("all");
    setActivityFilter("all");
    setStartupFilter("all");
  };

  const toggleColumnSort = (field: SortField) => {
    if (sortField === field) {
      setSortDirection((prev) => (prev === "asc" ? "desc" : "asc"));
    } else {
      setSortField(field);
      setSortDirection(field === "name" || field === "publisher" ? "asc" : "desc");
    }
  };

  const renderSortIcon = (field: SortField) => {
    if (sortField !== field) {
      return <ArrowUpDown className="h-3.5 w-3.5 text-zinc-600" />;
    }
    return sortDirection === "asc" ? (
      <ArrowUp className="h-3.5 w-3.5 text-indigo-400" />
    ) : (
      <ArrowDown className="h-3.5 w-3.5 text-indigo-400" />
    );
  };

  const selectClass =
    "h-8 rounded-lg border border-zinc-800 bg-surface-950/90 px-2.5 text-xs text-zinc-200 focus:border-indigo-500/70 focus:outline-none cursor-pointer";

  return (
    <div className="space-y-4">
      {/* Filter & toolbar bar */}
      <Card className="p-3.5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-2">
            <span className="inline-flex items-center gap-1.5 pr-1 text-xs font-medium text-zinc-400">
              <SlidersHorizontal className="h-3.5 w-3.5 text-indigo-400" />
              Filtres
            </span>

            {!lockedKind ? (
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
            ) : null}

            <select
              aria-label="Filtrer par source"
              value={sourceFilter}
              onChange={(e) => setSourceFilter(e.target.value as "all" | ItemSource)}
              className={selectClass}
            >
              <option value="all">Toutes les sources</option>
              {facets.sources.map((src) => (
                <option key={src} value={src}>
                  {formatSourceLabel(src)}
                </option>
              ))}
            </select>

            <select
              aria-label="Filtrer par lecteur"
              value={driveFilter}
              onChange={(e) => setDriveFilter(e.target.value)}
              className={selectClass}
            >
              <option value="all">Tous les disques</option>
              {facets.drives.map((drive) => (
                <option key={drive} value={drive}>
                  Disque {drive}
                </option>
              ))}
            </select>

            <select
              aria-label="Filtrer par taille"
              value={sizeBucket}
              onChange={(e) => setSizeBucket(e.target.value as SizeBucket)}
              className={selectClass}
            >
              {SIZE_BUCKET_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </select>

            <select
              aria-label="Filtrer par activité"
              value={activityFilter}
              onChange={(e) => setActivityFilter(e.target.value as ActivityFilter)}
              className={selectClass}
            >
              {ACTIVITY_FILTER_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </select>

            <select
              aria-label="Filtrer par démarrage Windows"
              value={startupFilter}
              onChange={(e) => setStartupFilter(e.target.value as StartupFilter)}
              className={selectClass}
            >
              {STARTUP_FILTER_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </select>

            {facets.publishers.length > 0 ? (
              <select
                aria-label="Filtrer par éditeur"
                value={publisherFilter}
                onChange={(e) => setPublisherFilter(e.target.value)}
                className={`${selectClass} max-w-44`}
              >
                <option value="all">Tous les éditeurs</option>
                {facets.publishers.slice(0, 60).map((pub) => (
                  <option key={pub} value={pub}>
                    {pub}
                  </option>
                ))}
              </select>
            ) : null}

            {hasActiveFilters ? (
              <Button variant="ghost" size="sm" onClick={resetFilters} className="h-8 px-2.5">
                <FilterX className="h-3.5 w-3.5" />
                Réinitialiser
              </Button>
            ) : null}
          </div>

          <div className="flex items-center gap-2">
            <select
              aria-label="Trier par"
              value={sortField}
              onChange={(e) => setSortField(e.target.value as SortField)}
              className={selectClass}
            >
              {SORT_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  Tri : {opt.label}
                </option>
              ))}
            </select>

            <Button
              variant="secondary"
              size="sm"
              onClick={() => setSortDirection((prev) => (prev === "asc" ? "desc" : "asc"))}
              aria-label={
                sortDirection === "asc" ? "Passer en ordre décroissant" : "Passer en ordre croissant"
              }
              className="h-8 w-8 px-0"
            >
              {sortDirection === "asc" ? (
                <ArrowUp className="h-3.5 w-3.5" />
              ) : (
                <ArrowDown className="h-3.5 w-3.5" />
              )}
            </Button>

            <div className="inline-flex rounded-lg border border-zinc-800 bg-surface-950/90 p-0.5">
              <button
                type="button"
                onClick={() => setViewMode("table")}
                aria-label="Vue tableau"
                aria-pressed={viewMode === "table"}
                className={`rounded-md p-1.5 transition-colors cursor-pointer ${
                  viewMode === "table"
                    ? "bg-surface-700 text-white"
                    : "text-zinc-500 hover:text-zinc-200"
                }`}
              >
                <List className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                onClick={() => setViewMode("grid")}
                aria-label="Vue grille"
                aria-pressed={viewMode === "grid"}
                className={`rounded-md p-1.5 transition-colors cursor-pointer ${
                  viewMode === "grid"
                    ? "bg-surface-700 text-white"
                    : "text-zinc-500 hover:text-zinc-200"
                }`}
              >
                <LayoutGrid className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
        </div>

        <div className="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-zinc-800/70 pt-2.5 text-xs text-zinc-400">
          <span>
            <strong className="text-zinc-100 tabular-nums">{filteredItems.length}</strong>{" "}
            résultat(s) sur <span className="tabular-nums">{baseItems.length}</span>
          </span>
          <span>
            Volume filtré :{" "}
            <strong className="text-zinc-200 tabular-nums">{formatBytes(filteredBytes)}</strong>
          </span>
        </div>
      </Card>

      {quickActionError ? (
        <div className="flex items-center justify-between gap-3 rounded-xl border border-rose-500/35 bg-rose-500/10 px-4 py-2.5 text-xs text-rose-200">
          <div className="flex items-center gap-2 min-w-0">
            <ShieldAlert className="h-4 w-4 shrink-0 text-rose-400" />
            <span className="truncate">{quickActionError}</span>
          </div>
          <button
            type="button"
            onClick={() => setQuickActionError(null)}
            className="text-rose-300 hover:text-white cursor-pointer shrink-0"
          >
            Fermer
          </button>
        </div>
      ) : null}

      {/* Results */}
      {filteredItems.length === 0 ? (
        <EmptyState
          icon={lockedKind === "game" ? Gamepad2 : Package}
          title={
            searchQuery
              ? `Aucun résultat pour « ${searchQuery} »`
              : emptyTitle
          }
          description={emptyDescription}
          action={
            hasActiveFilters ? (
              <Button variant="secondary" size="sm" onClick={resetFilters}>
                <FilterX className="h-4 w-4" />
                Réinitialiser les filtres
              </Button>
            ) : undefined
          }
        />
      ) : viewMode === "table" ? (
        <Card className="overflow-hidden">
          <div className="overflow-x-auto">
            <table className="w-full text-left text-sm">
              <thead className="border-b border-zinc-800/80 bg-surface-950/60 text-xs uppercase tracking-wider text-zinc-500">
                <tr>
                  <th className="px-4 py-3 font-medium">
                    <button
                      type="button"
                      onClick={() => toggleColumnSort("name")}
                      className="inline-flex items-center gap-1.5 hover:text-zinc-200 cursor-pointer"
                    >
                      <span>Nom</span>
                      {renderSortIcon("name")}
                    </button>
                  </th>
                  <th className="px-4 py-3 font-medium">Version</th>
                  <th className="px-4 py-3 font-medium">
                    <button
                      type="button"
                      onClick={() => toggleColumnSort("size")}
                      className="inline-flex items-center gap-1.5 hover:text-zinc-200 cursor-pointer"
                    >
                      <span>Taille</span>
                      {renderSortIcon("size")}
                    </button>
                  </th>
                  <th className="px-4 py-3 font-medium">Disque</th>
                  <th className="px-4 py-3 font-medium">
                    <button
                      type="button"
                      onClick={() => toggleColumnSort("installDate")}
                      className="inline-flex items-center gap-1.5 hover:text-zinc-200 cursor-pointer"
                    >
                      <span>Installé</span>
                      {renderSortIcon("installDate")}
                    </button>
                  </th>
                  <th className="px-4 py-3 font-medium">
                    <button
                      type="button"
                      onClick={() => toggleColumnSort("lastUsed")}
                      className="inline-flex items-center gap-1.5 hover:text-zinc-200 cursor-pointer"
                    >
                      <span>Dernière util.</span>
                      {renderSortIcon("lastUsed")}
                    </button>
                  </th>
                  <th className="px-4 py-3 font-medium">Source</th>
                  <th className="px-4 py-3 font-medium text-right">Actions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-zinc-800/60">
                {filteredItems.map((item) => {
                  const isGame = item.kind === "game";
                  const isSelected = selectedItemId === item.id;
                  return (
                    <tr
                      key={item.id}
                      onClick={() => onSelectItem(item)}
                      className={`cursor-pointer transition-colors ${
                        isSelected
                          ? "bg-indigo-500/15"
                          : "hover:bg-surface-850/90"
                      }`}
                    >
                      <td className="px-4 py-3">
                        <div className="flex items-center gap-3 min-w-0">
                          <ItemIcon item={item} size="md" />
                          <div className="min-w-0">
                            <div className="flex items-center gap-2 min-w-0">
                              <span className="truncate font-medium text-zinc-100">
                                {item.name}
                              </span>
                              {item.startupImpact === "active" ? (
                                <Badge tone="amber" className="shrink-0 gap-1">
                                  <Zap className="h-3 w-3" />
                                  Actif au démarrage
                                </Badge>
                              ) : null}
                            </div>
                            <div className="truncate text-xs text-zinc-500">
                              {item.publisher ?? item.installLocation ?? "—"}
                            </div>
                          </div>
                        </div>
                      </td>
                      <td className="px-4 py-3 font-mono text-xs text-zinc-400">
                        {item.version ?? "—"}
                      </td>
                      <td
                        className="px-4 py-3 tabular-nums text-zinc-200"
                        title={formatSizeSourceLabel(item.sizeSource)}
                      >
                        <div className="font-medium">{formatItemSize(item)}</div>
                        <div className="text-[11px] text-zinc-500">
                          {formatSizeSourceLabel(item.sizeSource)}
                        </div>
                      </td>
                      <td className="px-4 py-3">
                        {item.drive ? (
                          <Badge tone="sky">{item.drive}</Badge>
                        ) : (
                          <span className="text-xs text-zinc-600">—</span>
                        )}
                      </td>
                      <td className="px-4 py-3 font-mono text-xs">
                        {item.installDate ? (
                          <span
                            className={
                              isItemObsolete(item) ? "text-amber-300" : "text-zinc-400"
                            }
                            title={
                              isItemObsolete(item)
                                ? "Non mis à jour depuis plus de 2 ans"
                                : undefined
                            }
                          >
                            {item.installDate}
                          </span>
                        ) : (
                          <span className="text-zinc-600">—</span>
                        )}
                      </td>
                      <td className="px-4 py-3 font-mono text-xs">
                        {(() => {
                          if (!item.lastUsedAt) {
                            return <span className="text-zinc-600">—</span>;
                          }
                          const days = daysSinceIsoDate(item.lastUsedAt, Date.now());
                          if (days !== null && days >= 90) {
                            return (
                              <span
                                className="text-amber-300"
                                title={`Inactif depuis ${days} jours`}
                              >
                                {item.lastUsedAt}
                              </span>
                            );
                          }
                          return (
                            <span
                              className="text-emerald-300"
                              title={days !== null ? `Utilisé il y a ${days} j` : undefined}
                            >
                              {item.lastUsedAt}
                            </span>
                          );
                        })()}
                      </td>
                      <td className="px-4 py-3">
                        <Badge tone={isGame ? "emerald" : "neutral"}>
                          {formatSourceLabel(item.source)}
                        </Badge>
                      </td>
                      <td
                        className="px-4 py-3 text-right"
                        onClick={(e) => e.stopPropagation()}
                      >
                        <div className="inline-flex items-center justify-end gap-1">
                          {item.installLocation ? (
                            <>
                              <button
                                type="button"
                                title="Ouvrir le dossier d'installation"
                                aria-label={`Ouvrir le dossier de ${item.name}`}
                                onClick={() => void handleQuickOpenFolder(item)}
                                className="rounded-md p-1.5 text-zinc-400 transition-colors hover:bg-surface-700 hover:text-white cursor-pointer"
                              >
                                <FolderOpen className="h-3.5 w-3.5" />
                              </button>
                              <button
                                type="button"
                                title="Copier le chemin d'installation"
                                aria-label={`Copier le chemin de ${item.name}`}
                                onClick={() => void handleQuickCopyPath(item)}
                                className="rounded-md p-1.5 text-zinc-400 transition-colors hover:bg-surface-700 hover:text-white cursor-pointer"
                              >
                                {copiedPathId === item.id ? (
                                  <Check className="h-3.5 w-3.5 text-emerald-400" />
                                ) : (
                                  <Copy className="h-3.5 w-3.5" />
                                )}
                              </button>
                            </>
                          ) : null}
                          {item.uninstallString ? (
                            <button
                              type="button"
                              title="Désinstaller (avec confirmation)"
                              aria-label={`Désinstaller ${item.name}`}
                              onClick={() => handleQuickUninstall(item)}
                              className="rounded-md p-1.5 text-zinc-400 transition-colors hover:bg-rose-500/20 hover:text-rose-300 cursor-pointer"
                            >
                              <Trash2 className="h-3.5 w-3.5" />
                            </button>
                          ) : null}
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </Card>
      ) : (
        <div className="grid gap-3.5 sm:grid-cols-2 lg:grid-cols-3">
          {filteredItems.map((item) => {
            const isGame = item.kind === "game";
            const isSelected = selectedItemId === item.id;
            return (
              <Card
                key={item.id}
                interactive
                onClick={() => onSelectItem(item)}
                className={`cursor-pointer p-4 space-y-3 ${
                  isSelected ? "border-indigo-500/60 bg-indigo-500/10" : ""
                }`}
              >
                <div className="flex items-start justify-between gap-2">
                  <div className="flex items-center gap-2.5 min-w-0">
                    <ItemIcon item={item} size="md" />
                    <div className="min-w-0">
                      <h3 className="truncate text-sm font-semibold text-zinc-100" title={item.name}>
                        {item.name}
                      </h3>
                      <p className="truncate text-xs text-zinc-500">
                        {item.publisher ?? "Éditeur inconnu"}
                      </p>
                    </div>
                  </div>
                  <div className="flex items-center gap-1.5 shrink-0">
                    {item.startupImpact === "active" ? (
                      <Badge tone="amber" className="gap-1">
                        <Zap className="h-3 w-3" />
                        Démarrage
                      </Badge>
                    ) : null}
                    <Badge tone={isGame ? "emerald" : "neutral"}>
                      {formatSourceLabel(item.source)}
                    </Badge>
                  </div>
                </div>

                <div className="flex items-center justify-between border-t border-zinc-800/70 pt-2.5 text-xs">
                  <div>
                    <span className="font-semibold text-zinc-100 tabular-nums">
                      {formatItemSize(item)}
                    </span>
                    <span className="ml-1.5 text-zinc-500">
                      ({formatSizeSourceLabel(item.sizeSource)})
                    </span>
                  </div>
                  <div className="flex items-center gap-1.5">
                    {item.drive ? <Badge tone="sky">{item.drive}</Badge> : null}
                    {item.version ? (
                      <span className="font-mono text-zinc-500">v{item.version}</span>
                    ) : null}
                  </div>
                </div>

                <div className="flex items-center justify-between gap-2">
                  <p
                    className="truncate font-mono text-[11px] text-zinc-500 min-w-0"
                    title={item.installLocation ?? undefined}
                  >
                    {item.installLocation ?? "Emplacement non renseigné"}
                  </p>
                  <div
                    className="inline-flex items-center gap-1 shrink-0"
                    onClick={(e) => e.stopPropagation()}
                  >
                    {item.installLocation ? (
                      <>
                        <button
                          type="button"
                          title="Ouvrir le dossier d'installation"
                          aria-label={`Ouvrir le dossier de ${item.name}`}
                          onClick={() => void handleQuickOpenFolder(item)}
                          className="rounded-md p-1 text-zinc-400 transition-colors hover:bg-surface-700 hover:text-white cursor-pointer"
                        >
                          <FolderOpen className="h-3.5 w-3.5" />
                        </button>
                        <button
                          type="button"
                          title="Copier le chemin d'installation"
                          aria-label={`Copier le chemin de ${item.name}`}
                          onClick={() => void handleQuickCopyPath(item)}
                          className="rounded-md p-1 text-zinc-400 transition-colors hover:bg-surface-700 hover:text-white cursor-pointer"
                        >
                          {copiedPathId === item.id ? (
                            <Check className="h-3.5 w-3.5 text-emerald-400" />
                          ) : (
                            <Copy className="h-3.5 w-3.5" />
                          )}
                        </button>
                      </>
                    ) : null}
                    {item.uninstallString ? (
                      <button
                        type="button"
                        title="Désinstaller (avec confirmation)"
                        aria-label={`Désinstaller ${item.name}`}
                        onClick={() => handleQuickUninstall(item)}
                        className="rounded-md p-1 text-zinc-400 transition-colors hover:bg-rose-500/20 hover:text-rose-300 cursor-pointer"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    ) : null}
                  </div>
                </div>
              </Card>
            );
          })}
        </div>
      )}
    </div>
  );
}
