import { describe, expect, it } from "vitest";
import type { InstalledItem } from "../types/inventory";
import { computeStorageAnalytics, daysSinceIsoDate } from "./storageAnalytics";

const GB = 1024 * 1024 * 1024;
const MB = 1024 * 1024;

const SAMPLE_ITEMS: InstalledItem[] = [
  {
    id: "steam:100",
    name: "Old Heavy RPG",
    kind: "game",
    source: "steam",
    publisher: "Studio A",
    version: "build 1",
    installLocation: "D:\\SteamLibrary\\steamapps\\common\\OldRPG",
    drive: "D:",
    sizeBytes: 60 * GB,
    sizeSource: "steam_manifest",
    installDate: "2024-01-10",
    lastUsedAt: "2026-01-15", // > 300 jours avant 2026-12-01
    uninstallString: "steam://uninstall/100",
    displayIcon: null,
    steamAppId: 100,
  },
  {
    id: "steam:200",
    name: "Active Shooter",
    kind: "game",
    source: "steam",
    publisher: "Studio B",
    version: "build 2",
    installLocation: "D:\\SteamLibrary\\steamapps\\common\\Shooter",
    drive: "D:",
    sizeBytes: 40 * GB,
    sizeSource: "steam_manifest",
    installDate: "2025-05-01",
    lastUsedAt: "2026-11-25", // récent (6 jours)
    uninstallString: "steam://uninstall/200",
    displayIcon: null,
    steamAppId: 200,
  },
  {
    id: "reg:hklm64:HeavyIDE",
    name: "Heavy IDE",
    kind: "program",
    source: "registry_hklm_64",
    publisher: "DevTools Inc",
    version: "2025.1",
    installLocation: "C:\\Program Files\\HeavyIDE",
    drive: "C:",
    sizeBytes: 15 * GB,
    sizeSource: "disk_exact",
    installDate: "2026-03-01", // > 270 jours, pas de lastUsedAt -> fallback install_date
    lastUsedAt: null,
    uninstallString: "C:\\Program Files\\HeavyIDE\\uninst.exe",
    displayIcon: null,
    steamAppId: null,
  },
  {
    id: "scoop:ripgrep",
    name: "ripgrep",
    kind: "program",
    source: "scoop",
    publisher: "Scoop",
    version: "14.1.0",
    installLocation: "C:\\Users\\Alice\\scoop\\apps\\ripgrep",
    drive: "C:",
    sizeBytes: 25 * MB,
    sizeSource: "disk_exact",
    installDate: "2026-11-20",
    lastUsedAt: null,
    uninstallString: "scoop uninstall ripgrep",
    displayIcon: null,
    steamAppId: null,
  },
];

describe("storageAnalytics", () => {
  const nowMs = Date.UTC(2026, 11, 1); // 2026-12-01

  it("computes days elapsed from ISO dates safely", () => {
    expect(daysSinceIsoDate("2026-11-01", nowMs)).toBe(30);
    expect(daysSinceIsoDate("2027-01-01", nowMs)).toBe(0);
    expect(daysSinceIsoDate("not-a-date", nowMs)).toBeNull();
  });

  it("aggregates drives, categories, sources, size buckets and dormant items", () => {
    const analytics = computeStorageAnalytics(SAMPLE_ITEMS, {
      dormantThresholdDays: 90,
      nowMs,
    });

    expect(analytics.scopedCount).toBe(4);
    expect(analytics.allDrives.map((d) => d.drive)).toEqual(["D:", "C:"]);
    expect(analytics.heaviestDrive?.drive).toBe("D:");
    expect(analytics.allDrives[0].gamesBytes).toBe(100 * GB);
    expect(analytics.allDrives[1].programsBytes).toBe(15 * GB + 25 * MB);

    // Top heaviest starts with Old Heavy RPG (60 Go), then Active Shooter (40 Go)
    expect(analytics.topHeaviest.map((i) => i.id)).toEqual([
      "steam:100",
      "steam:200",
      "reg:hklm64:HeavyIDE",
      "scoop:ripgrep",
    ]);

    // Dormant (>= 90j): Old Heavy RPG (last_used) et Heavy IDE (install_date), pas Active Shooter ni ripgrep
    expect(analytics.dormantTotalCount).toBe(2);
    expect(analytics.dormantTotalBytes).toBe(75 * GB);
    expect(analytics.dormantHeaviest[0].item.id).toBe("steam:100");
    expect(analytics.dormantHeaviest[0].basis).toBe("last_used");
    expect(analytics.dormantHeaviest[1].item.id).toBe("reg:hklm64:HeavyIDE");
    expect(analytics.dormantHeaviest[1].basis).toBe("install_date");
  });

  it("filters analytics by selected drive and kind", () => {
    const driveC = computeStorageAnalytics(SAMPLE_ITEMS, {
      driveFilter: "C:",
      dormantThresholdDays: 90,
      nowMs,
    });

    expect(driveC.scopedCount).toBe(2);
    expect(driveC.gamesCount).toBe(0);
    expect(driveC.programsCount).toBe(2);
    expect(driveC.dormantTotalCount).toBe(1);
    expect(driveC.dormantHeaviest[0].item.id).toBe("reg:hklm64:HeavyIDE");
    // allDrives conserve tous les lecteurs pour pouvoir basculer d'un clic
    expect(driveC.allDrives).toHaveLength(2);
  });
});
