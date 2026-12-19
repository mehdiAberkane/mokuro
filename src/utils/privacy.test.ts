import { describe, expect, it } from "vitest";
import type { InstalledItem } from "../types/inventory";
import { anonymizeInstalledItems, anonymizePathText } from "./privacy";

describe("privacy anonymization", () => {
  it("replaces LocalAppData, AppData and UserProfile paths case-insensitively", () => {
    expect(anonymizePathText("C:\\Users\\Alice\\AppData\\Local\\Programs\\VS Code")).toBe(
      "%LOCALAPPDATA%\\Programs\\VS Code",
    );
    expect(anonymizePathText("c:\\users\\alice\\appdata\\roaming\\itch\\apps\\demo")).toBe(
      "%APPDATA%\\itch\\apps\\demo",
    );
    expect(anonymizePathText("C:\\Users\\Alice\\scoop\\apps\\rg")).toBe(
      "%USERPROFILE%\\scoop\\apps\\rg",
    );
    expect(
      anonymizePathText('"C:\\Users\\Alice\\AppData\\Local\\Programs\\App\\unins000.exe" /S'),
    ).toBe('"%LOCALAPPDATA%\\Programs\\App\\unins000.exe" /S');
  });

  it("keeps Public/Default and system paths intact", () => {
    expect(anonymizePathText("C:\\Users\\Public\\Games")).toBe("C:\\Users\\Public\\Games");
    expect(anonymizePathText("C:\\Program Files\\7-Zip")).toBe("C:\\Program Files\\7-Zip");
  });

  it("reuses the anonymized copy of unchanged items only", () => {
    const a = { id: "a", installLocation: "C:\\Users\\Alice\\App" } as InstalledItem;
    const b = { id: "b", installLocation: null } as InstalledItem;
    const first = anonymizeInstalledItems([a, b]);
    const second = anonymizeInstalledItems([{ ...a, sizeBytes: 5 }, b]);

    expect(first[0].installLocation).toBe("%USERPROFILE%\\App");
    expect(second[0].sizeBytes).toBe(5);
    expect(second[0]).not.toBe(first[0]);
    expect(second[1]).toBe(first[1]);
  });

  it("anonymizes macOS home paths but keeps shared and nested Users folders", () => {
    expect(anonymizePathText("/Users/alice/Applications/Foo.app")).toBe("~/Applications/Foo.app");
    expect(anonymizePathText('open "/Users/bob" now')).toBe('open "~" now');
    expect(anonymizePathText("/Users/Shared/Data")).toBe("/Users/Shared/Data");
    expect(anonymizePathText("/Volumes/Backup/Users/alice")).toBe("/Volumes/Backup/Users/alice");
    expect(anonymizePathText("C:\\Users\\Alice\\x")).toBe("%USERPROFILE%\\x");
  });
});
