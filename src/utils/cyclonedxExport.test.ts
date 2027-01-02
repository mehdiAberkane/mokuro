import { describe, expect, it } from "vitest";
import type { InstalledItem } from "../types/inventory";
import { buildCycloneDxBom, buildItemPurl } from "./cyclonedxExport";

function makeItem(overrides: Partial<InstalledItem>): InstalledItem {
  return {
    id: "reg:1",
    name: "Demo Tool",
    kind: "program",
    source: "registry_hklm_64",
    publisher: "Acme Corp",
    version: "1.2.3",
    installLocation: "C:\\Users\\Alice\\AppData\\Local\\DemoTool",
    drive: "C:",
    sizeBytes: 1024,
    sizeSource: "disk_exact",
    installDate: null,
    versionDate: null,
    lastUsedAt: null,
    uninstallString: "C:\\Users\\Alice\\unins000.exe",
    displayIcon: null,
    iconCachePath: null,
    steamAppId: null,
    startupImpact: "none",
    startupEntries: [],
    ...overrides,
  };
}

describe("cyclonedxExport", () => {
  it("builds PURLs by source (winget, brew, cargo, steam, generic)", () => {
    expect(buildItemPurl(makeItem({}), "2.45.0", "Git.Git")).toEqual({
      purl: "pkg:winget/Git.Git@2.45.0",
      purlType: "winget",
    });
    expect(
      buildItemPurl(
        makeItem({ id: "homebrew:formula:ripgrep", source: "homebrew_formula", name: "ripgrep" }),
        "14.1.0",
      ),
    ).toEqual({
      purl: "pkg:brew/ripgrep@14.1.0",
      purlType: "brew",
    });
    expect(
      buildItemPurl(makeItem({ source: "cargo", name: "fd-find" }), "10.2.0"),
    ).toEqual({
      purl: "pkg:cargo/fd-find@10.2.0",
      purlType: "cargo",
    });
    expect(
      buildItemPurl(makeItem({ source: "steam", steamAppId: 730, name: "CS2" }), "1.0"),
    ).toEqual({
      purl: "pkg:generic/steam-730@1.0?source=steam",
      purlType: "generic",
    });
  });

  it("exports valid CycloneDX 1.5 JSON without personal paths and skips items without version", () => {
    const items = [
      makeItem({ id: "a", name: "Git", version: "2.56.1" }),
      makeItem({ id: "b", name: "NoVersionApp", version: null }),
      makeItem({ id: "c", name: "ripgrep", source: "cargo", version: "14.1.0" }),
    ];

    const outcome = buildCycloneDxBom(items, {
      wingetByItemId: { a: "Git.Git" },
      now: new Date("2027-01-02T12:00:00.000Z"),
    });

    expect(outcome.exportedCount).toBe(2);
    expect(outcome.skippedNoVersionCount).toBe(1);
    expect(outcome.bom.bomFormat).toBe("CycloneDX");
    expect(outcome.bom.specVersion).toBe("1.5");
    expect(outcome.bom.dependencies[0].dependsOn).toHaveLength(2);

    const json = JSON.stringify(outcome.bom);
    expect(json).not.toContain("Alice");
    expect(json).not.toContain("AppData");
    expect(json).toContain("pkg:winget/Git.Git@2.56.1");
    expect(json).toContain("pkg:cargo/ripgrep@14.1.0");
    expect(json).toContain("nyx:direct");
  });
});
