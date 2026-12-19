import { useEffect, useId, useMemo, useRef, useState } from "react";
import type { LucideIcon } from "lucide-react";
import { Search } from "lucide-react";
import { foldText } from "../../utils/shortcuts";

export interface PaletteCommand {
  id: string;
  label: string;
  group: string;
  icon?: LucideIcon;
  /** Raccourci affiché à droite, à titre indicatif. */
  shortcut?: string;
  /** Mots en plus du libellé pour la recherche. */
  keywords?: string;
  run: () => void;
}

interface CommandPaletteProps {
  open: boolean;
  onClose: () => void;
  commands: PaletteCommand[];
  /** Éléments de l'inventaire proposés selon le texte tapé. */
  searchEntries?: (query: string) => PaletteCommand[];
}

const MAX_RESULTS = 50;

export function CommandPalette({ open, onClose, commands, searchEntries }: CommandPaletteProps) {
  if (!open) return null;
  return <PaletteDialog onClose={onClose} commands={commands} searchEntries={searchEntries} />;
}

function PaletteDialog({ onClose, commands, searchEntries }: Omit<CommandPaletteProps, "open">) {
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const listId = useId();

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    inputRef.current?.focus();
    return () => previous?.focus?.();
  }, []);

  const results = useMemo(() => {
    const folded = foldText(query.trim());
    const matching = folded
      ? commands.filter((c) => foldText(`${c.label} ${c.keywords ?? ""}`).includes(folded))
      : commands;
    const entries = folded && searchEntries ? searchEntries(query.trim()) : [];
    return [...matching, ...entries].slice(0, MAX_RESULTS);
  }, [commands, query, searchEntries]);

  const safeIndex = Math.min(activeIndex, Math.max(results.length - 1, 0));
  const active = results[safeIndex];

  useEffect(() => {
    listRef.current
      ?.querySelector(`[data-palette-index="${safeIndex}"]`)
      ?.scrollIntoView?.({ block: "nearest" });
  }, [safeIndex]);

  const runCommand = (command: PaletteCommand) => {
    onClose();
    command.run();
  };

  const handleKeyDown = (event: React.KeyboardEvent) => {
    switch (event.key) {
      case "ArrowDown":
        event.preventDefault();
        setActiveIndex(results.length ? (safeIndex + 1) % results.length : 0);
        break;
      case "ArrowUp":
        event.preventDefault();
        setActiveIndex(results.length ? (safeIndex - 1 + results.length) % results.length : 0);
        break;
      case "Enter":
        event.preventDefault();
        if (active) runCommand(active);
        break;
      case "Escape":
        // Ne ferme pas aussi le tiroir ouvert derrière la palette.
        event.preventDefault();
        event.stopPropagation();
        onClose();
        break;
    }
  };

  return (
    <div
      className="fixed inset-0 z-[60] flex items-start justify-center bg-black/55 px-4 pt-[12vh] backdrop-blur-sm"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Palette de commandes"
        onKeyDown={handleKeyDown}
        className="w-full max-w-xl overflow-hidden rounded-xl border border-zinc-700/80 bg-surface-900 shadow-2xl"
      >
        <div className="flex items-center gap-2.5 border-b border-zinc-800 px-4">
          <Search className="h-4 w-4 shrink-0 text-zinc-500" aria-hidden="true" />
          <input
            ref={inputRef}
            type="text"
            role="combobox"
            aria-expanded="true"
            aria-controls={listId}
            aria-activedescendant={active ? `${listId}-${safeIndex}` : undefined}
            aria-autocomplete="list"
            aria-label="Commande ou élément"
            placeholder="Aller à une page, lancer une action, ouvrir un élément…"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActiveIndex(0);
            }}
            className="h-12 w-full bg-transparent text-sm text-zinc-100 placeholder:text-zinc-500 focus:outline-none"
          />
        </div>

        <ul ref={listRef} id={listId} role="listbox" className="max-h-80 overflow-y-auto p-1.5">
          {results.length === 0 ? (
            <li className="px-3 py-6 text-center text-sm text-zinc-500">Aucun résultat</li>
          ) : (
            results.map((command, index) => {
              const Icon = command.icon;
              const showGroup = index === 0 || results[index - 1].group !== command.group;
              return (
                <li key={command.id} role="presentation">
                  {showGroup ? (
                    <div className="px-3 pb-1 pt-2 text-[10px] font-semibold uppercase tracking-wider text-zinc-500">
                      {command.group}
                    </div>
                  ) : null}
                  <div
                    id={`${listId}-${index}`}
                    role="option"
                    aria-selected={index === safeIndex}
                    data-palette-index={index}
                    onMouseMove={() => index !== safeIndex && setActiveIndex(index)}
                    onClick={() => runCommand(command)}
                    className={`flex cursor-pointer items-center gap-2.5 rounded-lg px-3 py-2 text-sm ${
                      index === safeIndex ? "bg-indigo-500/20 text-white" : "text-zinc-300"
                    }`}
                  >
                    {Icon ? <Icon className="h-4 w-4 shrink-0 text-zinc-400" /> : null}
                    <span className="min-w-0 flex-1 truncate">{command.label}</span>
                    {command.shortcut ? (
                      <kbd className="rounded border border-zinc-700 bg-surface-950 px-1.5 py-0.5 font-mono text-[10px] text-zinc-400">
                        {command.shortcut}
                      </kbd>
                    ) : null}
                  </div>
                </li>
              );
            })
          )}
        </ul>

        <div className="flex gap-4 border-t border-zinc-800 px-4 py-2 text-[11px] text-zinc-500">
          <span>↑ ↓ choisir</span>
          <span>Entrée valider</span>
          <span>Échap fermer</span>
        </div>
      </div>
    </div>
  );
}
