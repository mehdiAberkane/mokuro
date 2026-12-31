import { describe, expect, it } from "vitest";
import type { InstalledItem } from "../types/inventory";
import {
  computeInventoryStats,
  extractFilterFacets,
  filterAndSortItems,
  isItemObsolete,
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

  it("offers and applies a Mac App Store source filter for macOS items", () => {
    const macItems: InstalledItem[] = [
      {
        ...SYNTHETIC_ITEMS[0],
        id: "mac:com.store.app",
        name: "Store App",
        source: "mac_app_store",
        installLocation: "/Applications/Store App.app",
        drive: "/",
      },
      {
        ...SYNTHETIC_ITEMS[0],
        id: "mac:com.web.app",
        name: "Web App",
        source: "mac_app",
        installLocation: "/Applications/Web App.app",
        drive: "/",
      },
    ];
    const facets = extractFilterFacets(macItems);
    expect(facets.sources).toEqual(["mac_app", "mac_app_store"]);
    expect(facets.drives).toEqual(["/"]);
    const onlyStore = filterAndSortItems(macItems, { ...DEFAULT_FILTER, source: "mac_app_store" });
    expect(onlyStore.map((item) => item.id)).toEqual(["mac:com.store.app"]);
  });

  it("filters by recent, dormant and never-detected usage activity", () => {
    const nowMs = Date.UTC(2026, 11, 2); // 2026-12-02
    const itemsWithDormant: InstalledItem[] = [
      ...SYNTHETIC_ITEMS,
      {
        ...SYNTHETIC_ITEMS[0],
        id: "reg:hklm64:OldTool",
        name: "Old Tool",
        lastUsedAt: "2026-02-10",
      },
    ];

    const recent = filterAndSortItems(
      itemsWithDormant,
      { ...DEFAULT_FILTER, activity: "recent_30d" },
      nowMs,
    );
    expect(recent.map((i) => i.id)).toEqual(["steam:900100"]);

    const dormant = filterAndSortItems(
      itemsWithDormant,
      { ...DEFAULT_FILTER, activity: "dormant_90d" },
      nowMs,
    );
    expect(dormant.map((i) => i.id)).toEqual(["reg:hklm64:OldTool"]);

    const never = filterAndSortItems(
      itemsWithDormant,
      { ...DEFAULT_FILTER, activity: "never_detected" },
      nowMs,
    );
    expect(never.map((i) => i.id)).toEqual(["reg:hklm64:SynthEditor", "reg:hkcu:TinyTool"]);
  });

  it("filters by Windows startup impact and counts active startup apps", () => {
    const withStartup: InstalledItem[] = [
      { ...SYNTHETIC_ITEMS[0], startupImpact: "active" },
      { ...SYNTHETIC_ITEMS[1], startupImpact: "disabled" },
      { ...SYNTHETIC_ITEMS[2], startupImpact: "none" },
    ];

    expect(
      filterAndSortItems(withStartup, { ...DEFAULT_FILTER, startup: "active" }).map((i) => i.id),
    ).toEqual(["reg:hklm64:SynthEditor"]);
    expect(
      filterAndSortItems(withStartup, { ...DEFAULT_FILTER, startup: "disabled" }).map((i) => i.id),
    ).toEqual(["steam:900100"]);
    expect(
      filterAndSortItems(withStartup, { ...DEFAULT_FILTER, startup: "any" }).map((i) => i.id),
    ).toEqual(["steam:900100", "reg:hklm64:SynthEditor"]);

    const stats = computeInventoryStats(withStartup);
    expect(stats.startupActiveCount).toBe(1);
  });

  it("identifies obsolete programs older than 2 years", () => {
    const nowMs = Date.UTC(2026, 11, 2);
    const itemsWithOld: InstalledItem[] = [
      ...SYNTHETIC_ITEMS,
      {
        ...SYNTHETIC_ITEMS[0],
        id: "reg:hklm64:LegacyApp",
        name: "Legacy App",
        installDate: "2023-05-01",
      },
    ];

    const obsolete = filterAndSortItems(
      itemsWithOld,
      { ...DEFAULT_FILTER, activity: "obsolete_2y" },
      nowMs,
    );
    expect(obsolete.map((i) => i.id)).toEqual(["reg:hklm64:LegacyApp"]);
  });

  it("judges the age of the version rather than its arrival on this Mac", () => {
    const nowMs = Date.UTC(2026, 11, 31);
    const base = SYNTHETIC_ITEMS[0];
    const arrivedYesterday = { ...base, installDate: "2026-12-30", versionDate: "2023-09-13" };
    const updatedInPlace = { ...base, installDate: "2023-03-28", versionDate: "2026-11-30" };
    expect(isItemObsolete(arrivedYesterday, nowMs)).toBe(true);
    expect(isItemObsolete(updatedInPlace, nowMs)).toBe(false);
    // Version inconnue : la date d'installation reste le repère.
    expect(isItemObsolete({ ...base, installDate: "2023-03-28", versionDate: null }, nowMs)).toBe(true);
  });
});
