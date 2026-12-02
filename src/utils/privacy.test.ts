import { describe, expect, it } from "vitest";
import { anonymizePathText } from "./privacy";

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
});
