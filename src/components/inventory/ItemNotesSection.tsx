import { useEffect, useRef, useState } from "react";
import { Plus, StickyNote } from "lucide-react";
import {
  MAX_NOTE_LENGTH,
  MAX_TAGS_PER_ITEM,
  MAX_TAG_LENGTH,
  SUGGESTED_TAGS,
  hasTag,
  sameTag,
  setItemNote,
  useItemAnnotation,
} from "../../utils/itemAnnotations";

interface ItemNotesSectionProps {
  itemId: string;
}

/** Note libre et étiquettes personnelles, gardées sur la machine et reprises dans le pack. */
export function ItemNotesSection({ itemId }: ItemNotesSectionProps) {
  const { annotation, toggleTag } = useItemAnnotation(itemId);
  const savedNote = annotation?.note ?? "";
  const [draft, setDraft] = useState(savedNote);
  const [newTag, setNewTag] = useState("");
  const draftRef = useRef({ itemId, draft, savedNote });
  draftRef.current = { itemId, draft, savedNote };

  // Une note en cours de frappe est enregistrée quand on change d'élément ou ferme le tiroir.
  useEffect(() => {
    setDraft(savedNote);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- seulement au changement d'élément
  }, [itemId]);
  useEffect(
    () => () => {
      const pending = draftRef.current;
      if (pending.draft !== pending.savedNote) setItemNote(pending.itemId, pending.draft);
    },
    [itemId],
  );

  const tags = annotation?.tags ?? [];
  const customTags = tags.filter((tag) => !SUGGESTED_TAGS.some((s) => sameTag(s, tag)));
  const full = tags.length >= MAX_TAGS_PER_ITEM;

  const chip = (tag: string) => {
    const active = hasTag(annotation, tag);
    return (
      <button
        key={tag}
        type="button"
        aria-pressed={active}
        disabled={!active && full}
        onClick={() => toggleTag(tag)}
        className={`rounded-full border px-2.5 py-1 text-xs transition-colors cursor-pointer disabled:cursor-default disabled:opacity-50 ${
          active
            ? "border-violet-500/60 bg-violet-500/20 text-violet-100"
            : "border-zinc-700 text-zinc-400 hover:border-zinc-500 hover:text-zinc-200"
        }`}
      >
        {tag}
      </button>
    );
  };

  return (
    <section className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-4 space-y-3">
      <span className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-zinc-400">
        <StickyNote className="h-3.5 w-3.5 text-violet-400" />
        Notes &amp; étiquettes
      </span>

      <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label="Étiquettes">
        {SUGGESTED_TAGS.map(chip)}
        {customTags.map(chip)}
        <form
          className="inline-flex items-center"
          onSubmit={(event) => {
            event.preventDefault();
            if (newTag.trim() && !full) {
              if (!hasTag(annotation, newTag.trim())) toggleTag(newTag);
              setNewTag("");
            }
          }}
        >
          <input
            aria-label="Nouvelle étiquette"
            placeholder="Autre étiquette"
            maxLength={MAX_TAG_LENGTH}
            disabled={full}
            value={newTag}
            onChange={(e) => setNewTag(e.target.value)}
            className="h-7 w-32 rounded-l-full border border-zinc-700 bg-surface-900 px-2.5 text-xs text-zinc-200 placeholder:text-zinc-600 focus:border-violet-500/70 focus:outline-none disabled:opacity-50"
          />
          <button
            type="submit"
            aria-label="Ajouter l'étiquette"
            disabled={full || !newTag.trim()}
            className="h-7 rounded-r-full border border-l-0 border-zinc-700 px-2 text-zinc-400 hover:text-zinc-100 disabled:opacity-50 cursor-pointer disabled:cursor-default"
          >
            <Plus className="h-3.5 w-3.5" />
          </button>
        </form>
      </div>

      <textarea
        aria-label="Note personnelle"
        placeholder="Clé de licence rangée où ? Pourquoi le garder ? Réglages à refaire…"
        maxLength={MAX_NOTE_LENGTH}
        rows={3}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={() => {
          if (draft !== savedNote) setItemNote(itemId, draft);
        }}
        className="w-full resize-y rounded-lg border border-zinc-800 bg-surface-900/70 px-3 py-2 text-sm text-zinc-200 placeholder:text-zinc-600 focus:border-violet-500/70 focus:outline-none"
      />
      <p className="text-[11px] text-zinc-500">
        Gardées sur ce PC, jamais dans un scan. Reprises dans le pack de réinstallation Mokuro.
      </p>
    </section>
  );
}
