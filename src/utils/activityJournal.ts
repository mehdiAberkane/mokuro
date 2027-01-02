import { csvCell } from "./exportFiles";
import { formatBytes, formatSourceLabel } from "./format";
import { anonymizePathText } from "./privacy";
import {
  clearUninstallJournal,
  loadUninstallJournal,
  type UninstallJournalEntry,
  type UninstallOutcome,
} from "./uninstallJournal";

export type ActivityStatus = UninstallOutcome;

export type ActivityCategory =
  | "uninstall"
  | "update"
  | "clean_system"
  | "clean_browser"
  | "leftovers"
  | "duplicates"
  | "registry"
  | "startup"
  | "restore_point"
  | "game_saves";

export type RestoreSafetyNetKind = "registry" | "orphan" | "game_save" | "startup";

export interface RestoreTargetRef {
  kind: RestoreSafetyNetKind;
  targetId: string;
}

export interface ActivityJournalEntry {
  id: string;
  timestamp: string;
  category: ActivityCategory;
  title: string;
  subtitle?: string | null;
  detail?: string | null;
  status: ActivityStatus;
  freedBytes?: number;
  error?: string | null;
  /** Lien vers la ligne correspondante dans la page « Restaurer » (MOK-124). */
  restoreRef?: RestoreTargetRef | null;
}

const STORAGE_KEY = "mokuro:activity-journal:v1";
const MAX_ENTRIES = 500;
export const ACTIVITY_JOURNAL_UPDATED_EVENT = "mokuro:activity-journal-updated";

export const ACTIVITY_CATEGORY_LABELS: Record<ActivityCategory, string> = {
  uninstall: "Désinstallation",
  update: "Mise à jour",
  clean_system: "Nettoyage système",
  clean_browser: "Nettoyage navigateurs",
  leftovers: "Résidus",
  duplicates: "Doublons",
  registry: "Registre Windows",
  startup: "Démarrage",
  restore_point: "Point de restauration",
  game_saves: "Sauvegardes de jeux",
};

const VALID_CATEGORIES = new Set<string>(Object.keys(ACTIVITY_CATEGORY_LABELS));

function notifyActivityUpdated(): void {
  try {
    window.dispatchEvent(new CustomEvent(ACTIVITY_JOURNAL_UPDATED_EVENT));
  } catch {
    // Ignoré hors DOM complet
  }
}

function isValidActivityEntry(raw: unknown): raw is ActivityJournalEntry {
  if (!raw || typeof raw !== "object") return false;
  const candidate = raw as Record<string, unknown>;
  return (
    typeof candidate.id === "string" &&
    typeof candidate.timestamp === "string" &&
    typeof candidate.category === "string" &&
    VALID_CATEGORIES.has(candidate.category) &&
    typeof candidate.title === "string" &&
    (candidate.status === "done" ||
      candidate.status === "failed" ||
      candidate.status === "cancelled")
  );
}

export function loadActivityJournal(): ActivityJournalEntry[] {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(isValidActivityEntry).slice(0, MAX_ENTRIES);
  } catch {
    return [];
  }
}

function saveActivityJournal(entries: readonly ActivityJournalEntry[]): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(entries.slice(0, MAX_ENTRIES)));
  } catch {
    // Quota localStorage ou environnement restreint
  }
}

export function appendActivityEntry(
  entry: Omit<ActivityJournalEntry, "id" | "timestamp"> & {
    id?: string;
    timestamp?: string;
  },
): ActivityJournalEntry[] {
  const full: ActivityJournalEntry = {
    ...entry,
    id: entry.id ?? `act-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    timestamp: entry.timestamp ?? new Date().toISOString(),
  };
  const next = [full, ...loadActivityJournal()].slice(0, MAX_ENTRIES);
  saveActivityJournal(next);
  notifyActivityUpdated();
  return next;
}

export function uninstallEntryToActivity(entry: UninstallJournalEntry): ActivityJournalEntry {
  return {
    id: `uninstall:${entry.id}`,
    timestamp: entry.timestamp,
    category: "uninstall",
    title: entry.itemName,
    subtitle: `${formatSourceLabel(entry.source)} · ${
      entry.origin === "batch" ? "File en lot" : "Unitaire"
    }`,
    detail: entry.command,
    status: entry.status,
    freedBytes: entry.estimatedFreedBytes,
    error: entry.error ?? null,
  };
}

/**
 * Fusionne le journal d'activité global et le journal historique des désinstallations,
 * triés du plus récent au plus ancien.
 */
export function mergeActivityEntries(
  activityEntries: readonly ActivityJournalEntry[],
  uninstallEntries: readonly UninstallJournalEntry[],
): ActivityJournalEntry[] {
  const merged: ActivityJournalEntry[] = [
    ...activityEntries,
    ...uninstallEntries.map(uninstallEntryToActivity),
  ];
  merged.sort((a, b) => b.timestamp.localeCompare(a.timestamp));
  return merged.slice(0, MAX_ENTRIES);
}

export function loadAllActivityEntries(): ActivityJournalEntry[] {
  return mergeActivityEntries(loadActivityJournal(), loadUninstallJournal());
}

export function clearActivityJournal(): void {
  try {
    window.localStorage.removeItem(STORAGE_KEY);
    notifyActivityUpdated();
  } catch {
    // Ignoré
  }
}

export function clearAllActivityJournals(): void {
  clearActivityJournal();
  clearUninstallJournal();
}

export function anonymizeActivityEntry(entry: ActivityJournalEntry): ActivityJournalEntry {
  return {
    ...entry,
    title: anonymizePathText(entry.title),
    subtitle: entry.subtitle ? anonymizePathText(entry.subtitle) : entry.subtitle,
    detail: entry.detail ? anonymizePathText(entry.detail) : entry.detail,
    error: entry.error ? anonymizePathText(entry.error) : entry.error,
  };
}

export function formatActivityCategoryLabel(category: ActivityCategory): string {
  return ACTIVITY_CATEGORY_LABELS[category];
}

export function formatActivityStatusLabel(status: ActivityStatus): string {
  switch (status) {
    case "done":
      return "Succès";
    case "failed":
      return "Erreur";
    case "cancelled":
      return "Annulé";
  }
}

export function activityJournalToAnonymizedJson(
  entries: readonly ActivityJournalEntry[],
): string {
  return JSON.stringify(
    {
      exportedAt: new Date().toISOString(),
      anonymized: true,
      entries: entries.map(anonymizeActivityEntry),
    },
    null,
    2,
  );
}

export function activityJournalToAnonymizedCsv(
  entries: readonly ActivityJournalEntry[],
): string {
  const headers = [
    "Date",
    "Catégorie",
    "Action",
    "Contexte",
    "Statut",
    "Espace libéré (octets)",
    "Espace libéré",
    "Détail (anonymisé)",
    "Erreur",
  ];
  const lines = [
    headers.map((h) => csvCell(h)).join(";"),
    ...entries.map((raw) => {
      const entry = anonymizeActivityEntry(raw);
      const freed = entry.freedBytes ?? 0;
      return [
        entry.timestamp,
        formatActivityCategoryLabel(entry.category),
        entry.title,
        entry.subtitle ?? "",
        formatActivityStatusLabel(entry.status),
        freed,
        freed > 0 ? formatBytes(freed) : "0 o",
        entry.detail ?? "",
        entry.error ?? "",
      ]
        .map((cell) => csvCell(cell))
        .join(";");
    }),
  ];
  return `\uFEFF${lines.join("\r\n")}\r\n`;
}
