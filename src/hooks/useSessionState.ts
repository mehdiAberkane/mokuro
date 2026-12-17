import { useCallback, useSyncExternalStore, type Dispatch, type SetStateAction } from "react";

/**
 * Comme `useState`, mais la valeur vit hors du composant, en mémoire, pour la durée de la
 * session : changer d'onglet puis revenir retrouve les résultats. Une opération longue lancée
 * avant de quitter la page écrit aussi son résultat, même page démontée. Rien n'est écrit
 * sur le disque.
 */
const values = new Map<string, unknown>();
const listeners = new Map<string, Set<() => void>>();

export function useSessionState<T>(
  key: string,
  initial: T | (() => T),
): [T, Dispatch<SetStateAction<T>>] {
  const read = (): T => {
    if (!values.has(key)) {
      values.set(key, initial instanceof Function ? initial() : initial);
    }
    return values.get(key) as T;
  };

  const subscribe = useCallback(
    (listener: () => void) => {
      const set = listeners.get(key) ?? new Set();
      listeners.set(key, set.add(listener));
      return () => {
        set.delete(listener);
      };
    },
    [key],
  );
  const value = useSyncExternalStore(subscribe, read);

  const setValue = useCallback<Dispatch<SetStateAction<T>>>(
    (action) => {
      const next = action instanceof Function ? action(values.get(key) as T) : action;
      if (Object.is(next, values.get(key))) return;
      values.set(key, next);
      listeners.get(key)?.forEach((notify) => notify());
    },
    [key],
  );

  return [value, setValue];
}

/** Oublie tous les états de session (reprise après erreur d'affichage, tests). */
export function clearSessionState(): void {
  values.clear();
  listeners.forEach((set) => set.forEach((notify) => notify()));
}
