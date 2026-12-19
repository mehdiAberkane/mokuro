import { describe, expect, it } from "vitest";
import { formatPackageManager, isMacPlatform, platformLabels } from "./platform";

describe("platform", () => {
  it("detects the macOS WebView from its user agent", () => {
    expect(isMacPlatform("Mozilla/5.0 (Macintosh; Intel Mac OS X 15_2) AppleWebKit/605.1.15")).toBe(true);
    expect(isMacPlatform("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Edg/131.0")).toBe(false);
  });

  it("gives platform-specific labels and package manager names", () => {
    expect(platformLabels(true).fileManager).toBe("Finder");
    expect(platformLabels(false).fileManager).toBe("Explorateur");
    expect(platformLabels(false).systemSources).toContain("Registre");
    expect(platformLabels(true).systemSources).not.toContain("Windows");
    expect(formatPackageManager("winget")).toBe("winget");
    expect(formatPackageManager("homebrew")).toBe("Homebrew");
    expect(formatPackageManager(null)).toBe("gestionnaire de paquets");
  });
});
