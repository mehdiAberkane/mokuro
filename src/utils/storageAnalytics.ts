import type { InstalledItem, ItemKind, ItemSource } from "../types/inventory";

export type DormantThresholdDays = 30 | 90 | 180 | 365;

export interface DriveAnalyticsEntry {
  drive: string;
  totalBytes: number;
  programsBytes: number;
  gamesBytes: number;
  totalCount: number;
  programsCount: number;
  gamesCount: number;
  percent: number;
}

export interface SourceStorageEntry {
  source: ItemSource;
  count: number;
  totalBytes: number;
  percent: number;
}

export interface SizeDistributionBucket {
  id: "gt_10gb" | "1gb_10gb" | "100mb_1gb" | "lt_100mb" | "unknown";
  label: string;
  count: number;
  totalBytes: number;
  percentOfBytes: number;
}

export interface DormantItemEntry {
  item: InstalledItem;
  inactiveDays: number;
  lastUsedAt: string;
}

export interface StorageAnalyticsOptions {
  driveFilter?: "all" | string;
  kindFilter?: "all" | ItemKind;
  dormantThresholdDays?: DormantThresholdDays;
  nowMs?: number;
}

export interface StorageAnalytics {
  scopedCount: number;
  scopedBytes: number;
  programsCount: number;
  gamesCount: number;
  programsBytes: number;
  gamesBytes: number;
  programsPercent: number;
  gamesPercent: number;
  allDrives: DriveAnalyticsEntry[];
  sourceBreakdown: SourceStorageEntry[];
  sizeDistribution: SizeDistributionBucket[];
  topHeaviest: InstalledItem[];
  dormantHeaviest: DormantItemEntry[];
  dormantTotalBytes: number;
  dormantTotalCount: number;
  /** Aucune trace d'utilisation trouvée : ni actifs ni dormants, on ne sait pas. */
  unknownUsageHeaviest: InstalledItem[];
  unknownUsageTotalBytes: number;
  unknownUsageTotalCount: number;
  heaviestDrive: DriveAnalyticsEntry | null;
}

const MS_PER_DAY = 24 * 60 * 60 * 1000;
const MB = 1024 * 1024;
const GB = 1024 * MB;

/** Parse une date ISO `YYYY-MM-DD` en timestamp UTC (ms). */
export function parseIsoDateUtcMs(iso: string | null): number | null {
  if (!iso || iso.length < 10) return null;
  const match = /^(\d{4})-(\d{2})-(\d{2})/.exec(iso.trim());
  if (!match) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (month < 1 || month > 12 || day < 1 || day > 31) return null;
  return Date.UTC(year, month - 1, day);
}

/** Retourne le nombre de jours écoulés depuis une date ISO (0 si dans le futur). */
export function daysSinceIsoDate(iso: string | null, nowMs: number): number | null {
  const ts = parseIsoDateUtcMs(iso);
  if (ts === null) return null;
  if (ts >= nowMs) return 0;
  return Math.floor((nowMs - ts) / MS_PER_DAY);
}

