import { describe, expect, it } from "vitest";
import type { InstalledItem, OrphanLeftover } from "../types/inventory";
import { buildSpaceAdvice, pickSuggestionsForGoal } from "./spaceAdvisor";

const GB = 1024 * 1024 * 1024;
const NOW = Date.UTC(2026, 11, 22);

function makeItem(overrides: Partial<InstalledItem>): InstalledItem {
  return {
    id: "item:1",
    name: "Sample",
    kind: "program",
    source: "registry_hklm_64",
    publisher: "Acme",
    version: "1.0",
    installLocation: "C:\\Program Files\\Sample",
    drive: "C:",
    sizeBytes: 2 * GB,
    sizeSource: "disk_exact",
    installDate: "2025-01-01",
    lastUsedAt: "2026-01-01",
    uninstallString: '"C:\\Program Files\\Sample\\unins000.exe"',
    displayIcon: null,
    iconCachePath: null,
    steamAppId: null,
    ...overrides,
  };
}

function makeOrphan(overrides: Partial<OrphanLeftover>): OrphanLeftover {
  return {
    id: "orphan:1",
    name: "OldApp",
    category: "appdata_local",
    path: "C:\\Users\\Alice\\AppData\\Local\\OldApp",
    sizeBytes: 1 * GB,
    lastModifiedDate: "2025-05-01",
    inactiveDays: 400,
    confidence: "high",
    reason: "Aucun programme correspondant",
    ...overrides,
  };
}

describe("spaceAdvisor", () => {
  it("exclut les éléments d'usage inconnu, les sauvegardes de jeux et les fichiers sensibles", () => {
    const unknownUsage = makeItem({
      id: "unknown",
      name: "Big Tool Unknown",
      sizeBytes: 20 * GB,
      lastUsedAt: null,
    });
    const dormantGame = makeItem({
      id: "dormant",
      name: "Old Game",
      kind: "game",
      source: "steam",
      drive: "D:",
      sizeBytes: 30 * GB,
      lastUsedAt: "2026-03-01",
    });
    const saveOrphan = makeOrphan({
      id: "save",
      name: "MyGameSaves",
      category: "my_games",
      path: "C:\\Users\\Alice\\Documents\\My Games\\MyGameSaves",
      probableSaves: true,
    });
    const sensitiveOrphan = makeOrphan({
      id: "sens",
      name: "Wallet",
      containsSensitiveFiles: true,
    });
    const shaderCache = makeOrphan({
      id: "shader",
      name: "12345",
      category: "steam_shadercache",
      path: "D:\\SteamLibrary\\steamapps\\shadercache\\12345",
      sizeBytes: 3 * GB,
    });

    const report = buildSpaceAdvice({
      items: [unknownUsage, dormantGame],
      orphans: [saveOrphan, sensitiveOrphan, shaderCache],
      nowMs: NOW,
    });

    const ids = report.suggestions.map((s) => s.id);
    expect(ids).toContain("orphan:shader");
    expect(ids).toContain("item:dormant");
    expect(ids).not.toContain("item:unknown");
    expect(ids).not.toContain("orphan:save");
    expect(ids).not.toContain("orphan:sens");

    // Le cache reconstructible (risque faible) est classé avant le jeu dormant (risque moyen).
    expect(report.suggestions[0].kind).toBe("reconstructible_cache");
    expect(report.suggestions[0].howItRebuilds).toContain("Steam");
  });

  it("détecte les doublons de jeux multi-launchers et les familles de runtimes en lecture seule", () => {
    const items = [
      makeItem({
        id: "steam:cyber",
        name: "Cyber Quest™",
        kind: "game",
        source: "steam",
        sizeBytes: 60 * GB,
      }),
      makeItem({
        id: "epic:cyber",
        name: "Cyber Quest",
        kind: "game",
        source: "launcher",
        sizeBytes: 58 * GB,
      }),
      makeItem({
        id: "vc1",
        name: "Microsoft Visual C++ 2015-2022 Redistributable (x64)",
        sizeBytes: 50 * 1024 * 1024,
      }),
      makeItem({
        id: "vc2",
        name: "Microsoft Visual C++ 2013 Redistributable (x86)",
        sizeBytes: 25 * 1024 * 1024,
      }),
    ];

    const report = buildSpaceAdvice({ items, orphans: [], nowMs: NOW });
    expect(report.duplicateGames).toHaveLength(1);
    expect(report.duplicateGames[0].items).toHaveLength(2);
    expect(report.runtimeFamilies).toHaveLength(1);
    expect(report.runtimeFamilies[0].family).toContain("Visual C++");
    // Les runtimes ne sont jamais proposés dans les suggestions de suppression.
    expect(report.suggestions.some((s) => s.item?.id === "vc1" || s.item?.id === "vc2")).toBe(
      false,
    );
  });

  it("pré-sélectionne les suggestions jusqu'à atteindre l'objectif en Go", () => {
    const report = buildSpaceAdvice({
      items: [
        makeItem({ id: "a", name: "App A", sizeBytes: 15 * GB, lastUsedAt: "2026-01-01" }),
        makeItem({ id: "b", name: "App B", sizeBytes: 10 * GB, lastUsedAt: "2026-01-01" }),
      ],
      orphans: [
        makeOrphan({
          id: "c",
          name: "Shader",
          category: "steam_shadercache",
          path: "C:\\Steam\\steamapps\\shadercache\\1",
          sizeBytes: 5 * GB,
        }),
      ],
      nowMs: NOW,
    });

    const picked = pickSuggestionsForGoal(report.suggestions, 18 * GB);
    expect(picked.has("orphan:c")).toBe(true);
    expect(picked.has("item:a")).toBe(true);
    expect(picked.has("item:b")).toBe(false);
  });
});
