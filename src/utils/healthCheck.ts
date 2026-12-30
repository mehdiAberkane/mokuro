import type {
  AuthenticodeInfo,
  BrowserCleanReport,
  CleanSampleEntry,
  ManagedStartupEntry,
  OrphanLeftover,
  OrphanScanReport,
  SystemCleanReport,
} from "../types/inventory";
import { isWeakMacSignature } from "./macSignature";

/**
 * Seules catégories système proposées par le bilan : leur contenu est temporaire ou recréé par les
 * applications. Corbeille, journaux et caches de développement restent dans « Nettoyage système ».
 */
const SAFE_SYSTEM_CATEGORIES = new Set(["user_temp", "explorer_thumbnails", "macos_user_caches"]);

/** Déjà compris dans `macos_user_caches`, ou journaux. */
const SKIPPED_ORPHAN_CATEGORIES = new Set(["my_games", "mac_caches", "mac_logs"]);

export type CleanupKind = "system" | "browser" | "orphan";

export interface CleanupItem {
  /** Unique dans la liste : `kind:targetId`. */
  key: string;
  kind: CleanupKind;
  targetId: string;
  label: string;
  detail: string;
  path: string | null;
  sizeBytes: number;
  samples: CleanSampleEntry[];
  /** Raison pour laquelle l'élément ne peut pas être nettoyé maintenant. */
  blocked: string | null;
  /** Présent pour un navigateur détecté en cours d'exécution afin de proposer sa fermeture. */
  browserId?: string;
  browserName?: string;
  runningInBackground?: boolean;
}

export function buildCleanupItems(
  system: SystemCleanReport | null,
  browsers: BrowserCleanReport | null,
  orphans: OrphanScanReport | null,
): CleanupItem[] {
  const items: CleanupItem[] = [];
  for (const category of system?.categories ?? []) {
    if (!SAFE_SYSTEM_CATEGORIES.has(category.id) || !category.available) continue;
    items.push({
      key: `system:${category.id}`,
      kind: "system",
      targetId: category.id,
      label: category.label,
      detail: category.description,
      path: category.path,
      sizeBytes: category.sizeBytes,
      samples: category.sampleEntries,
      blocked: null,
    });
  }
  for (const browser of browsers?.browsers ?? []) {
    for (const category of browser.categories) {
      if (category.kind !== "cache") continue;
      const blocked = browser.isRunning
        ? browser.runningInBackground
          ? `${browser.name} tourne en arrière-plan (Startup Boost).`
          : `Fermez ${browser.name}, puis relancez le bilan.`
        : null;
      items.push({
        key: `browser:${category.id}`,
        kind: "browser",
        targetId: category.id,
        label: `Cache de ${browser.name}`,
        detail: `${category.description} Historique, cookies et mots de passe ne sont pas touchés.`,
        path: null,
        sizeBytes: category.sizeBytes,
        samples: [],
        blocked,
        ...(browser.isRunning
          ? {
              browserId: browser.id,
              browserName: browser.name,
              runningInBackground: Boolean(browser.runningInBackground),
            }
          : {}),
      });
    }
  }
  for (const orphan of orphans?.items ?? []) {
    if (!isSafeOrphan(orphan)) continue;
    items.push({
      key: `orphan:${orphan.id}`,
      kind: "orphan",
      targetId: orphan.id,
      label: orphan.name,
      detail: orphan.reason,
      path: orphan.path,
      sizeBytes: orphan.sizeBytes,
      samples: [],
      blocked: null,
    });
  }
  return items
    .filter((item) => item.sizeBytes > 0)
    .sort((a, b) => b.sizeBytes - a.sizeBytes || a.label.localeCompare(b.label, "fr"));
}

/** Navigateurs dont les profils sont illisibles : leur cache manque, en partie ou en entier. */
export function unreadableBrowsers(report: BrowserCleanReport | null): string[] {
  return (report?.browsers ?? [])
    .filter((browser) => browser.accessLimited && browser.profileCount === 0)
    .map((browser) => browser.name);
}

function isSafeOrphan(orphan: OrphanLeftover): boolean {
  return (
    orphan.confidence === "high" &&
    !orphan.probableSaves &&
    !orphan.containsSensitiveFiles &&
    !SKIPPED_ORPHAN_CATEGORIES.has(orphan.category)
  );
}

export function sumBytes(items: readonly CleanupItem[]): number {
  return items.reduce((sum, item) => sum + item.sizeBytes, 0);
}

/** Éléments réellement lancés à l'ouverture de session, sans ceux qui attendent d'être appelés. */
export function activeStartupEntries(entries: readonly ManagedStartupEntry[]) {
  return entries.filter((entry) => entry.enabled && !entry.onDemand);
}

export function removeOrphans(
  report: OrphanScanReport,
  removed: ReadonlySet<string>,
): OrphanScanReport {
  const items = report.items.filter((orphan) => !removed.has(orphan.id));
  return {
    ...report,
    items,
    totalBytes: items.reduce((sum, orphan) => sum + orphan.sizeBytes, 0),
    highConfidenceCount: items.filter((orphan) => orphan.confidence === "high").length,
  };
}

/** Problème de signature à signaler, ou `null` (signature correcte ou impossible à vérifier). */
export function signatureProblem(info: AuthenticodeInfo): string | null {
  if (info.status === "unsigned") return "Non signé";
  if (info.status === "invalid") return "Signature invalide";
  if (info.status === "valid" && isWeakMacSignature(info.mac)) return "Auteur non confirmé par Apple";
  return null;
}
