import { useMemo, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  ArrowUpDown,
  FileSpreadsheet,
  FilterX,
  Gamepad2,
  LayoutGrid,
  List,
  Package,
  ShieldAlert,
  SlidersHorizontal,
  Trash2,
} from "lucide-react";
import type { InstalledItem, ItemKind, ItemSource } from "../../types/inventory";
import { openItemLocation } from "../../services/inventoryService";
import {
  extractFilterFacets,
  filterItems,
  type ActivityFilter,
  type SizeBucket,
  type SortDirection,
  type SortField,
  type StartupFilter,
  type ViewMode,
} from "../../utils/inventoryFilter";
import { useGridColumns } from "../../hooks/useGridColumns";
import { useStableOrder } from "../../hooks/useStableOrder";
import { WINDOWING_THRESHOLD, useWindowedList } from "../../hooks/useWindowedList";
import { formatBytes, formatSourceLabel } from "../../utils/format";
import { downloadTextFile, fileDateStamp, inventoryToCsv } from "../../utils/exportFiles";
import { anonymizeInstalledItems } from "../../utils/privacy";
import { Card } from "../ui/Card";
import { Button } from "../ui/Button";
import { EmptyState } from "../ui/EmptyState";
import { InventoryGridCard, InventoryTableRow, type InventoryItemActions } from "./InventoryEntry";
import { canUninstallItem } from "../../hooks/useUninstallQueue";
import { SavedViewsControl } from "./SavedViewsControl";
import type { ViewState } from "../../utils/savedViews";

