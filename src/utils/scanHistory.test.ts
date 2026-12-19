import { describe, expect, it } from "vitest";
import type { HistoryItem, HistorySnapshot, HistorySummary, InstalledItem } from "../types/inventory";
import { defaultFromScan, diffSnapshots, newItemIds, previousScan } from "./scanHistory";

const GB = 1024 ** 3;
const DAY = 24 * 60 * 60 * 1000;

function item(id: string, version: string | null, sizeBytes: number | null, partial = false): HistoryItem {
  return {
    id,
    name: id,
    version,
    kind: "program",
    source: "registry_hklm_64",
    drive: "C:",
    sizeBytes,
    sizeSource: partial ? "disk_partial" : "disk_exact",
  };
}

const snap = (scannedAtMs: number, items: HistoryItem[]): HistorySnapshot => ({ scannedAtMs, items });
const summary = (scannedAtMs: number): HistorySummary => ({
  scannedAtMs,
  itemCount: 0,
  totalBytes: 0,
  bytesByDrive: {},
  gamesBytes: 0,
  programsBytes: 0,
  storeBytes: 0,
});

describe("scanHistory", () => {
  it("lists added, removed, updated and grown items between two scans", () => {
    const from = snap(1, [
      item("game", "1.0", 30 * GB),
      item("tool", "v2.1", 1 * GB),
      item("gone", "1", 5 * GB),
      item("partial", "1", 1 * GB),
      item("shrunk", "1", 4 * GB),
    ]);
    const to = snap(2, [
      item("game", "1.0", 70 * GB),
      item("tool", "2.2", 3 * GB),
      item("partial", "1", 9 * GB, true),
      item("shrunk", "1", 2 * GB),
      item("fresh", "1", 2 * GB),
    ]);

    const diff = diffSnapshots(from, to);
    expect(diff.added.map((i) => i.id)).toEqual(["fresh"]);
    expect(diff.removed.map((i) => i.id)).toEqual(["gone"]);
    expect(diff.updated).toEqual([{ item: to.items[1], fromVersion: "2.1", toVersion: "2.2" }]);
    // Le plus gros écart d'abord ; une taille partielle n'est pas comparée.
    expect(diff.grown.map((g) => [g.item.id, g.deltaBytes])).toEqual([
      ["game", 40 * GB],
      ["tool", 2 * GB],
    ]);
    expect(diff.totalDeltaBytes).toBe(86 * GB - 41 * GB);
  });

  it("ignores a version written differently ('v' prefix, case)", () => {
    const diff = diffSnapshots(snap(1, [item("a", "v1.0-RC", 1)]), snap(2, [item("a", "1.0-rc", 1)]));
    expect(diff.updated).toEqual([]);
  });

  it("starts the comparison about a month back, or at the oldest scan", () => {
    const now = 100 * DAY;
    const list = [summary(50 * DAY), summary(65 * DAY), summary(80 * DAY), summary(now)];
    expect(defaultFromScan(list, now)).toBe(65 * DAY);
    expect(defaultFromScan(list.slice(2), now)).toBe(80 * DAY);
    expect(defaultFromScan(list, 50 * DAY)).toBeNull();
    expect(previousScan(list, now)).toBe(80 * DAY);
    expect(previousScan(list, 50 * DAY)).toBeNull();
  });

  it("flags inventory items missing from the previous scan", () => {
    const items = [{ id: "kept" }, { id: "new" }] as InstalledItem[];
    expect([...newItemIds(items, snap(1, [item("kept", null, null)]))]).toEqual(["new"]);
  });
});
