import { describe, expect, it } from "vitest";
import type { InstalledItem } from "../types/inventory";
import { computeStorageAnalytics } from "./storageAnalytics";
import { buildStorageReport, csvCell, inventoryToCsv, markdownText } from "./exportFiles";

const GB = 1024 ** 3;

function item(overrides: Partial<InstalledItem>): InstalledItem {
  return {
    id: "reg:x",
    name: "Tool",
    kind: "program",
    source: "registry_hklm_64",
    publisher: null,
    version: null,
    installLocation: "C:\\Users\\Alice\\Tool",
    drive: "C:",
    sizeBytes: 2 * GB,
    sizeSource: "disk_exact",
    installDate: null,
    lastUsedAt: null,
    uninstallString: "C:\\Users\\Alice\\Tool\\uninstall.exe",
    displayIcon: null,
    steamAppId: null,
    ...overrides,
  };
}

describe("exportFiles", () => {
  it("neutralises spreadsheet formulas and quotes separators", () => {
    expect(csvCell("=HYPERLINK(\"http://x\")")).toBe("\"'=HYPERLINK(\"\"http://x\"\")\"");
    expect(csvCell("+cmd")).toBe("'+cmd");
    expect(csvCell("-2")).toBe("'-2");
    expect(csvCell("@SUM(A1)")).toBe("'@SUM(A1)");
    expect(csvCell("\tTab")).toBe("'\tTab");
    expect(csvCell("Alpha; Beta")).toBe('"Alpha; Beta"');
    expect(csvCell("Line\nBreak")).toBe('"Line\nBreak"');
    expect(csvCell(-5)).toBe("-5");
    expect(csvCell(null)).toBe("");
  });

  it("exports visible items in order, without any path or command", () => {
    const csv = inventoryToCsv([
      item({ name: "=evil()", publisher: "Acme; Inc", version: "1.2" }),
      item({ id: "steam:1", name: "Game", kind: "game", source: "steam", sizeBytes: null }),
    ]);
    expect(csv.startsWith("\uFEFFNom;Catégorie;Source;")).toBe(true);
    const lines = csv.trimEnd().split("\r\n");
    expect(lines).toHaveLength(3);
    expect(lines[1]).toMatch(/^'=evil\(\);Logiciel;.*;"Acme; Inc";1\.2;2147483648;2(,0)? Go;/);
    expect(lines[2]).toMatch(/^Game;Jeu;Steam;/);
    expect(csv).not.toMatch(/Users|uninstall/);
  });

  it("keeps markdown inert", () => {
    expect(markdownText("<img src=x onerror=alert(1)> [a](b) | *x*")).toBe(
      "&lt;img src=x onerror=alert(1)&gt; \\[a\\](b) \\| \\*x\\*",
    );
  });

  it("builds a readable storage report with drives, heaviest and dormant items", () => {
    const now = Date.UTC(2026, 11, 1);
    const analytics = computeStorageAnalytics(
      [
        item({ id: "a", name: "Big | Game", kind: "game", drive: "D:", sizeBytes: 50 * GB, lastUsedAt: "2025-01-01" }),
        item({ id: "b", name: "Editor", sizeBytes: 3 * GB, lastUsedAt: "2026-11-30" }),
        item({ id: "c", name: "Mystery", sizeBytes: 1 * GB }),
      ],
      { dormantThresholdDays: 90, nowMs: now },
    );
    const report = buildStorageReport(analytics, {
      kindLabel: "logiciels et jeux",
      driveLabel: "tous les lecteurs",
      dormantThresholdDays: 90,
      generatedAt: new Date(now),
    });

    expect(report).toMatch(/^# Rapport de stockage Mokuro/);
    expect(report).toMatch(/\| D: \| 50(,0)? Go \|/);
    expect(report).toContain("Big \\| Game");
    expect(report).toMatch(/## Dormants[\s\S]*Big \\\| Game \| 50(,0)? Go \| 2025-01-01/);
    expect(report).toContain("Usage inconnu (non compté comme dormant) : 1 élément(s)");
    expect(report).not.toMatch(/Users|uninstall/);
  });
});
