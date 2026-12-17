import { useSyncExternalStore } from "react";

// Mêmes seuils que les classes `sm:grid-cols-2 lg:grid-cols-3` de Tailwind.
const TWO_COLUMNS = "(min-width: 40rem)";
const THREE_COLUMNS = "(min-width: 64rem)";

function subscribe(onChange: () => void): () => void {
  const queries = [TWO_COLUMNS, THREE_COLUMNS].map((query) => window.matchMedia?.(query));
  queries.forEach((query) => query?.addEventListener("change", onChange));
  return () => queries.forEach((query) => query?.removeEventListener("change", onChange));
}

function readColumns(): number {
  if (window.matchMedia?.(THREE_COLUMNS).matches) return 3;
  return window.matchMedia?.(TWO_COLUMNS).matches ? 2 : 1;
}

/** Nombre de colonnes de la grille d'inventaire à la largeur actuelle de la fenêtre. */
export function useGridColumns(): number {
  return useSyncExternalStore(subscribe, readColumns);
}
