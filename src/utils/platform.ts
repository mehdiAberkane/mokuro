import type { PackageManagerKind } from "../types/inventory";

/** Vrai dans la WebView macOS (WKWebView annonce « Macintosh »). */
export function isMacPlatform(userAgent: string = globalThis.navigator?.userAgent ?? ""): boolean {
  return /Macintosh|Mac OS X/i.test(userAgent);
}

/** Textes qui doivent rester propres à la plateforme (MOK-45). */
export interface PlatformLabels {
  fileManager: string;
  systemSources: string;
  gameSources: string;
  signatureCheck: string;
  volumeExamples: string;
  userPathsHint: string;
}

const WINDOWS_LABELS: PlatformLabels = {
  fileManager: "Explorateur",
  systemSources: "Registre Windows 32 & 64 bits",
  gameSources: "vos bibliothèques Steam et le Registre Windows",
  signatureCheck: "WinVerifyTrust actif",
  volumeExamples: "C:, D:, …",
  userPathsHint: "%USERPROFILE%",
};

const MAC_LABELS: PlatformLabels = {
  fileManager: "Finder",
  systemSources: "Dossiers Applications et Mac App Store",
  gameSources: "vos bibliothèques de jeux et le dossier Applications",
  signatureCheck: "Signature du code vérifiée",
  volumeExamples: "/, /Volumes/…",
  userPathsHint: "~",
};

export function platformLabels(mac: boolean = isMacPlatform()): PlatformLabels {
  return mac ? MAC_LABELS : WINDOWS_LABELS;
}

/** Nom affiché d'un gestionnaire de paquets reçu du backend. */
export function formatPackageManager(kind: PackageManagerKind | null | undefined): string {
  switch (kind) {
    case "winget":
      return "winget";
    case "homebrew":
      return "Homebrew";
    default:
      return "gestionnaire de paquets";
  }
}
