import { useCallback, useEffect, useMemo, useState } from "react";
import {
  isMiniWindowOpen,
  listenMiniWindow,
  toggleMiniWindow,
} from "../services/miniWindowService";

export interface MiniWindowControl {
  open: boolean;
  onToggle: () => void;
}

/** État de la mini-fenêtre, tenu à jour même quand on la ferme par son propre bouton. */
export function useMiniWindow(enabled: boolean): MiniWindowControl | undefined {
  const [open, setOpen] = useState(false);

  useEffect(() => {
    if (!enabled) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    listenMiniWindow((next) => {
      if (active) setOpen(next);
    })
      .then((fn) => {
        if (!active) {
          fn();
          return;
        }
        unlisten = fn;
        // Lu après l'abonnement : aucun changement ne peut passer entre les deux.
        return isMiniWindowOpen().then((current) => {
          if (active) setOpen(current);
        });
      })
      .catch(() => {
        // Hors contexte Tauri
      });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [enabled]);

  const onToggle = useCallback(() => {
    toggleMiniWindow()
      .then(setOpen)
      .catch(() => {
        // Hors contexte Tauri, ou fenêtre déjà en cours d'ouverture : l'événement fait foi.
      });
  }, []);

  return useMemo(() => (enabled ? { open, onToggle } : undefined), [enabled, open, onToggle]);
}
