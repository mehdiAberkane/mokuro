import { useLayoutEffect, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";

/** En dessous, tout est rendu : la virtualisation n'apporterait rien. */
export const WINDOWING_THRESHOLD = 60;

interface WindowedListOptions {
  count: number;
  /** Hauteur attendue d'une ligne, en pixels (corrigée ensuite par la mesure réelle). */
  estimateSize: number;
  /** Nombre d'éléments à partir duquel fenêtrer (par défaut `WINDOWING_THRESHOLD` lignes). */
  threshold?: number;
}

interface WindowedList {
  /** À poser sur le conteneur des lignes (descendant d'un `[data-scroll-container]`). */
  listRef: (element: HTMLElement | null) => void;
  /** À poser sur chaque ligne, avec `data-index`. */
  rowRef: ((element: HTMLElement | null) => void) | undefined;
  indexes: number[];
  /** Hauteur des lignes non rendues, avant et après la fenêtre. */
  paddingTop: number;
  paddingBottom: number;
}

/**
 * Ne rend que les lignes visibles (et quelques voisines) d'une longue liste placée dans un
 * conteneur défilant marqué `data-scroll-container`, même si du contenu la précède.
 */
export function useWindowedList({
  count,
  estimateSize,
  threshold = WINDOWING_THRESHOLD,
}: WindowedListOptions): WindowedList {
  const enabled = count > threshold;
  const [listElement, setListElement] = useState<HTMLElement | null>(null);
  const [scrollMargin, setScrollMargin] = useState(0);
  const scrollElement = listElement?.closest<HTMLElement>("[data-scroll-container]") ?? null;

  const virtualizer = useVirtualizer({
    count,
    enabled,
    estimateSize: () => estimateSize,
    getScrollElement: () => scrollElement,
    initialRect: { width: 0, height: 800 },
    overscan: 8,
    scrollMargin,
  });

  // Position de la liste dans la zone défilante. Relue à chaque rendu : filtres, bandeaux et
  // cartes placés au-dessus peuvent changer de hauteur. Pas de boucle : l'état ne change que si
  // la position a bougé.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useLayoutEffect(() => {
    if (!enabled || !listElement || !scrollElement) return;
    const margin =
      listElement.getBoundingClientRect().top -
      scrollElement.getBoundingClientRect().top +
      scrollElement.scrollTop;
    setScrollMargin((prev) => (Math.abs(prev - margin) < 1 ? prev : margin));
  });

  if (!enabled) {
    return {
      listRef: setListElement,
      rowRef: undefined,
      indexes: Array.from({ length: count }, (_, index) => index),
      paddingTop: 0,
      paddingBottom: 0,
    };
  }

  const rows = virtualizer.getVirtualItems();
  const first = rows[0];
  const last = rows[rows.length - 1];
  return {
    listRef: setListElement,
    rowRef: virtualizer.measureElement,
    indexes: rows.map((row) => row.index),
    paddingTop: first ? first.start - scrollMargin : 0,
    paddingBottom: last ? virtualizer.getTotalSize() - (last.end - scrollMargin) : 0,
  };
}
