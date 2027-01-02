import { useEffect, useState, useSyncExternalStore } from "react";
import { ShieldAlert, X } from "lucide-react";
import { getFullDiskAccess, openFullDiskAccessSettings } from "../services/fullDiskAccessService";
import type { FullDiskAccess } from "../types/inventory";
import { createLocalStore } from "../utils/localStore";
import { Button } from "./ui/Button";

/** Bandeau masqué par l'utilisateur ; oublié dès que l'accès est accordé. */
export const bannerDismissed = createLocalStore<boolean>(
  "mokuro.fullDiskAccess.dismissed",
  (raw) => raw === true,
);

/** Explique l'accès complet au disque de macOS tant qu'il n'est pas accordé (MOK-55). */
export function FullDiskAccessBanner() {
  const [access, setAccess] = useState<FullDiskAccess | null>(null);
  const [error, setError] = useState<string | null>(null);
  const dismissed = useSyncExternalStore(bannerDismissed.subscribe, bannerDismissed.get);

  useEffect(() => {
    let active = true;
    const refresh = () => {
      getFullDiskAccess()
        .then((next) => {
          if (!active) return;
          setAccess(next);
          if (next === "granted" && bannerDismissed.get()) bannerDismissed.set(false);
        })
        .catch(() => {
          // Hors contexte Tauri
        });
    };
    refresh();
    // Au retour de Réglages Système.
    window.addEventListener("focus", refresh);
    return () => {
      active = false;
      window.removeEventListener("focus", refresh);
    };
  }, []);

  if (access !== "denied" || dismissed) return null;

  const openSettings = async () => {
    setError(null);
    try {
      await openFullDiskAccessSettings();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div className="mx-auto mb-4 flex max-w-7xl items-start justify-between gap-3 rounded-xl border border-amber-500/40 bg-amber-500/10 px-4 py-3 text-sm text-amber-100">
      <div className="flex min-w-0 items-start gap-2.5">
        <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
        <div className="min-w-0 space-y-1">
          <p className="font-semibold">Mokuro n'a pas l'accès complet au disque</p>
          <p className="text-xs">
            macOS protège les données de certaines applications : leurs tailles, la liste des
            résidus et certains dossiers de machines virtuelles (UTM, VMware, disque Docker) sont
            partiels. Mokuro s'en sert seulement pour lire et mesurer ces dossiers ; rien n'est
            supprimé sans votre confirmation.
          </p>
          <p className="text-xs">
            Dans Réglages Système, activez Mokuro (ou ajoutez-le avec +), puis rouvrez Mokuro et
            relancez un scan.
          </p>
          {error ? <p className="text-xs text-rose-300">{error}</p> : null}
        </div>
      </div>
      <div className="flex shrink-0 items-center gap-2">
        <Button variant="primary" size="sm" onClick={() => void openSettings()}>
          Ouvrir Réglages Système
        </Button>
        <button
          type="button"
          aria-label="Masquer le message sur l'accès complet au disque"
          onClick={() => bannerDismissed.set(true)}
          className="rounded-lg p-1 text-amber-200/70 hover:bg-amber-500/20 hover:text-white cursor-pointer"
        >
          <X className="h-4 w-4" />
        </button>
      </div>
    </div>
  );
}
