import { useMemo, useState } from "react";
import type { InstalledItem } from "../types/inventory";
import { sortItems, type SortDirection, type SortField } from "../utils/inventoryFilter";

interface FrozenOrder {
  sortField: SortField;
  sortDirection: SortDirection;
  rankById: Map<string, number>;
}

/**
 * Trie les éléments. Tant que `frozen` est vrai, garde l'ordre obtenu au début du gel pour que
 * les lignes ne bougent pas sous la souris quand les tailles arrivent. L'ordre est recalculé
 * si l'utilisateur change de tri ou si un nouvel élément apparaît.
 */
export function useStableOrder(
  items: InstalledItem[],
  sortField: SortField,
  sortDirection: SortDirection,
  frozen: boolean,
): InstalledItem[] {
  const [order, setOrder] = useState<FrozenOrder | null>(null);

  const orderApplies =
    frozen &&
    order !== null &&
    order.sortField === sortField &&
    order.sortDirection === sortDirection &&
    items.every((item) => order.rankById.has(item.id));

  const sorted = useMemo(() => {
    if (!orderApplies || !order) return sortItems(items, sortField, sortDirection);
    const rank = (item: InstalledItem) => order.rankById.get(item.id) ?? 0;
    return [...items].sort((a, b) => rank(a) - rank(b));
  }, [items, sortField, sortDirection, orderApplies, order]);

  // Ajustement d'état pendant le rendu (modèle recommandé par React plutôt qu'un effet).
  if (frozen && !orderApplies) {
    setOrder({
      sortField,
      sortDirection,
      rankById: new Map(sorted.map((item, index) => [item.id, index])),
    });
  } else if (!frozen && order) {
    setOrder(null);
  }

  return sorted;
}
