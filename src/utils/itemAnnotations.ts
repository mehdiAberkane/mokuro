import { useCallback, useSyncExternalStore } from "react";
import { createLocalStore } from "./localStore";

/** Note et étiquettes personnelles d'un élément, gardées sur la machine. */
export interface ItemAnnotation {
  note: string;
  tags: string[];
}

export type ItemAnnotations = Record<string, ItemAnnotation>;

export const ITEM_ANNOTATIONS_STORAGE_SLOT = "mokuro.itemAnnotations.v1";
export const SUGGESTED_TAGS = ["À garder", "Licence payée", "À réinstaller"] as const;
export const KEEP_TAG = SUGGESTED_TAGS[0];
export const MAX_NOTE_LENGTH = 1000;
export const MAX_TAG_LENGTH = 30;
export const MAX_TAGS_PER_ITEM = 8;
const MAX_ANNOTATED_ITEMS = 5000;
const MAX_ID_LENGTH = 512;

/** Étiquette propre : espaces réduits, longueur bornée ; `null` si vide. */
export function cleanTag(raw: string): string | null {
  const tag = raw.replace(/\s+/g, " ").trim().slice(0, MAX_TAG_LENGTH);
  return tag || null;
}

export function sameTag(a: string, b: string): boolean {
  return a.toLocaleLowerCase("fr") === b.toLocaleLowerCase("fr");
}

export function normalizeAnnotation(raw: unknown): ItemAnnotation | null {
  if (!raw || typeof raw !== "object") return null;
  const value = raw as Record<string, unknown>;
  const note = typeof value.note === "string" ? value.note.slice(0, MAX_NOTE_LENGTH) : "";
  const tags: string[] = [];
  for (const entry of Array.isArray(value.tags) ? value.tags : []) {
    const tag = typeof entry === "string" ? cleanTag(entry) : null;
    if (tag && !tags.some((t) => sameTag(t, tag)) && tags.length < MAX_TAGS_PER_ITEM) tags.push(tag);
  }
  return note.trim() || tags.length ? { note, tags } : null;
}

export function parseAnnotations(raw: unknown): ItemAnnotations {
  const result: ItemAnnotations = {};
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return result;
  let count = 0;
  for (const [id, value] of Object.entries(raw)) {
    if (count >= MAX_ANNOTATED_ITEMS || !id || id.length > MAX_ID_LENGTH) continue;
    const annotation = normalizeAnnotation(value);
    if (annotation) {
      result[id] = annotation;
      count += 1;
    }
  }
  return result;
}

const store = createLocalStore(ITEM_ANNOTATIONS_STORAGE_SLOT, parseAnnotations);

/** Oublie le cache en mémoire (tests). */
export const resetItemAnnotationsCache = store.reset;

function update(itemId: string, change: (current: ItemAnnotation) => ItemAnnotation): void {
  const all = store.get();
  const next = normalizeAnnotation(change(all[itemId] ?? { note: "", tags: [] }));
  const { [itemId]: _previous, ...rest } = all;
  store.set(next ? { ...rest, [itemId]: next } : rest);
}

export function setItemNote(itemId: string, note: string): void {
  update(itemId, (current) => ({ ...current, note }));
}

export function toggleItemTag(itemId: string, rawTag: string): void {
  const tag = cleanTag(rawTag);
  if (!tag) return;
  update(itemId, (current) => ({
    ...current,
    tags: current.tags.some((t) => sameTag(t, tag))
      ? current.tags.filter((t) => !sameTag(t, tag))
      : [...current.tags, tag],
  }));
}

export function hasTag(annotation: ItemAnnotation | undefined, tag: string): boolean {
  return annotation?.tags.some((t) => sameTag(t, tag)) ?? false;
}

/** Toutes les notes et étiquettes, par identifiant d'élément. */
export function useItemAnnotations(): ItemAnnotations {
  return useSyncExternalStore(store.subscribe, store.get);
}

export function useItemAnnotation(itemId: string | null | undefined) {
  const all = useItemAnnotations();
  const annotation = itemId ? all[itemId] : undefined;
  const setNote = useCallback((note: string) => itemId && setItemNote(itemId, note), [itemId]);
  const toggleTag = useCallback((tag: string) => itemId && toggleItemTag(itemId, tag), [itemId]);
  return { annotation, setNote, toggleTag };
}
