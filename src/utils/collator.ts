const FR_COLLATOR = new Intl.Collator("fr", { sensitivity: "base" });

/**
 * Comparaison alphabétique française, sans tenir compte de la casse ni des accents.
 * Un seul `Intl.Collator` partagé : bien moins coûteux que `localeCompare(b, "fr", …)`,
 * qui résout la locale à chaque comparaison.
 */
export const compareText = (a: string, b: string): number => FR_COLLATOR.compare(a, b);
