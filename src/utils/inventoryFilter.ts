import type { InstalledItem, ItemKind, ItemSource } from "../types/inventory";
import { compareText } from "./collator";
import { daysSinceIsoDate } from "./storageAnalytics";

export type ViewMode = "table" | "grid";
export type SortField = "name" | "size" | "installDate" | "lastUsed" | "publisher";
export type SortDirection = "asc" | "desc";
export type SizeBucket = "all" | "gt_10gb" | "1gb_10gb" | "100mb_1gb" | "lt_100mb" | "unknown";
export type ActivityFilter =
  | "all"
  | "recent_30d"
  | "dormant_90d"
  | "never_detected"
  | "obsolete_2y";
export type StartupFilter = "all" | "active" | "disabled" | "any";

export const OBSOLETE_DAYS_THRESHOLD = 730;

/** Date qui donne l'âge du logiciel : celle de sa version si elle est connue. */
export function itemVersionDate(item: InstalledItem): string | null {
  return item.versionDate ?? item.installDate;
}

export function isItemObsolete(item: InstalledItem, nowMs: number = Date.now()): boolean {
  const days = daysSinceIsoDate(itemVersionDate(item), nowMs);
  return days !== null && days >= OBSOLETE_DAYS_THRESHOLD;
}

export interface InventoryFilterState {
  searchQuery: string;
  kind: "all" | ItemKind;
  source: "all" | ItemSource;
  drive: "all" | string;
  publisher: "all" | string;
  sizeBucket: SizeBucket;
  activity?: ActivityFilter;
  startup?: StartupFilter;
  sortField: SortField;
  sortDirection: SortDirection;
}

export interface DriveBreakdown {
  drive: string;
  count: number;
  totalBytes: number;
  percent: number;
}

export interface InventoryStats {
  totalCount: number;
  programsCount: number;
  gamesCount: number;
  totalBytes: number;
  programsBytes: number;
  gamesBytes: number;
  exactSizedCount: number;
  startupActiveCount: number;
  driveBreakdown: DriveBreakdown[];
  topHeaviest: InstalledItem[];
}

export interface FilterFacets {
  drives: string[];
  sources: ItemSource[];
  publishers: string[];
}

const MB = 1024 * 1024;
const GB = 1024 * MB;

function matchesSizeBucket(sizeBytes: number | null, bucket: SizeBucket): boolean {
  if (bucket === "all") return true;
  if (bucket === "unknown") return sizeBytes === null;
  if (sizeBytes === null) return false;

  switch (bucket) {
    case "gt_10gb":
      return sizeBytes >= 10 * GB;
    case "1gb_10gb":
      return sizeBytes >= GB && sizeBytes < 10 * GB;
    case "100mb_1gb":
      return sizeBytes >= 100 * MB && sizeBytes < GB;
    case "lt_100mb":
      return sizeBytes < 100 * MB;
  }
}

function compareNullableStrings(
  a: string | null,
  b: string | null,
  direction: SortDirection,
): number {
  if (!a && !b) return 0;
  if (!a) return 1;
  if (!b) return -1;
  const cmp = compareText(a, b);
  return direction === "asc" ? cmp : -cmp;
}

function compareNullableNumbers(
  a: number | null,
  b: number | null,
  direction: SortDirection,
): number {
  if (a === null && b === null) return 0;
  if (a === null) return 1;
  if (b === null) return -1;
  return direction === "asc" ? a - b : b - a;
}

function matchesActivityFilter(
  item: InstalledItem,
  activity: ActivityFilter,
  nowMs: number,
): boolean {
  if (activity === "all") return true;
  if (activity === "obsolete_2y") return isItemObsolete(item, nowMs);
  if (activity === "never_detected") return item.lastUsedAt === null;

  const days = daysSinceIsoDate(item.lastUsedAt, nowMs);
  if (days === null) return false;

  if (activity === "recent_30d") return days <= 30;
  return days >= 90;
}

function matchesStartupFilter(item: InstalledItem, startup: StartupFilter): boolean {
  if (startup === "all") return true;
  const impact = item.startupImpact ?? "none";
  if (startup === "active") return impact === "active";
  if (startup === "disabled") return impact === "disabled";
  return impact === "active" || impact === "disabled";
}

