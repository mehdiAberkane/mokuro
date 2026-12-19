/**
 * Petite valeur gardée dans le stockage local du WebView, partagée entre composants.
 * La lecture passe par `parse`, qui écarte toute donnée abîmée ou d'une autre version.
 */
export interface LocalStore<T> {
  get: () => T;
  set: (next: T) => void;
  subscribe: (listener: () => void) => () => void;
  /** Oublie le cache en mémoire et relira le stockage (tests). */
  reset: () => void;
}

export function createLocalStore<T>(key: string, parse: (raw: unknown) => T): LocalStore<T> {
  let cache: { value: T } | null = null;
  const listeners = new Set<() => void>();
  const notify = () => listeners.forEach((listener) => listener());

  const read = (): T => {
    try {
      const stored = localStorage.getItem(key);
      return parse(stored === null ? undefined : JSON.parse(stored));
    } catch {
      return parse(undefined);
    }
  };

  return {
    get: () => {
      cache ??= { value: read() };
      return cache.value;
    },
    set: (next) => {
      cache = { value: next };
      try {
        localStorage.setItem(key, JSON.stringify(next));
      } catch {
        // Stockage plein ou refusé : la valeur reste disponible jusqu'à la fermeture.
      }
      notify();
    },
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    reset: () => {
      cache = null;
      notify();
    },
  };
}
