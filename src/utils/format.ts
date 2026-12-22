import type { ItemSource, SizeSource } from "../types/inventory";
import { isMacPlatform } from "./platform";

/** Le Finder compte en base 1000 (1 Go = 10⁹ octets), l'Explorateur Windows en base 1024. */
export function formatBytes(
  bytes: number | null | undefined,
  base: 1000 | 1024 = isMacPlatform() ? 1000 : 1024,
): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes) || bytes < 0) {
    return "Inconnue";
  }
  if (bytes === 0) return "0 o";

  const units = ["o", "Ko", "Mo", "Go", "To"];
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(base)), units.length - 1);
  const value = bytes / base ** index;
  const formatted = value >= 100 || index === 0 ? value.toFixed(0) : value.toFixed(1);
  return `${formatted.replace(".", ",")} ${units[index]}`;
}

/**
 * Taille d'un élément : une mesure partielle (parcours interrompu par un plafond)
 * n'est qu'un minimum et s'affiche « ≥ X ».
 */
export function formatItemSize(item: { sizeBytes: number | null; sizeSource: SizeSource }): string {
  const formatted = formatBytes(item.sizeBytes);
  return item.sizeSource === "disk_partial" && item.sizeBytes !== null
    ? `≥ ${formatted}`
    : formatted;
}

export function formatSourceLabel(source: ItemSource): string {
  switch (source) {
    case "registry_hklm_64":
      return "Registre 64-bit";
    case "registry_hklm_32":
      return "Registre 32-bit";
    case "registry_hkcu":
      return "Utilisateur (HKCU)";
    case "steam":
      return "Steam";
    case "launcher":
      return "Launcher PC";
    case "scoop":
      return "Scoop";
    case "chocolatey":
      return "Chocolatey";
    case "cargo":
      return "Cargo";
    case "portable":
      return "Portable";
    case "ms_store":
      return "Microsoft Store";
    case "mac_app":
      return "Applications (Mac)";
    case "mac_app_store":
      return "Mac App Store";
    case "homebrew_cask":
      return "Homebrew (cask)";
    case "homebrew_formula":
      return "Homebrew (formule)";
    case "other":
      return "Autre";
  }
}

export function formatSizeSourceLabel(source: SizeSource): string {
  switch (source) {
    case "disk_exact":
      return "Disque (exact)";
    case "disk_partial":
      return "Disque (mesure partielle)";
    case "steam_manifest":
      return "Manifest Steam";
    case "registry_estimated":
      return "Estimée (Registre)";
    case "unknown":
      return "Inconnue";
  }
}

export function formatRelativeTime(timestampMs: number | null): string {
  if (!timestampMs) return "Jamais";
  const diffSec = Math.max(0, Math.floor((Date.now() - timestampMs) / 1000));
  if (diffSec < 10) return "À l'instant";
  if (diffSec < 60) return `Il y a ${diffSec} s`;
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `Il y a ${diffMin} min`;
  const diffHours = Math.floor(diffMin / 60);
  if (diffHours < 24) return `Il y a ${diffHours} h`;
  return new Date(timestampMs).toLocaleDateString("fr-FR");
}

/** Nom d'un volume : « / » et « /Volumes/… » (macOS) ne parlent pas à l'utilisateur. */
export function formatVolumeName(drive: string): string {
  if (drive === "/") return "Disque de démarrage";
  return drive.startsWith("/Volumes/") ? drive.slice("/Volumes/".length) : `Disque ${drive}`;
}
