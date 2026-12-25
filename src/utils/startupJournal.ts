import type { StartupEntryKind } from "../types/inventory";
import { anonymizePathText } from "./privacy";

export interface StartupJournalEntry {
  id: string;
  timestamp: string;
  entryName: string;
  source: StartupEntryKind;
  previousEnabled: boolean;
  newEnabled: boolean;
  command: string;
}

const STORAGE_KEY = "mokuro:startup-journal:v1";
const MAX_ENTRIES = 200;

function isValidEntry(raw: unknown): raw is StartupJournalEntry {
  if (!raw || typeof raw !== "object") return false;
  const c = raw as Record<string, unknown>;
  return (
    typeof c.id === "string" &&
    typeof c.timestamp === "string" &&
    typeof c.entryName === "string" &&
    typeof c.source === "string" &&
    typeof c.previousEnabled === "boolean" &&
    typeof c.newEnabled === "boolean" &&
    typeof c.command === "string"
  );
}

export function loadStartupJournal(): StartupJournalEntry[] {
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

export function saveStartupJournal(entries: readonly StartupJournalEntry[]): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(entries.slice(0, MAX_ENTRIES)));
  } catch {
    // Quota localStorage ou environnement restreint : ignoré silencieusement.
  }
}

export function appendStartupJournalEntry(
  entry: Omit<StartupJournalEntry, "id" | "timestamp"> & {
    id?: string;
    timestamp?: string;
  },
): StartupJournalEntry[] {
  const full: StartupJournalEntry = {
    ...entry,
    id: entry.id ?? `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    timestamp: entry.timestamp ?? new Date().toISOString(),
  };
  const next = [full, ...loadStartupJournal()].slice(0, MAX_ENTRIES);
  saveStartupJournal(next);
  return next;
}

export function clearStartupJournal(): void {
  try {
    window.localStorage.removeItem(STORAGE_KEY);
  } catch {
    // Ignoré
  }
}

export function anonymizeStartupJournalEntry(entry: StartupJournalEntry): StartupJournalEntry {
  return {
    ...entry,
    command: anonymizePathText(entry.command),
  };
}
