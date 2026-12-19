import { describe, expect, it } from "vitest";
import { foldText, matchGlobalShortcut } from "./shortcuts";

const key = (k: string, mods: Partial<Record<"ctrlKey" | "metaKey" | "altKey" | "shiftKey", boolean>> = {}) => ({
  key: k,
  ctrlKey: false,
  metaKey: false,
  altKey: false,
  shiftKey: false,
  ...mods,
});

describe("shortcuts", () => {
  it("maps Ctrl or Cmd shortcuts and F5", () => {
    expect(matchGlobalShortcut(key("f", { ctrlKey: true }))).toBe("search");
    expect(matchGlobalShortcut(key("F", { metaKey: true }))).toBe("search");
    expect(matchGlobalShortcut(key("k", { ctrlKey: true }))).toBe("palette");
    expect(matchGlobalShortcut(key("F5"))).toBe("rescan");
    expect(matchGlobalShortcut(key("r", { metaKey: true }))).toBe("rescan");
  });

  it("leaves other keys and combinations to the page", () => {
    expect(matchGlobalShortcut(key("f"))).toBeNull();
    expect(matchGlobalShortcut(key("k", { ctrlKey: true, altKey: true }))).toBeNull();
    expect(matchGlobalShortcut(key("f", { ctrlKey: true, shiftKey: true }))).toBeNull();
    expect(matchGlobalShortcut(key("F5", { ctrlKey: true }))).toBeNull();
    expect(matchGlobalShortcut(key("c", { ctrlKey: true }))).toBeNull();
  });

  it("folds accents and case for searching", () => {
    expect(foldText("Évolution Paramètres")).toBe("evolution parametres");
  });
});
