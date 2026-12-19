import { describe, expect, it } from "vitest";
import type { InstalledItem } from "../types/inventory";
import {
  MAX_IMPORT_ITEMS,
  MOKURO_PACK_FORMAT,
  WINGET_SCHEMA_URL,
  buildMokuroPackManifest,
  buildWingetImportManifest,
  compareInventories,
  parseImportedManifest,
  stableRowKeys,
} from "./reinstallPack";

const LOCAL_ITEMS: InstalledItem[] = [
  {
    id: "reg:hklm64:7-Zip",
    name: "7-Zip 24.08 (x64 edition)",
    kind: "program",
    source: "registry_hklm_64",
    publisher: "Igor Pavlov",
    version: "24.08",
    installLocation: "C:\\Users\\Alice\\Programs\\7-Zip",
    drive: "C:",
    sizeBytes: 6_000_000,
    sizeSource: "disk_exact",
    installDate: "2025-01-10",
    lastUsedAt: null,
    uninstallString: "C:\\Users\\Alice\\Programs\\7-Zip\\Uninstall.exe",
    displayIcon: "C:\\Users\\Alice\\Programs\\7-Zip\\7zFM.exe",
    steamAppId: null,
  },
  {
    id: "reg:hkcu:VSCode",
    name: "Microsoft Visual Studio Code",
    kind: "program",
    source: "registry_hkcu",
    publisher: "Microsoft",
    version: "1.95.0",
    installLocation: "C:\\Users\\Alice\\AppData\\Local\\Programs\\VSCode",
    drive: "C:",
    sizeBytes: 400_000_000,
    sizeSource: "disk_exact",
    installDate: "2025-02-01",
    lastUsedAt: null,
    uninstallString: "C:\\Users\\Alice\\AppData\\Local\\Programs\\VSCode\\unins000.exe",
    displayIcon: null,
    steamAppId: null,
  },
  {
    id: "steam:1091500",
    name: "Cyberpunk 2077",
    kind: "game",
    source: "steam",
    publisher: "CD PROJEKT RED",
    version: null,
    installLocation: "D:\\SteamLibrary\\steamapps\\common\\Cyberpunk 2077",
    drive: "D:",
    sizeBytes: 70_000_000_000,
    sizeSource: "disk_exact",
    installDate: "2024-11-15",
    lastUsedAt: "2026-10-01",
    uninstallString: "steam://uninstall/1091500",
    displayIcon: null,
    steamAppId: 1091500,
  },
];

