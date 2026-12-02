import { describe, expect, it } from "vitest";
import type { InstalledItem } from "../types/inventory";
import { formatItemSummary } from "./itemClipboard";

const SAMPLE_ITEM: InstalledItem = {
  id: "reg:hkcu:SynthApp",
  name: "Synth App",
  kind: "program",
  source: "registry_hkcu",
  publisher: "Synth Corp",
  version: "2.1.0",
  installLocation: "C:\\Users\\Alice\\AppData\\Local\\Programs\\SynthApp",
  drive: "C:",
  sizeBytes: 256 * 1024 * 1024,
  sizeSource: "disk_exact",
  installDate: "2026-09-12",
  lastUsedAt: null,
  uninstallString: "C:\\Users\\Alice\\AppData\\Local\\Programs\\SynthApp\\unins000.exe",
  displayIcon: null,
  steamAppId: null,
};

describe("formatItemSummary", () => {
  it("formats item details and anonymizes paths in privacy mode", () => {
    const plain = formatItemSummary(SAMPLE_ITEM, false);
    expect(plain).toContain("Nom : Synth App");
    expect(plain).toContain("Dossier : C:\\Users\\Alice\\AppData\\Local\\Programs\\SynthApp");

    const safe = formatItemSummary(SAMPLE_ITEM, true);
    expect(safe).toContain("Dossier : %LOCALAPPDATA%\\Programs\\SynthApp");
    expect(safe).not.toContain("Alice");
  });
});
