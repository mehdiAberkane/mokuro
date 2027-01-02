import { anonymizePathText } from "./privacy";

export interface GameSaveArchiveRecord {
  id: string;
  timestamp: string;
  itemId: string;
  gameName: string;
  archivePath: string;
  foldersArchived: number;
  filesArchived: number;
  archiveBytes: number;
}

const STORAGE_KEY = "mokuro:game-saves-archives:v1";
const MAX_RECORDS = 200;
export const GAME_SAVES_ARCHIVES_UPDATED_EVENT = "mokuro:game-saves-archives-updated";

function notifyUpdated(): void {
  try {
    window.dispatchEvent(new CustomEvent(GAME_SAVES_ARCHIVES_UPDATED_EVENT));
  } catch {
    // Ignoré hors DOM complet
  }
}

function isValidRecord(raw: unknown): raw is GameSaveArchiveRecord {
  if (!raw || typeof raw !== "object") return false;
  const c = raw as Record<string, unknown>;
  return (
    typeof c.id === "string" &&
    typeof c.timestamp === "string" &&
    typeof c.itemId === "string" &&
    typeof c.gameName === "string" &&
    typeof c.archivePath === "string" &&
    typeof c.foldersArchived === "number" &&
    typeof c.filesArchived === "number" &&
    typeof c.archiveBytes === "number"
  );
}

export function loadGameSaveArchives(): GameSaveArchiveRecord[] {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(isValidRecord).slice(0, MAX_RECORDS);
  } catch {
    return [];
  }
}

export function appendGameSaveArchive(
  record: Omit<GameSaveArchiveRecord, "id" | "timestamp"> & {
    id?: string;
    timestamp?: string;
  },
): GameSaveArchiveRecord {
  const full: GameSaveArchiveRecord = {
    ...record,
    id: record.id ?? `gsave-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    timestamp: record.timestamp ?? new Date().toISOString(),
  };
  const next = [full, ...loadGameSaveArchives()].slice(0, MAX_RECORDS);
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  } catch {
    // Quota localStorage ou environnement restreint
  }
  notifyUpdated();
  return full;
}

export function anonymizeGameSaveArchive(record: GameSaveArchiveRecord): GameSaveArchiveRecord {
  return {
    ...record,
    archivePath: anonymizePathText(record.archivePath),
  };
}