describe("reinstallPack", () => {
  it("génère un Pack Mokuro anonymisé sans aucun chemin personnel", () => {
    const pack = buildMokuroPackManifest(
      LOCAL_ITEMS,
      { "reg:hklm64:7-Zip": "7zip.7zip", "reg:hkcu:VSCode": "Microsoft.VisualStudioCode" },
      "PC Principal",
      new Date("2026-12-05T12:00:00.000Z"),
    );

    const serialized = JSON.stringify(pack);
    expect(pack.format).toBe(MOKURO_PACK_FORMAT);
    expect(pack.itemCount).toBe(3);
    expect(pack.label).toBe("PC Principal");
    expect(serialized).not.toContain("Alice");
    expect(serialized).not.toContain("Uninstall.exe");
    expect(serialized).not.toContain("SteamLibrary");
    expect(pack.items.find((i) => i.wingetId === "7zip.7zip")?.version).toBe("24.08");
  });

  it("reprend notes et étiquettes, chemins de profil masqués, et les relit à l'import", () => {
    const pack = buildMokuroPackManifest(LOCAL_ITEMS, {}, "PC", new Date("2026-12-05T12:00:00.000Z"), {
      "steam:1091500": { note: " Sauvegardes dans C:\\Users\\Alice\\Saved ", tags: ["À garder"] },
      "reg:hkcu:VSCode": { note: "", tags: ["À réinstaller", "Perso"] },
    });
    const game = pack.items.find((i) => i.steamAppId === 1091500)!;
    expect(game.note).toBe("Sauvegardes dans %USERPROFILE%\\Saved");
    expect(game.tags).toEqual(["À garder"]);
    const code = pack.items.find((i) => i.name === "Microsoft Visual Studio Code")!;
    expect(code).not.toHaveProperty("note");
    expect(pack.items.find((i) => i.name.startsWith("7-Zip"))).not.toHaveProperty("tags");

    const imported = parseImportedManifest(
      JSON.stringify({
        ...pack,
        items: [...pack.items, { name: "Bad", tags: ["  ", 42, "x".repeat(80)], note: 7 }],
      }),
    );
    expect(imported.items.find((i) => i.steamAppId === 1091500)?.tags).toEqual(["À garder"]);
    expect(imported.items.find((i) => i.name === "Bad")).toEqual(
      expect.objectContaining({ tags: ["x".repeat(30)] }),
    );
    expect(imported.items.find((i) => i.name === "Bad")).not.toHaveProperty("note");
  });

  it("génère un manifeste officiel winget import dédupliqué et groupé par source", () => {
    const manifest = buildWingetImportManifest(
      [
        { packageIdentifier: "Microsoft.VisualStudioCode", source: "winget" },
        { packageIdentifier: "7zip.7zip", source: "winget" },
        { packageIdentifier: "7zip.7zip", source: "winget" },
        { packageIdentifier: "9NBLGGH4NNS1", source: "msstore" },
        { packageIdentifier: "bad; calc.exe", source: "winget" },
      ],
      new Date("2026-12-05T12:00:00.000Z"),
    );

    expect(manifest.$schema).toBe(WINGET_SCHEMA_URL);
    expect(manifest.Sources).toHaveLength(2);
    expect(manifest.Sources[0].SourceDetails.Name).toBe("winget");
    expect(manifest.Sources[0].Packages).toEqual([
      { PackageIdentifier: "7zip.7zip" },
      { PackageIdentifier: "Microsoft.VisualStudioCode" },
    ]);
    expect(manifest.Sources[1].SourceDetails.Name).toBe("msstore");
    expect(manifest.Sources[1].Packages).toEqual([{ PackageIdentifier: "9NBLGGH4NNS1" }]);
  });

  it("parse un Pack Mokuro et un manifeste winget puis calcule le PC Diff", () => {
    const remotePack = parseImportedManifest(
      JSON.stringify({
        format: MOKURO_PACK_FORMAT,
        schemaVersion: 1,
        exportedAt: "2026-12-01T10:00:00.000Z",
        label: "PC Portable",
        itemCount: 3,
        items: [
          {
            name: "7-Zip 24.09 (x64)",
            publisher: "Igor Pavlov",
            version: "24.09",
            kind: "program",
            source: "registry_hklm_64",
            wingetId: "7zip.7zip",
            steamAppId: null,
          },
          {
            name: "Microsoft Visual Studio Code",
            publisher: "Microsoft",
            version: "1.95.0",
            kind: "program",
            source: "registry_hkcu",
            wingetId: "Microsoft.VisualStudioCode",
            steamAppId: null,
          },
          {
            name: "Git",
            publisher: "The Git Development Community",
            version: "2.47.1",
            kind: "program",
            source: "registry_hklm_64",
            wingetId: "Git.Git",
            steamAppId: null,
          },
        ],
      }),
    );

    const diff = compareInventories(
      LOCAL_ITEMS,
      { "reg:hklm64:7-Zip": "7zip.7zip", "reg:hkcu:VSCode": "Microsoft.VisualStudioCode" },
      remotePack,
    );

    expect(diff.missingLocally.map((i) => i.wingetId)).toEqual(["Git.Git"]);
    expect(diff.versionDiffs).toHaveLength(1);
    expect(diff.versionDiffs[0].localVersion).toBe("24.08");
    expect(diff.versionDiffs[0].remoteVersion).toBe("24.09");
    expect(diff.matching).toHaveLength(1);
    expect(diff.matching[0].wingetId).toBe("Microsoft.VisualStudioCode");
    expect(diff.onlyLocal.map((i) => i.name)).toEqual(["Cyberpunk 2077"]);

    const wingetImported = parseImportedManifest(
      JSON.stringify({
        $schema: WINGET_SCHEMA_URL,
        Sources: [
          {
            SourceDetails: { Name: "winget" },
            Packages: [{ PackageIdentifier: "Git.Git" }, { PackageIdentifier: "7zip.7zip" }],
          },
        ],
      }),
    );
    expect(wingetImported.format).toBe("winget-import");
    expect(wingetImported.items).toHaveLength(2);
  });

  it("caps the number of imported items, across all winget sources", () => {
    const items = Array.from({ length: MAX_IMPORT_ITEMS + 1 }, (_, i) => ({ name: `App ${i}` }));
    expect(() => parseImportedManifest(JSON.stringify({ items }))).toThrow(/trop d'éléments/);
    expect(
      parseImportedManifest(JSON.stringify({ items: items.slice(1) })).items,
    ).toHaveLength(MAX_IMPORT_ITEMS);

    const Packages = Array.from({ length: MAX_IMPORT_ITEMS / 2 + 1 }, (_, i) => ({
      PackageIdentifier: `Vendor.App${i}`,
    }));
    const Sources = [{ Packages }, { Packages }];
    expect(() => parseImportedManifest(JSON.stringify({ Sources }))).toThrow(/trop d'éléments/);
  });

  it("gives rows with the same name distinct keys that survive filtering", () => {
    const rows = [{ name: "Git" }, { name: "Git" }, { name: "Vim" }];
    const keys = stableRowKeys(rows, (row) => row.name);
    expect(rows.map((row) => keys.get(row))).toEqual(["Git#0", "Git#1", "Vim#0"]);
  });
});
