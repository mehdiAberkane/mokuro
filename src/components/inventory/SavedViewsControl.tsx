import { useState } from "react";
import { Bookmark, BookmarkPlus, Trash2 } from "lucide-react";
import {
  MAX_SAVED_VIEWS,
  MAX_VIEW_NAME_LENGTH,
  sameViewState,
  useSavedViews,
  type SavedView,
  type ViewState,
} from "../../utils/savedViews";

interface SavedViewsControlProps {
  scope: SavedView["scope"];
  current: ViewState;
  onApply: (state: ViewState) => void;
}

const controlClass =
  "h-7 rounded-md border border-zinc-800 bg-surface-950/90 px-2 text-xs text-zinc-200 focus:border-indigo-500/70 focus:outline-none";

export function SavedViewsControl({ scope, current, onApply }: SavedViewsControlProps) {
  const { views, save, remove, full } = useSavedViews(scope);
  const [naming, setNaming] = useState(false);
  const [name, setName] = useState("");
  const active = views.find((view) => sameViewState(view.state, current));

  const submit = () => {
    if (save(name, current)) {
      setNaming(false);
      setName("");
    }
  };

  if (naming) {
    return (
      <form
        className="flex items-center gap-1.5"
        onSubmit={(event) => {
          event.preventDefault();
          submit();
        }}
      >
        <input
          autoFocus
          aria-label="Nom de la vue"
          placeholder="Ex. : gros jeux dormants"
          maxLength={MAX_VIEW_NAME_LENGTH}
          value={name}
          onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.stopPropagation();
              setNaming(false);
            }
          }}
          className={`${controlClass} w-48`}
        />
        <button
          type="submit"
          disabled={!name.trim()}
          className="h-7 rounded-md bg-indigo-600 px-2.5 text-xs font-medium text-white disabled:opacity-50 cursor-pointer"
        >
          Enregistrer
        </button>
        <button
          type="button"
          onClick={() => setNaming(false)}
          className="h-7 rounded-md px-2 text-xs text-zinc-400 hover:text-zinc-200 cursor-pointer"
        >
          Annuler
        </button>
      </form>
    );
  }

  return (
    <div className="flex items-center gap-1.5">
      <Bookmark className="h-3.5 w-3.5 text-indigo-400" aria-hidden="true" />
      <select
        aria-label="Vue enregistrée"
        value={active?.id ?? ""}
        disabled={views.length === 0}
        onChange={(e) => {
          const view = views.find((v) => v.id === e.target.value);
          if (view) onApply(view.state);
        }}
        className={`${controlClass} max-w-48 cursor-pointer disabled:cursor-default disabled:text-zinc-500`}
      >
        <option value="">{views.length === 0 ? "Aucune vue enregistrée" : "Vues enregistrées…"}</option>
        {views.map((view) => (
          <option key={view.id} value={view.id}>
            {view.name}
          </option>
        ))}
      </select>
      {active ? (
        <button
          type="button"
          onClick={() => remove(active.id)}
          aria-label={`Supprimer la vue ${active.name}`}
          title="Supprimer cette vue"
          className="rounded-md p-1 text-zinc-500 hover:bg-rose-500/15 hover:text-rose-300 cursor-pointer"
        >
          <Trash2 className="h-3.5 w-3.5" />
        </button>
      ) : (
        <button
          type="button"
          onClick={() => {
            setName("");
            setNaming(true);
          }}
          disabled={full}
          title={
            full
              ? `${MAX_SAVED_VIEWS} vues au plus : supprimez-en une`
              : "Mémoriser les filtres, le tri et la recherche affichés"
          }
          className="inline-flex items-center gap-1 rounded-md px-1.5 py-1 text-zinc-400 hover:bg-surface-800 hover:text-zinc-100 disabled:opacity-50 cursor-pointer"
        >
          <BookmarkPlus className="h-3.5 w-3.5" />
          Enregistrer la vue
        </button>
      )}
    </div>
  );
}
