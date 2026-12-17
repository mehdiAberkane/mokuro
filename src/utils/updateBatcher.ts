export interface UpdateBatcher<T> {
  push: (updates: readonly T[]) => void;
  /** Applique tout de suite ce qui est en attente. */
  flush: () => void;
  /** Abandonne ce qui est en attente (démontage). */
  cancel: () => void;
}

/**
 * Regroupe des mises à jour par élément : au plus un appel à `apply` par intervalle,
 * la dernière valeur reçue pour un id l'emporte.
 */
export function createUpdateBatcher<T extends { id: string }>(
  apply: (updatesById: Map<string, T>) => void,
  intervalMs = 250,
): UpdateBatcher<T> {
  let pending = new Map<string, T>();
  let timer: ReturnType<typeof setTimeout> | null = null;

  const clearTimer = () => {
    if (timer !== null) clearTimeout(timer);
    timer = null;
  };
  const flush = () => {
    clearTimer();
    if (pending.size === 0) return;
    const updates = pending;
    pending = new Map();
    apply(updates);
  };

  return {
    push(updates) {
      for (const update of updates) pending.set(update.id, update);
      if (pending.size > 0 && timer === null) timer = setTimeout(flush, intervalMs);
    },
    flush,
    cancel() {
      clearTimer();
      pending = new Map();
    },
  };
}
