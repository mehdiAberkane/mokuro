import { describe, expect, it } from "vitest";
import type { InstalledItem } from "../types/inventory";
import {
  computeInventoryStats,
  extractFilterFacets,
  filterAndSortItems,
  type InventoryFilterState,
} from "./inventoryFilter";

const SYNTHETIC_ITEMS: InstalledItem[] = [
  {
    id: "reg:hklm64:SynthEditor",
    name: "Synth Code Editor",
    kind: "program",
    source: "registry_hklm_64",
    publisher: "Acme DevTools",
    version: "2.4.0",
    installLocation: "C:\\Program Files\\SynthEditor",
    drive: "C:",
    sizeBytes: 350 * 1024 * 1024,
    sizeSource: "disk_exact",
    installDate: "2026-06-12",
    lastUsedAt: null,
    uninstallString: "C:\\Program Files\\SynthEditor\\uninstall.exe",
    displayIcon: null,
    steamAppId: null,
  },
  {
    id: "steam:900100",
    name: "Nebula Drift",
    kind: "game",
    source: "steam",
    publisher: "Starlight Interactive",
    version: "build 184422",
    installLocation: "D:\\SteamLibrary\\steamapps\\common\\Nebula Drift",
    drive: "D:",
    sizeBytes: 45 * 1024 * 1024 * 1024,
    sizeSource: "steam_manifest",
    installDate: "2026-10-02",
    lastUsedAt: "2026-11-28",
    uninstallString: "steam://uninstall/900100",
    displayIcon: null,
    steamAppId: 900100,
  },
  {
    id: "reg:hkcu:TinyTool",
    name: "Alpha Utility",
    kind: "program",
    source: "registry_hkcu",
    publisher: "Acme DevTools",
    version: "1.0.1",
    installLocation: "C:\\Users\\SyntheticUser\\AppData\\Local\\Programs\\AlphaUtility",
    drive: "C:",
    sizeBytes: null,
    sizeSource: "unknown",
    installDate: null,
    lastUsedAt: null,
    uninstallString: null,
    displayIcon: null,
    steamAppId: null,
  },
];

const DEFAULT_FILTER: InventoryFilterState = {
  searchQuery: "",
  kind: "all",
  source: "all",
  drive: "all",
  publisher: "all",
  sizeBucket: "all",
  sortField: "size",
  sortDirection: "desc",
};

describe("inventoryFilter", () => {
  it("filters by search query, kind, drive and size bucket", () => {
    const bySearch = filterAndSortItems(SYNTHETIC_ITEMS, {
      ...DEFAULT_FILTER,
      searchQuery: "900100",
    });
    expect(bySearch.map((i) => i.id)).toEqual(["steam:900100"]);

    const byDriveAndKind = filterAndSortItems(SYNTHETIC_ITEMS, {
      ...DEFAULT_FILTER,
      kind: "program",
      drive: "C:",
      sizeBucket: "100mb_1gb",
    });
    expect(byDriveAndKind.map((i) => i.id)).toEqual(["reg:hklm64:SynthEditor"]);
  });

  it("keeps null values at the end when sorting by size in either direction", () => {
    const desc = filterAndSortItems(SYNTHETIC_ITEMS, {
      ...DEFAULT_FILTER,
      sortField: "size",
      sortDirection: "desc",
    });
    expect(desc.map((i) => i.id)).toEqual([
      "steam:900100",
      "reg:hklm64:SynthEditor",
      "reg:hkcu:TinyTool",
    ]);

    const asc = filterAndSortItems(SYNTHETIC_ITEMS, {
      ...DEFAULT_FILTER,
      sortField: "size",
      sortDirection: "asc",
    });
    expect(asc.map((i) => i.id)).toEqual([
      "reg:hklm64:SynthEditor",
      "steam:900100",
      "reg:hkcu:TinyTool",
    ]);
  });

  it("extracts filter facets and computes aggregate drive statistics", () => {
    const facets = extractFilterFacets(SYNTHETIC_ITEMS);
    expect(facets.drives).toEqual(["C:", "D:"]);
    expect(facets.publishers[0]).toBe("Acme DevTools");

    const stats = computeInventoryStats(SYNTHETIC_ITEMS);
    expect(stats.totalCount).toBe(3);
    expect(stats.programsCount).toBe(2);
    expect(stats.gamesCount).toBe(1);
    expect(stats.exactSizedCount).toBe(2);
    expect(stats.driveBreakdown[0].drive).toBe("D:");
    expect(stats.topHeaviest[0].id).toBe("steam:900100");
  });
});