export function filterItems(
  items: InstalledItem[],
  filter: Omit<InventoryFilterState, "sortField" | "sortDirection">,
  nowMs: number = Date.now(),
): InstalledItem[] {
  const q = filter.searchQuery.trim().toLowerCase();
  const activity = filter.activity ?? "all";
  const startup = filter.startup ?? "all";

  return items.filter((item) => {
    if (filter.kind !== "all" && item.kind !== filter.kind) return false;
    if (filter.source !== "all" && item.source !== filter.source) return false;
    if (filter.drive !== "all" && (item.drive ?? "Inconnu") !== filter.drive) return false;
    if (filter.publisher !== "all" && item.publisher !== filter.publisher) return false;
    if (!matchesSizeBucket(item.sizeBytes, filter.sizeBucket)) return false;
    if (!matchesActivityFilter(item, activity, nowMs)) return false;
    if (!matchesStartupFilter(item, startup)) return false;

    if (q) {
      const haystack = [
        item.name,
        item.publisher ?? "",
        item.version ?? "",
        item.installLocation ?? "",
        item.drive ?? "",
        item.steamAppId ? String(item.steamAppId) : "",
      ]
        .join(" ")
        .toLowerCase();
      if (!haystack.includes(q)) return false;
    }

    return true;
  });
}

export function sortItems(
  items: InstalledItem[],
  sortField: SortField,
  sortDirection: SortDirection,
): InstalledItem[] {
  return [...items].sort((a, b) => {
    let cmp = 0;
    switch (sortField) {
      case "name":
        cmp = compareNullableStrings(a.name, b.name, sortDirection);
        break;
      case "size":
        cmp = compareNullableNumbers(a.sizeBytes, b.sizeBytes, sortDirection);
        break;
      case "installDate":
        cmp = compareNullableStrings(a.installDate, b.installDate, sortDirection);
        break;
      case "lastUsed":
        cmp = compareNullableStrings(a.lastUsedAt, b.lastUsedAt, sortDirection);
        break;
      case "publisher":
        cmp = compareNullableStrings(a.publisher, b.publisher, sortDirection);
        break;
    }

    if (cmp !== 0) return cmp;
    return compareText(a.name, b.name);
  });
}

export function filterAndSortItems(
  items: InstalledItem[],
  filter: InventoryFilterState,
  nowMs: number = Date.now(),
): InstalledItem[] {
  return sortItems(filterItems(items, filter, nowMs), filter.sortField, filter.sortDirection);
}

export function extractFilterFacets(items: InstalledItem[]): FilterFacets {
  const drivesSet = new Set<string>();
  const sourcesSet = new Set<ItemSource>();
  const publisherCounts = new Map<string, number>();

  for (const item of items) {
    if (item.drive) drivesSet.add(item.drive);
    sourcesSet.add(item.source);
    if (item.publisher) {
      publisherCounts.set(item.publisher, (publisherCounts.get(item.publisher) ?? 0) + 1);
    }
  }

  const drives = [...drivesSet].sort((a, b) => a.localeCompare(b));
  const sources = [...sourcesSet].sort((a, b) => a.localeCompare(b));
  const publishers = [...publisherCounts.entries()]
    .sort((a, b) => b[1] - a[1] || compareText(a[0], b[0]))
    .map(([name]) => name);

  return { drives, sources, publishers };
}

export function computeInventoryStats(items: InstalledItem[]): InventoryStats {
  let programsCount = 0;
  let gamesCount = 0;
  let programsBytes = 0;
  let gamesBytes = 0;
  let exactSizedCount = 0;
  let startupActiveCount = 0;

  const byDrive = new Map<string, { count: number; totalBytes: number }>();

  for (const item of items) {
    const size = item.sizeBytes ?? 0;
    if (item.kind === "game") {
      gamesCount += 1;
      gamesBytes += size;
    } else {
      programsCount += 1;
      programsBytes += size;
    }

    if (item.sizeSource === "disk_exact" || item.sizeSource === "steam_manifest") {
      exactSizedCount += 1;
    }
    if (item.startupImpact === "active") {
      startupActiveCount += 1;
    }

    const driveKey = item.drive ?? "Non localisé";
    const current = byDrive.get(driveKey) ?? { count: 0, totalBytes: 0 };
    current.count += 1;
    current.totalBytes += size;
    byDrive.set(driveKey, current);
  }

  const totalBytes = programsBytes + gamesBytes;

  const driveBreakdown: DriveBreakdown[] = [...byDrive.entries()]
    .map(([drive, data]) => ({
      drive,
      count: data.count,
      totalBytes: data.totalBytes,
      percent: totalBytes > 0 ? Math.round((data.totalBytes / totalBytes) * 100) : 0,
    }))
    .sort((a, b) => b.totalBytes - a.totalBytes || b.count - a.count);

  const topHeaviest = [...items]
    .filter((item) => (item.sizeBytes ?? 0) > 0)
    .sort((a, b) => (b.sizeBytes ?? 0) - (a.sizeBytes ?? 0))
    .slice(0, 6);

  return {
    totalCount: items.length,
    programsCount,
    gamesCount,
    totalBytes,
    programsBytes,
    gamesBytes,
    exactSizedCount,
    startupActiveCount,
    driveBreakdown,
    topHeaviest,
  };
}
