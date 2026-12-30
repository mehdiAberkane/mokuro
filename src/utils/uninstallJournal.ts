import type { ItemSource } from "../types/inventory";
import { csvCell } from "./exportFiles";
import { formatBytes, formatSourceLabel } from "./format";
import { anonymizePathText } from "./privacy";

export type UninstallOutcome = "done" | "failed" | "cancelled";

export interface UninstallJournalEntry {
  id: string;
  timestamp: string;
  itemId: string;
  itemName: string;
  publisher: string | null;
  source: ItemSource;
  command: string;
  status: UninstallOutcome;
  estimatedFreedBytes: number;
  error?: string | null;
  origin: "batch" | "single";
}

const STORAGE_KEY = "mokuro:uninstall-journal:v1";
const MAX_ENTRIES = 500;
export const UNINSTALL_JOURNAL_UPDATED_EVENT = "mokuro:uninstall-journal-updated";

function notifyJournalUpdated(): void {
  try {
    window.dispatchEvent(new CustomEvent(UNINSTALL_JOURNAL_UPDATED_EVENT));
  } catch {
    // Ignoré hors DOM complet
  }
}

function isValidEntry(raw: unknown): raw is UninstallJournalEntry {
  if (!raw || typeof raw !== "object") return false;
  const candidate = raw as Record<string, unknown>;
  return (
    typeof candidate.id === "string" &&
    typeof candidate.timestamp === "string" &&
    typeof candidate.itemId === "string" &&
    typeof candidate.itemName === "string" &&
    typeof candidate.source === "string" &&
    typeof candidate.command === "string" &&
    (candidate.status === "done" ||
      candidate.status === "failed" ||
      candidate.status === "cancelled") &&
    typeof candidate.estimatedFreedBytes === "number" &&
    (candidate.origin === "batch" || candidate.origin === "single")
  );
}

export function loadUninstallJournal(): UninstallJournalEntry[] {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(isValidEntry).slice(0, MAX_ENTRIES);
  } catch {
    return [];
  }
}

export function saveUninstallJournal(entries: readonly UninstallJournalEntry[]): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(entries.slice(0, MAX_ENTRIES)));
  } catch {
    // Quota localStorage ou environnement restreint : on n'interrompt pas l'application.
  }
}

export function appendUninstallJournalEntry(
  entry: Omit<UninstallJournalEntry, "id" | "timestamp"> & {
    id?: string;
    timestamp?: string;
  },
): UninstallJournalEntry[] {
  const full: UninstallJournalEntry = {
    ...entry,
    id: entry.id ?? `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    timestamp: entry.timestamp ?? new Date().toISOString(),
  };
  const next = [full, ...loadUninstallJournal()].slice(0, MAX_ENTRIES);
  saveUninstallJournal(next);
  notifyJournalUpdated();
  return next;
}

export function clearUninstallJournal(): void {
  try {
    window.localStorage.removeItem(STORAGE_KEY);
    notifyJournalUpdated();
  } catch {
    // Ignoré
  }
}

export function anonymizeJournalEntry(entry: UninstallJournalEntry): UninstallJournalEntry {
  return {
    ...entry,
    itemId: anonymizePathText(entry.itemId),
    command: anonymizePathText(entry.command),
    error: entry.error ? anonymizePathText(entry.error) : entry.error,
  };
}

export function formatOutcomeLabel(status: UninstallOutcome): string {
  switch (status) {
    case "done":
      return "Terminé";
    case "failed":
      return "Échec";
    case "cancelled":
      return "Annulé";
  }
}

/** Exporte le journal en JSON toujours anonymisé (MOK-33 / MOK-39). */
export function journalToAnonymizedJson(entries: readonly UninstallJournalEntry[]): string {
  return JSON.stringify(
    {
      exportedAt: new Date().toISOString(),
      anonymized: true,
      entries: entries.map(anonymizeJournalEntry),
    },
    null,
    2,
  );
}

/** Exporte le journal en CSV (point-virgule + BOM UTF-8), toujours anonymisé. */
export function journalToAnonymizedCsv(entries: readonly UninstallJournalEntry[]): string {
  const headers = [
    "Date",
    "Élément",
    "Éditeur",
    "Source",
    "Origine",
    "Statut",
    "Espace estimé (octets)",
    "Espace estimé",
    "Commande (anonymisée)",
    "Erreur",
  ];
  const lines = [
    headers.map((h) => csvCell(h)).join(";"),
    ...entries.map((raw) => {
      const entry = anonymizeJournalEntry(raw);
      return [
        entry.timestamp,
        entry.itemName,
        entry.publisher ?? "",
        formatSourceLabel(entry.source),
        entry.origin === "batch" ? "File en lot" : "Unitaire",
        formatOutcomeLabel(entry.status),
        entry.estimatedFreedBytes,
        entry.estimatedFreedBytes > 0 ? formatBytes(entry.estimatedFreedBytes) : "0 o",
        entry.command,
        entry.error ?? "",
      ]
        .map((cell) => csvCell(cell))
        .join(";");
    }),
  ];
  return `\uFEFF${lines.join("\r\n")}\r\n`;
}
