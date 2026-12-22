import { describe, expect, it } from "vitest";
import {
  formatBytes,
  formatItemSize,
  formatSizeSourceLabel,
  formatSourceLabel,
  formatVolumeName,
} from "./format";

describe("format utilities", () => {
  it("formats byte sizes cleanly in French", () => {
    expect(formatBytes(null)).toBe("Inconnue");
    expect(formatBytes(undefined)).toBe("Inconnue");
    expect(formatBytes(0)).toBe("0 o");
    expect(formatBytes(512)).toBe("512 o");
    expect(formatBytes(1536)).toBe("1,5 Ko");
    expect(formatBytes(250 * 1024 * 1024)).toBe("250 Mo");
    expect(formatBytes(42.5 * 1024 * 1024 * 1024)).toBe("42,5 Go");
  });

  it("counts in base 1000 on macOS, like the Finder", () => {
    expect(formatBytes(999, 1000)).toBe("999 o");
    expect(formatBytes(1500, 1000)).toBe("1,5 Ko");
    expect(formatBytes(994_700_000_000, 1000)).toBe("995 Go");
  });

  it("names volumes in words a user recognises", () => {
    expect(formatVolumeName("C:")).toBe("Disque C:");
    expect(formatVolumeName("/")).toBe("Disque de démarrage");
    expect(formatVolumeName("/Volumes/Sauvegarde")).toBe("Sauvegarde");
  });

  it("maps sources and size sources to readable labels", () => {
    expect(formatSourceLabel("registry_hklm_64")).toBe("Registre 64-bit");
    expect(formatSourceLabel("steam")).toBe("Steam");
    expect(formatSourceLabel("mac_app")).toBe("Applications (Mac)");
    expect(formatSourceLabel("mac_app_store")).toBe("Mac App Store");
    expect(formatSourceLabel("homebrew_cask")).toBe("Homebrew (cask)");
    expect(formatSourceLabel("homebrew_formula")).toBe("Homebrew (formule)");
    expect(formatSourceLabel("scoop")).toBe("Scoop");
    expect(formatSourceLabel("chocolatey")).toBe("Chocolatey");
    expect(formatSourceLabel("cargo")).toBe("Cargo");
    expect(formatSourceLabel("portable")).toBe("Portable");
    expect(formatSourceLabel("launcher")).toBe("Launcher PC");
    expect(formatSizeSourceLabel("disk_exact")).toBe("Disque (exact)");
    expect(formatSizeSourceLabel("steam_manifest")).toBe("Manifest Steam");
  });

  it("shows a partial disk measurement as a minimum, never as an exact size", () => {
    const size = 12 * 1024 * 1024 * 1024;
    expect(formatItemSize({ sizeBytes: size, sizeSource: "disk_partial" })).toBe("≥ 12,0 Go");
    expect(formatItemSize({ sizeBytes: size, sizeSource: "disk_exact" })).toBe("12,0 Go");
    expect(formatItemSize({ sizeBytes: 0, sizeSource: "disk_exact" })).toBe("0 o");
    expect(formatItemSize({ sizeBytes: null, sizeSource: "disk_partial" })).toBe("Inconnue");
    expect(formatSizeSourceLabel("disk_partial")).toBe("Disque (mesure partielle)");
  });
});