interface InventoryExplorerProps {
  items: InstalledItem[];
  searchQuery: string;
  /** Permet à une vue enregistrée de remettre sa recherche. Sans lui, pas de vues. */
  onSearchChange?: (value: string) => void;
  lockedKind?: ItemKind;
  initialDriveFilter?: string;
  selectedItemId: string | null;
  onSelectItem: (item: InstalledItem) => void;
  onRequestUninstall?: (item: InstalledItem) => void;
  onBatchUninstall?: (items: InstalledItem[]) => void;
  /** Garde l'ordre des lignes pendant que les tailles arrivent (scan en cours). */
  freezeOrder?: boolean;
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

/** Occupe la hauteur des lignes non rendues. */
function SpacerRow({ height, colSpan }: { height: number; colSpan: number }) {
  return (
    <tr aria-hidden="true">
      <td colSpan={colSpan} className="p-0" style={{ height }} />
    </tr>
  );
}

export function InventoryExplorer({
  items,
  searchQuery,
  onSearchChange,
  lockedKind,
  initialDriveFilter = "all",
  selectedItemId,
  onSelectItem,
  onRequestUninstall,
  onBatchUninstall,
  freezeOrder = false,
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
  const [checkedIds, setCheckedIds] = useState<Set<string>>(() => new Set());
  const batchEnabled = Boolean(onBatchUninstall);

  const actions = useMemo<InventoryItemActions>(
    () => ({
      onSelect: onSelectItem,
      onUninstall: onRequestUninstall ?? onSelectItem,
      onToggleChecked: (item) => {
        if (!canUninstallItem(item)) return;
        setCheckedIds((prev) => {
          const next = new Set(prev);
          if (next.has(item.id)) {
            next.delete(item.id);
          } else {
            next.add(item.id);
          }
          return next;
        });
      },
      onOpenFolder: async (item) => {
        setQuickActionError(null);
        try {
          await openItemLocation(item.id);
        } catch (err) {
          setQuickActionError(
            `${item.name} : ${err instanceof Error ? err.message : String(err)}`,
          );
        }
      },
      onCopyPath: async (item) => {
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
      },
    }),
    [onSelectItem, onRequestUninstall],
  );

  // Synchronise un éventuel filtre de lecteur externe (ex. clic sur un disque dans Dashboard)
  const effectiveKind = lockedKind ?? kindFilter;

  const baseItems = useMemo(
    () => (lockedKind ? items.filter((i) => i.kind === lockedKind) : items),
    [items, lockedKind],
  );

  const facets = useMemo(() => extractFilterFacets(baseItems), [baseItems]);

  const sortedItems = useStableOrder(baseItems, sortField, sortDirection, freezeOrder);

  const visibleItems = useMemo(
    () =>
      filterItems(sortedItems, {
        searchQuery,
        kind: effectiveKind,
        source: sourceFilter,
        drive: driveFilter,
        publisher: publisherFilter,
        sizeBucket,
        activity: activityFilter,
        startup: startupFilter,
      }),
    [
      sortedItems,
      searchQuery,
      effectiveKind,
      sourceFilter,
      driveFilter,
      publisherFilter,
      sizeBucket,
      activityFilter,
      startupFilter,
    ],
  );

  const gridColumns = useGridColumns();
  const tableRows = useWindowedList({
    count: viewMode === "table" ? visibleItems.length : 0,
    estimateSize: 63,
  });
  const gridRows = useWindowedList({
    count: viewMode === "grid" ? Math.ceil(visibleItems.length / gridColumns) : 0,
    estimateSize: 158,
    threshold: WINDOWING_THRESHOLD / gridColumns,
  });

  const filteredBytes = useMemo(
    () => visibleItems.reduce((acc, item) => acc + (item.sizeBytes ?? 0), 0),
    [visibleItems],
  );

  const uninstallableVisible = useMemo(
    () => visibleItems.filter(canUninstallItem),
    [visibleItems],
  );

  const checkedItems = useMemo(
    () => baseItems.filter((item) => checkedIds.has(item.id) && canUninstallItem(item)),
    [baseItems, checkedIds],
  );

  const checkedBytes = useMemo(
    () => checkedItems.reduce((acc, item) => acc + (item.sizeBytes ?? 0), 0),
    [checkedItems],
  );

  const allVisibleChecked =
    uninstallableVisible.length > 0 &&
    uninstallableVisible.every((item) => checkedIds.has(item.id));

  const toggleAllVisible = () => {
    setCheckedIds((prev) => {
      const next = new Set(prev);
      if (allVisibleChecked) {
        for (const item of uninstallableVisible) next.delete(item.id);
      } else {
        for (const item of uninstallableVisible) next.add(item.id);
      }
      return next;
    });
  };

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

  const viewState: ViewState = {
    kind: lockedKind ?? kindFilter,
    source: sourceFilter,
    drive: driveFilter,
    publisher: publisherFilter,
    sizeBucket,
    activity: activityFilter,
    startup: startupFilter,
    sortField,
    sortDirection,
    searchQuery,
  };

  const applyView = (view: ViewState) => {
    if (!lockedKind) setKindFilter(view.kind);
    setSourceFilter(view.source as "all" | ItemSource);
    setDriveFilter(view.drive);
    setPublisherFilter(view.publisher);
    setSizeBucket(view.sizeBucket);
    setActivityFilter(view.activity);
    setStartupFilter(view.startup);
    setSortField(view.sortField);
    setSortDirection(view.sortDirection);
    onSearchChange?.(view.searchQuery);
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
              aria-label="Filtrer par volume"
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
              aria-label="Filtrer par démarrage"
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
            <Button
              variant="secondary"
              size="sm"
              disabled={visibleItems.length === 0}
              onClick={() =>
                downloadTextFile(
                  `mokuro-inventaire-${fileDateStamp()}.csv`,
                  inventoryToCsv(anonymizeInstalledItems(visibleItems)),
                  "text/csv",
                )
              }
              title="Exporter les éléments affichés, dans l'ordre affiché (sans chemins)"
              className="h-8"
            >
              <FileSpreadsheet className="h-3.5 w-3.5" />
              CSV
            </Button>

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
            <strong className="text-zinc-100 tabular-nums">{visibleItems.length}</strong>{" "}
            résultat(s) sur <span className="tabular-nums">{baseItems.length}</span>
          </span>
          {onSearchChange ? (
            <SavedViewsControl scope={lockedKind ?? "all"} current={viewState} onApply={applyView} />
          ) : null}
          <span>
            Volume filtré :{" "}
            <strong className="text-zinc-200 tabular-nums">{formatBytes(filteredBytes)}</strong>
          </span>
        </div>
      </Card>

      {batchEnabled && checkedItems.length > 0 ? (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-indigo-500/35 bg-indigo-500/12 px-4 py-2.5 text-sm text-indigo-100">
          <span>
            <strong className="font-semibold tabular-nums">{checkedItems.length}</strong>{" "}
            élément(s) sélectionné(s)
            {checkedBytes > 0 ? (
              <>
                {" "}
                — <strong className="tabular-nums">{formatBytes(checkedBytes)}</strong>
              </>
            ) : null}
          </span>
          <div className="flex flex-wrap items-center gap-2">
            <Button variant="ghost" size="sm" onClick={() => setCheckedIds(new Set())}>
              Tout désélectionner
            </Button>
            <Button
              variant="danger"
              size="sm"
              onClick={() => {
                onBatchUninstall?.(checkedItems);
                setCheckedIds(new Set());
              }}
            >
              <Trash2 className="h-3.5 w-3.5" />
              Désinstaller la sélection ({checkedItems.length} élément
              {checkedItems.length > 1 ? "s" : ""}
              {checkedBytes > 0 ? `, ${formatBytes(checkedBytes)}` : ""})
            </Button>
          </div>
        </div>
      ) : null}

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
      {visibleItems.length === 0 ? (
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
            <table
              aria-rowcount={visibleItems.length + 1}
              className="w-full min-w-[960px] table-fixed text-left text-sm"
            >
              {/* Largeurs fixes : les colonnes ne bougent pas quand les lignes défilent. */}
              <colgroup>
                {batchEnabled ? <col className="w-10" /> : null}
                <col />
                <col className="w-21" />
                <col className="w-30" />
                <col className="w-17" />
                <col className="w-25" />
                <col className="w-34" />
                <col className="w-36" />
                <col className="w-28" />
              </colgroup>
              <thead className="border-b border-zinc-800/80 bg-surface-950/60 text-xs uppercase tracking-wider text-zinc-500">
                <tr>
                  {batchEnabled ? (
                    <th className="px-3 py-3 text-center">
                      <input
                        type="checkbox"
                        checked={allVisibleChecked}
                        disabled={uninstallableVisible.length === 0}
                        aria-label="Tout sélectionner pour désinstallation"
                        onChange={toggleAllVisible}
                        className="h-4 w-4 rounded border-zinc-700 bg-surface-900 text-indigo-500 accent-indigo-500 disabled:opacity-30 cursor-pointer disabled:cursor-not-allowed"
                      />
                    </th>
                  ) : null}
                  <th className="px-3 py-3 font-medium">
                    <button
                      type="button"
                      onClick={() => toggleColumnSort("name")}
                      className="inline-flex items-center gap-1.5 whitespace-nowrap hover:text-zinc-200 cursor-pointer"
                    >
                      <span>Nom</span>
                      {renderSortIcon("name")}
                    </button>
                  </th>
                  <th className="px-3 py-3 font-medium">Version</th>
                  <th className="px-3 py-3 font-medium">
                    <button
                      type="button"
                      onClick={() => toggleColumnSort("size")}
                      className="inline-flex items-center gap-1.5 whitespace-nowrap hover:text-zinc-200 cursor-pointer"
                    >
                      <span>Taille</span>
                      {renderSortIcon("size")}
                    </button>
                  </th>
                  <th className="px-3 py-3 font-medium">Disque</th>
                  <th className="px-3 py-3 font-medium">
                    <button
                      type="button"
                      onClick={() => toggleColumnSort("installDate")}
                      className="inline-flex items-center gap-1.5 whitespace-nowrap hover:text-zinc-200 cursor-pointer"
                    >
                      <span>Installé</span>
                      {renderSortIcon("installDate")}
                    </button>
                  </th>
                  <th className="px-3 py-3 font-medium">
                    <button
                      type="button"
                      onClick={() => toggleColumnSort("lastUsed")}
                      className="inline-flex items-center gap-1.5 whitespace-nowrap hover:text-zinc-200 cursor-pointer"
                    >
                      <span>Dernière util.</span>
                      {renderSortIcon("lastUsed")}
                    </button>
                  </th>
                  <th className="px-3 py-3 font-medium">Source</th>
                  <th className="px-3 py-3 font-medium text-right">Actions</th>
                </tr>
              </thead>
              <tbody
                ref={tableRows.listRef}
                data-nav-list
                className="divide-y divide-zinc-800/60 [overflow-anchor:none]"
              >
                {tableRows.paddingTop > 0 ? (
                  <SpacerRow height={tableRows.paddingTop} colSpan={batchEnabled ? 9 : 8} />
                ) : null}
                {tableRows.indexes.map((index) => {
                  const item = visibleItems[index];
                  return (
                    <InventoryTableRow
                      key={item.id}
                      index={index}
                      rowRef={tableRows.rowRef}
                      item={item}
                      selected={selectedItemId === item.id}
                      copied={copiedPathId === item.id}
                      batchEnabled={batchEnabled}
                      checked={checkedIds.has(item.id)}
                      canUninstall={canUninstallItem(item)}
                      actions={actions}
                    />
                  );
                })}
                {tableRows.paddingBottom > 0 ? (
                  <SpacerRow height={tableRows.paddingBottom} colSpan={batchEnabled ? 9 : 8} />
                ) : null}
              </tbody>
            </table>
          </div>
        </Card>
      ) : (
        <div
          ref={gridRows.listRef}
          data-nav-list
          className="[overflow-anchor:none]"
          style={{ paddingTop: gridRows.paddingTop, paddingBottom: gridRows.paddingBottom }}
        >
          {gridRows.indexes.map((rowIndex) => (
            <div
              key={rowIndex}
              ref={gridRows.rowRef}
              data-index={rowIndex}
              className="grid gap-3.5 pb-3.5 sm:grid-cols-2 lg:grid-cols-3"
            >
              {visibleItems
                .slice(rowIndex * gridColumns, (rowIndex + 1) * gridColumns)
                .map((item, offset) => (
                  <InventoryGridCard
                    key={item.id}
                    index={rowIndex * gridColumns + offset}
                    columns={gridColumns}
                    item={item}
                    selected={selectedItemId === item.id}
                    copied={copiedPathId === item.id}
                    batchEnabled={batchEnabled}
                    checked={checkedIds.has(item.id)}
                    canUninstall={canUninstallItem(item)}
                    actions={actions}
                  />
                ))}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
