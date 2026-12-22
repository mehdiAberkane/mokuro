/**
 * Résultats du tiroir de détail (empreinte disque, signature), gardés pour la session.
 * Ils valent pour un scan donné : un nouveau scan vide le cache. Un échec n'est pas retenu.
 */
let currentScanId: number | null = null;
const results = new Map<string, Promise<unknown>>();

export function loadItemDetail<T>(
  kind: "footprint" | "signature" | "saves",
  scanId: number | null,
  itemId: string,
  load: (itemId: string) => Promise<T>,
): Promise<T> {
  if (scanId === null) return load(itemId);
  if (scanId !== currentScanId) {
    results.clear();
    currentScanId = scanId;
  }
  const key = `${kind}:${itemId}`;
  const known = results.get(key);
  if (known) return known as Promise<T>;

  const request = load(itemId);
  results.set(key, request);
  request.catch(() => {
    if (results.get(key) === request) results.delete(key);
  });
  return request;
}

/** Remplace un résultat gardé (par exemple après une vérification en ligne demandée). */
export function storeItemDetail<T>(
  kind: "footprint" | "signature" | "saves",
  scanId: number | null,
  itemId: string,
  value: T,
): void {
  if (scanId === null || scanId !== currentScanId) return;
  results.set(`${kind}:${itemId}`, Promise.resolve(value));
}

/** Oublie un résultat dont le calcul vient d'être annulé : il sera refait à la prochaine demande. */
export function forgetItemDetail(
  kind: "footprint" | "signature" | "saves",
  itemId: string,
): void {
  results.delete(`${kind}:${itemId}`);
}
