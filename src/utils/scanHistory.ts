import type {
  HistoryItem,
  HistorySnapshot,
  HistorySummary,
  InstalledItem,
} from "../types/inventory";
import { normalizeVersionForCompare } from "./reinstallPack";
import { compareText } from "./collator";

export interface VersionChange {
  item: HistoryItem;
  fromVersion: string;
  toVersion: string;
}

export interface SizeChange {
  item: HistoryItem;
  fromBytes: number;
  toBytes: number;
  deltaBytes: number;
}

export interface HistoryDiff {
  added: HistoryItem[];
  removed: HistoryItem[];
  updated: VersionChange[];
  /** Éléments présents aux deux dates dont la taille a augmenté, du plus grand écart au plus petit. */
  grown: SizeChange[];
  /** Variation de l'espace occupé, apparitions et disparitions comprises. */
  totalDeltaBytes: number;
}

const MS_PER_DAY = 24 * 60 * 60 * 1000;

/** Une taille partielle n'est qu'un minimum : on ne la compare pas. */
function comparableSize(item: HistoryItem): number | null {
  return item.sizeSource === "disk_partial" ? null : item.sizeBytes;
}

const byName = (a: HistoryItem, b: HistoryItem) => compareText(a.name, b.name);

/** Compare deux instantanés par identifiant d'élément. */
export function diffSnapshots(from: HistorySnapshot, to: HistorySnapshot): HistoryDiff {
  const before = new Map(from.items.map((item) => [item.id, item]));
  const after = new Map(to.items.map((item) => [item.id, item]));

  const added = to.items.filter((item) => !before.has(item.id)).sort(byName);
  const removed = from.items.filter((item) => !after.has(item.id)).sort(byName);
  const updated: VersionChange[] = [];
  const grown: SizeChange[] = [];

  for (const item of to.items) {
    const previous = before.get(item.id);
    if (!previous) continue;

    const fromVersion = normalizeVersionForCompare(previous.version);
    const toVersion = normalizeVersionForCompare(item.version);
    if (fromVersion && toVersion && fromVersion.toLowerCase() !== toVersion.toLowerCase()) {
      updated.push({ item, fromVersion, toVersion });
    }

    const fromBytes = comparableSize(previous);
    const toBytes = comparableSize(item);
    if (fromBytes !== null && toBytes !== null && toBytes > fromBytes) {
      grown.push({ item, fromBytes, toBytes, deltaBytes: toBytes - fromBytes });
    }
  }
  updated.sort((a, b) => byName(a.item, b.item));
  grown.sort((a, b) => b.deltaBytes - a.deltaBytes || byName(a.item, b.item));

  const total = (snapshot: HistorySnapshot) =>
    snapshot.items.reduce((sum, item) => sum + (item.sizeBytes ?? 0), 0);

  return { added, removed, updated, grown, totalDeltaBytes: total(to) - total(from) };
}

/**
 * Point de départ par défaut : le dernier scan antérieur d'au moins `days` jours à `toMs`,
 * sinon le plus ancien disponible. Les résumés sont triés du plus ancien au plus récent.
 */
export function defaultFromScan(
  summaries: readonly HistorySummary[],
  toMs: number,
  days = 30,
): number | null {
  const earlier = summaries.filter((summary) => summary.scannedAtMs < toMs);
  if (earlier.length === 0) return null;
  const limit = toMs - days * MS_PER_DAY;
  const old = earlier.filter((summary) => summary.scannedAtMs <= limit);
  return (old[old.length - 1] ?? earlier[0]).scannedAtMs;
}

/** Dernier scan enregistré avant `scannedAtMs`, ou `null`. */
export function previousScan(
  summaries: readonly HistorySummary[],
  scannedAtMs: number,
): number | null {
  const earlier = summaries.filter((summary) => summary.scannedAtMs < scannedAtMs);
  return earlier[earlier.length - 1]?.scannedAtMs ?? null;
}

/** Identifiants présents dans l'inventaire actuel mais absents du scan précédent. */
export function newItemIds(
  items: readonly InstalledItem[],
  previous: HistorySnapshot,
): Set<string> {
  const known = new Set(previous.items.map((item) => item.id));
  return new Set(items.filter((item) => !known.has(item.id)).map((item) => item.id));
}
