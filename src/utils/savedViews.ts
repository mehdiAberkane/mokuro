import { useCallback, useSyncExternalStore } from "react";
import type { ItemKind } from "../types/inventory";
import type {
  ActivityFilter,
  SizeBucket,
  SortDirection,
  SortField,
  StartupFilter,
} from "./inventoryFilter";

/** Combinaison filtres + tri + recherche d'une liste d'inventaire. */
export interface ViewState {
  kind: "all" | ItemKind;
  source: string;
  drive: string;
  publisher: string;
  sizeBucket: SizeBucket;
  activity: ActivityFilter;
  startup: StartupFilter;
  sortField: SortField;
  sortDirection: SortDirection;
  searchQuery: string;
}

export interface SavedView {
  id: string;
  name: string;
  /** Liste concernée : `all` (tableau de bord), `program` ou `game`. */
  scope: "all" | ItemKind;
  state: ViewState;
}

export const SAVED_VIEWS_STORAGE_KEY = "mokuro.savedViews.v1";
export const MAX_SAVED_VIEWS = 30;
export const MAX_VIEW_NAME_LENGTH = 60;
const MAX_TEXT_LENGTH = 200;

const KINDS = ["all", "program", "game"] as const;
const SIZE_BUCKETS = ["all", "gt_10gb", "1gb_10gb", "100mb_1gb", "lt_100mb", "unknown"] as const;
const ACTIVITIES = ["all", "recent_30d", "dormant_90d", "never_detected", "obsolete_2y"] as const;
const STARTUPS = ["all", "active", "disabled", "any"] as const;
const SORT_FIELDS = ["name", "size", "installDate", "lastUsed", "publisher"] as const;
const SORT_DIRECTIONS = ["asc", "desc"] as const;

function oneOf<T extends string>(allowed: readonly T[], value: unknown): T | null {
  return typeof value === "string" && (allowed as readonly string[]).includes(value)
    ? (value as T)
    : null;
}

function text(value: unknown): string | null {
  return typeof value === "string" && value.length <= MAX_TEXT_LENGTH ? value : null;
}

/** Relit une vue enregistrée ; une entrée abîmée ou d'une autre version est écartée. */
export function parseSavedView(raw: unknown): SavedView | null {
  if (!raw || typeof raw !== "object") return null;
  const v = raw as Record<string, unknown>;
  const s = (v.state ?? {}) as Record<string, unknown>;
  const name = typeof v.name === "string" ? v.name.trim().slice(0, MAX_VIEW_NAME_LENGTH) : "";
  const state = {
    kind: oneOf(KINDS, s.kind),
    source: text(s.source),
    drive: text(s.drive),
    publisher: text(s.publisher),
    sizeBucket: oneOf(SIZE_BUCKETS, s.sizeBucket),
    activity: oneOf(ACTIVITIES, s.activity),
    startup: oneOf(STARTUPS, s.startup),
    sortField: oneOf(SORT_FIELDS, s.sortField),
    sortDirection: oneOf(SORT_DIRECTIONS, s.sortDirection),
    searchQuery: text(s.searchQuery),
  };
  const scope = oneOf(KINDS, v.scope);
  if (typeof v.id !== "string" || !name || !scope || Object.values(state).some((x) => x === null)) {
    return null;
  }
  return { id: v.id, name, scope, state: state as ViewState };
}

function readStorage(): SavedView[] {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(SAVED_VIEWS_STORAGE_KEY) ?? "[]");
    if (!Array.isArray(parsed)) return [];
    return parsed
      .map(parseSavedView)
      .filter((view): view is SavedView => view !== null)
      .slice(0, MAX_SAVED_VIEWS);
  } catch {
    return [];
  }
}

let cache: SavedView[] | null = null;
const listeners = new Set<() => void>();

function allViews(): SavedView[] {
  cache ??= readStorage();
  return cache;
}

function writeViews(next: SavedView[]): void {
  cache = next;
  try {
    localStorage.setItem(SAVED_VIEWS_STORAGE_KEY, JSON.stringify(next));
  } catch {
    // Stockage plein ou refusé : la vue reste disponible jusqu'à la fermeture.
  }
  listeners.forEach((notify) => notify());
}

/** Oublie le cache en mémoire (tests). */
export function resetSavedViewsCache(): void {
  cache = null;
  listeners.forEach((notify) => notify());
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function sameViewState(a: ViewState, b: ViewState): boolean {
  return (Object.keys(a) as Array<keyof ViewState>).every((key) =>
    key === "searchQuery" ? a[key].trim() === b[key].trim() : a[key] === b[key],
  );
}

/**
 * Vues enregistrées d'une liste, gardées dans le stockage local du WebView. Enregistrer sous
 * un nom déjà pris remplace la vue de ce nom.
 */
export function useSavedViews(scope: SavedView["scope"]) {
  const views = useSyncExternalStore(subscribe, allViews);
  const scoped = views.filter((view) => view.scope === scope);

  const save = useCallback(
    (rawName: string, state: ViewState): SavedView | null => {
      const name = rawName.trim().slice(0, MAX_VIEW_NAME_LENGTH);
      if (!name) return null;
      const current = allViews();
      const existing = current.find(
        (v) => v.scope === scope && v.name.toLocaleLowerCase() === name.toLocaleLowerCase(),
      );
      const view: SavedView = {
        id: existing?.id ?? `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`,
        name,
        scope,
        state: { ...state, searchQuery: state.searchQuery.trim() },
      };
      if (!existing && current.length >= MAX_SAVED_VIEWS) return null;
      writeViews(existing ? current.map((v) => (v.id === existing.id ? view : v)) : [...current, view]);
      return view;
    },
    [scope],
  );

  const remove = useCallback((id: string) => {
    writeViews(allViews().filter((view) => view.id !== id));
  }, []);

  return { views: scoped, save, remove, full: views.length >= MAX_SAVED_VIEWS };
}
