import { beforeEach, describe, expect, it } from "vitest";
import {
  DEFAULT_THEME_ID,
  THEME_STORAGE_KEY,
  THEMES,
  applyTheme,
  initTheme,
  loadTheme,
  setTheme,
} from "./theme";

describe("theme", () => {
  beforeEach(() => {
    window.localStorage.clear();
    document.documentElement.removeAttribute("data-theme");
    document.documentElement.classList.remove("dark", "light");
  });

  it("defaults to obsidian and ignores invalid stored values", () => {
    expect(loadTheme()).toBe(DEFAULT_THEME_ID);
    window.localStorage.setItem(THEME_STORAGE_KEY, "nonexistent");
    expect(loadTheme()).toBe(DEFAULT_THEME_ID);
  });

  it("persists selected theme and updates documentElement attributes and classes", () => {
    setTheme("light");
    expect(window.localStorage.getItem(THEME_STORAGE_KEY)).toBe("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(document.documentElement.classList.contains("light")).toBe(true);
    expect(document.documentElement.classList.contains("dark")).toBe(false);

    setTheme("nord");
    expect(document.documentElement.dataset.theme).toBe("nord");
    expect(document.documentElement.classList.contains("dark")).toBe(true);
    expect(document.documentElement.classList.contains("light")).toBe(false);
  });

  it("applies persisted theme on initTheme and exposes all predefined themes", () => {
    window.localStorage.setItem(THEME_STORAGE_KEY, "todoist-red");
    const active = initTheme();
    expect(active).toBe("todoist-red");
    expect(document.documentElement.dataset.theme).toBe("todoist-red");
    expect(THEMES.length).toBeGreaterThanOrEqual(5);

    applyTheme("midnight");
    expect(document.documentElement.dataset.theme).toBe("midnight");
  });
});