export function computeStorageAnalytics(
  items: InstalledItem[],
  options: StorageAnalyticsOptions = {},
): StorageAnalytics {
  const driveFilter = options.driveFilter ?? "all";
  const kindFilter = options.kindFilter ?? "all";
  const dormantThresholdDays = options.dormantThresholdDays ?? 90;
  const nowMs = options.nowMs ?? Date.now();

  // 1. Agrégation par lecteur sur l'ensemble des items filtrés par catégorie (pour permettre de cliquer entre disques)
  const itemsForDrives =
    kindFilter === "all" ? items : items.filter((item) => item.kind === kindFilter);

  const byDriveMap = new Map<
    string,
    {
      totalBytes: number;
      programsBytes: number;
      gamesBytes: number;
      totalCount: number;
      programsCount: number;
      gamesCount: number;
    }
  >();

  let totalBytesAllDrives = 0;
  for (const item of itemsForDrives) {
    const driveKey = item.drive ?? "Non localisé";
    const size = item.sizeBytes ?? 0;
    totalBytesAllDrives += size;

    const current = byDriveMap.get(driveKey) ?? {
      totalBytes: 0,
      programsBytes: 0,
      gamesBytes: 0,
      totalCount: 0,
      programsCount: 0,
      gamesCount: 0,
    };

    current.totalBytes += size;
    current.totalCount += 1;
    if (item.kind === "game") {
      current.gamesBytes += size;
      current.gamesCount += 1;
    } else {
      current.programsBytes += size;
      current.programsCount += 1;
    }

    byDriveMap.set(driveKey, current);
  }

  const allDrives: DriveAnalyticsEntry[] = [...byDriveMap.entries()]
    .map(([drive, d]) => ({
      drive,
      totalBytes: d.totalBytes,
      programsBytes: d.programsBytes,
      gamesBytes: d.gamesBytes,
      totalCount: d.totalCount,
      programsCount: d.programsCount,
      gamesCount: d.gamesCount,
      percent: totalBytesAllDrives > 0 ? Math.round((d.totalBytes / totalBytesAllDrives) * 100) : 0,
    }))
    .sort((a, b) => b.totalBytes - a.totalBytes || b.totalCount - a.totalCount);

  // 2. Items dans le périmètre courant (lecteur + catégorie)
  const scopedItems = items.filter((item) => {
    if (driveFilter !== "all" && (item.drive ?? "Non localisé") !== driveFilter) {
      return false;
    }
    if (kindFilter !== "all" && item.kind !== kindFilter) {
      return false;
    }
    return true;
  });

  let programsCount = 0;
  let gamesCount = 0;
  let programsBytes = 0;
  let gamesBytes = 0;

  const bySource = new Map<ItemSource, { count: number; totalBytes: number }>();

  const buckets: Record<SizeDistributionBucket["id"], { count: number; totalBytes: number }> = {
    gt_10gb: { count: 0, totalBytes: 0 },
    "1gb_10gb": { count: 0, totalBytes: 0 },
    "100mb_1gb": { count: 0, totalBytes: 0 },
    lt_100mb: { count: 0, totalBytes: 0 },
    unknown: { count: 0, totalBytes: 0 },
  };

  for (const item of scopedItems) {
    const size = item.sizeBytes ?? 0;

    if (item.kind === "game") {
      gamesCount += 1;
      gamesBytes += size;
    } else {
      programsCount += 1;
      programsBytes += size;
    }

    const srcEntry = bySource.get(item.source) ?? { count: 0, totalBytes: 0 };
    srcEntry.count += 1;
    srcEntry.totalBytes += size;
    bySource.set(item.source, srcEntry);

    if (item.sizeBytes === null) {
      buckets.unknown.count += 1;
    } else if (item.sizeBytes >= 10 * GB) {
      buckets.gt_10gb.count += 1;
      buckets.gt_10gb.totalBytes += item.sizeBytes;
    } else if (item.sizeBytes >= GB) {
      buckets["1gb_10gb"].count += 1;
      buckets["1gb_10gb"].totalBytes += item.sizeBytes;
    } else if (item.sizeBytes >= 100 * MB) {
      buckets["100mb_1gb"].count += 1;
      buckets["100mb_1gb"].totalBytes += item.sizeBytes;
    } else {
      buckets.lt_100mb.count += 1;
      buckets.lt_100mb.totalBytes += item.sizeBytes;
    }
  }

  const scopedBytes = programsBytes + gamesBytes;
  const programsPercent = scopedBytes > 0 ? Math.round((programsBytes / scopedBytes) * 100) : 0;
  const gamesPercent = scopedBytes > 0 ? 100 - programsPercent : 0;

  const sourceBreakdown: SourceStorageEntry[] = [...bySource.entries()]
    .map(([source, data]) => ({
      source,
      count: data.count,
      totalBytes: data.totalBytes,
      percent: scopedBytes > 0 ? Math.round((data.totalBytes / scopedBytes) * 100) : 0,
    }))
    .sort((a, b) => b.totalBytes - a.totalBytes || b.count - a.count);

  const sizeDistribution: SizeDistributionBucket[] = (
    [
      { id: "gt_10gb", label: "≥ 10 Go" },
      { id: "1gb_10gb", label: "1 – 10 Go" },
      { id: "100mb_1gb", label: "100 Mo – 1 Go" },
      { id: "lt_100mb", label: "< 100 Mo" },
      { id: "unknown", label: "Taille inconnue" },
    ] as const
  ).map(({ id, label }) => ({
    id,
    label,
    count: buckets[id].count,
    totalBytes: buckets[id].totalBytes,
    percentOfBytes:
      scopedBytes > 0 ? Math.round((buckets[id].totalBytes / scopedBytes) * 100) : 0,
  }));

  const topHeaviest = [...scopedItems]
    .filter((item) => (item.sizeBytes ?? 0) > 0)
    .sort((a, b) => (b.sizeBytes ?? 0) - (a.sizeBytes ?? 0))
    .slice(0, 10);

  // 3. Programmes et jeux dormants, et à part ceux dont l'usage est inconnu
  const dormantAll: DormantItemEntry[] = [];
  const unknownUsage: InstalledItem[] = [];
  for (const item of scopedItems) {
    if ((item.sizeBytes ?? 0) <= 0) continue;

    const days = daysSinceIsoDate(item.lastUsedAt, nowMs);
    if (item.lastUsedAt === null || days === null) {
      unknownUsage.push(item);
    } else if (days >= dormantThresholdDays) {
      dormantAll.push({ item, inactiveDays: days, lastUsedAt: item.lastUsedAt });
    }
  }
  unknownUsage.sort((a, b) => (b.sizeBytes ?? 0) - (a.sizeBytes ?? 0));

  dormantAll.sort(
    (a, b) =>
      (b.item.sizeBytes ?? 0) - (a.item.sizeBytes ?? 0) || b.inactiveDays - a.inactiveDays,
  );

  const dormantTotalBytes = dormantAll.reduce(
    (sum, entry) => sum + (entry.item.sizeBytes ?? 0),
    0,
  );

  return {
    scopedCount: scopedItems.length,
    scopedBytes,
    programsCount,
    gamesCount,
    programsBytes,
    gamesBytes,
    programsPercent,
    gamesPercent,
    allDrives,
    sourceBreakdown,
    sizeDistribution,
    topHeaviest,
    dormantHeaviest: dormantAll.slice(0, 10),
    dormantTotalBytes,
    dormantTotalCount: dormantAll.length,
    unknownUsageHeaviest: unknownUsage.slice(0, 5),
    unknownUsageTotalBytes: unknownUsage.reduce((sum, item) => sum + (item.sizeBytes ?? 0), 0),
    unknownUsageTotalCount: unknownUsage.length,
    heaviestDrive: allDrives[0] ?? null,
  };
}
