import { StickyNote } from "lucide-react";
import { useItemAnnotations } from "../../utils/itemAnnotations";

const MAX_SHOWN = 2;

/** Étiquettes personnelles d'un élément (les deux premières) et repère de note. */
export function ItemTagBadges({ itemId }: { itemId: string }) {
  const annotation = useItemAnnotations()[itemId];
  if (!annotation) return null;
  const shown = annotation.tags.slice(0, MAX_SHOWN);
  const hidden = annotation.tags.length - shown.length;
  return (
    <>
      {shown.map((tag) => (
        <span
          key={tag}
          className="shrink-0 truncate rounded-full border border-violet-500/40 bg-violet-500/12 px-1.5 py-px text-[10px] font-medium text-violet-200 max-w-28"
          title={tag}
        >
          {tag}
        </span>
      ))}
      {hidden > 0 ? (
        <span className="shrink-0 text-[10px] text-violet-300" title={annotation.tags.join(", ")}>
          +{hidden}
        </span>
      ) : null}
      {annotation.note.trim() ? (
        <StickyNote
          className="h-3 w-3 shrink-0 text-violet-300"
          aria-label="Note personnelle"
          role="img"
        >
          <title>{annotation.note}</title>
        </StickyNote>
      ) : null}
    </>
  );
}
