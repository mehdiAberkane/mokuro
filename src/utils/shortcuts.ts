import type { KeyboardEvent as ReactKeyboardEvent } from "react";

export type GlobalShortcut = "search" | "palette" | "rescan";

/** macOS affiche ⌘, les autres systèmes Ctrl. */
export function isMacPlatform(): boolean {
  return typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.userAgent);
}

export function modifierLabel(): string {
  return isMacPlatform() ? "⌘" : "Ctrl";
}

/**
 * Raccourci global d'un appui : Ctrl/⌘+F recherche, Ctrl/⌘+K palette, F5 ou Ctrl/⌘+R
 * rescan (ces deux touches rechargeraient sinon le WebView et perdraient l'état).
 */
export function matchGlobalShortcut(
  event: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "altKey" | "shiftKey">,
): GlobalShortcut | null {
  if (event.altKey) return null;
  const mod = event.ctrlKey || event.metaKey;
  const key = event.key.toLowerCase();
  if (key === "f5" && !mod && !event.shiftKey) return "rescan";
  if (!mod || event.shiftKey) return null;
  if (key === "f") return "search";
  if (key === "k") return "palette";
  if (key === "r") return "rescan";
  return null;
}

/** Sélecteur de la liste d'éléments navigable au clavier (tableau ou grille). */
export const NAV_LIST_SELECTOR = "[data-nav-list]";

export function focusNavEntry(container: ParentNode | null, index: number): boolean {
  const target = container?.querySelector<HTMLElement>(`[data-nav-index="${index}"]`);
  if (!target) return false;
  target.focus();
  return true;
}

/**
 * Flèches pour passer d'un élément à l'autre (← → seulement dans une grille), Entrée ou
 * Espace pour l'ouvrir. Les boutons d'action de la ligne gardent leur propre clavier.
 */
export function handleNavEntryKeyDown(
  event: ReactKeyboardEvent<HTMLElement>,
  index: number,
  columns: number,
  onOpen: () => void,
): void {
  if (event.target !== event.currentTarget || event.altKey || event.ctrlKey || event.metaKey) {
    return;
  }
  let next: number | null = null;
  switch (event.key) {
    case "Enter":
    case " ":
      event.preventDefault();
      onOpen();
      return;
    case "ArrowDown":
      next = index + columns;
      break;
    case "ArrowUp":
      next = index - columns;
      break;
    case "ArrowRight":
      if (columns > 1) next = index + 1;
      break;
    case "ArrowLeft":
      if (columns > 1) next = index - 1;
      break;
    default:
      return;
  }
  if (next === null || next < 0) return;
  if (focusNavEntry(event.currentTarget.closest(NAV_LIST_SELECTOR), next)) {
    event.preventDefault();
  }
}

/** Minuscules sans accents, pour chercher « evolution » dans « Évolution ». */
export function foldText(text: string): string {
  return text.normalize("NFD").replace(/\p{Diacritic}/gu, "").toLowerCase();
}
