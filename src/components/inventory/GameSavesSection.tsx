import { useEffect, useState } from "react";
import { Cloud, Save, ShieldAlert } from "lucide-react";
import type { GameSaves, OrphanConfidence } from "../../types/inventory";
import { getGameSaves } from "../../services/inventoryService";
import { loadItemDetail } from "../../utils/itemDetailCache";
import { formatBytes } from "../../utils/format";
import { Badge } from "../ui/Badge";

interface GameSavesSectionProps {
  itemId: string;
  scanId: number | null;
  displayText: (value: string) => string;
}

const CONFIDENCE_META: Record<OrphanConfidence, { label: string; tone: "emerald" | "amber" | "neutral" }> = {
  high: { label: "Correspondance sûre", tone: "emerald" },
  medium: { label: "Correspondance probable", tone: "amber" },
  low: { label: "À vérifier", tone: "neutral" },
};

/** Dossiers de sauvegardes probables d'un jeu, en lecture seule. */
export function GameSavesSection({ itemId, scanId, displayText }: GameSavesSectionProps) {
  const [saves, setSaves] = useState<GameSaves | null>(null);
  const [state, setState] = useState<"loading" | "ready" | "unavailable">("loading");

  useEffect(() => {
    let active = true;
    setSaves(null);
    setState("loading");
    loadItemDetail("saves", scanId, itemId, getGameSaves)
      .then((result) => {
        if (!active) return;
        setSaves(result);
        setState("ready");
      })
      .catch(() => {
        if (active) setState("unavailable");
      });
    return () => {
      active = false;
    };
  }, [itemId, scanId]);

  if (state === "unavailable") return null;

  return (
    <section className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-4 space-y-3">
      <div className="flex items-center justify-between gap-2">
        <span className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-zinc-400">
          <Save className="h-3.5 w-3.5 text-emerald-400" />
          Sauvegardes
        </span>
        {saves?.steamCloud ? (
          <Badge tone="sky" className="gap-1">
            <Cloud className="h-3 w-3" />
            Steam Cloud
          </Badge>
        ) : null}
      </div>

      {state === "loading" ? (
        <p className="text-xs text-zinc-500">Recherche des sauvegardes…</p>
      ) : !saves || saves.folders.length === 0 ? (
        <p className="text-xs text-zinc-500">
          Aucun dossier de sauvegardes repéré dans My Games, Saved Games, AppData ou Steam.
        </p>
      ) : (
        <>
          <p className="text-xs text-zinc-400">
            {saves.folders.length} dossier(s) · {formatBytes(saves.totalBytes)}
            {saves.steamCloud ? " · une copie est synchronisée par Steam" : ""}
          </p>
          <ul className="space-y-1.5">
            {saves.folders.map((folder) => {
              const confidence = CONFIDENCE_META[folder.confidence];
              return (
                <li
                  key={folder.path}
                  className="rounded-lg border border-zinc-800/70 bg-surface-900/70 px-3 py-2 text-xs"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-medium text-zinc-200">{folder.label}</span>
                    <span className="shrink-0 font-semibold text-emerald-300 tabular-nums">
                      {formatBytes(folder.sizeBytes)}
                    </span>
                  </div>
                  <div className="truncate font-mono text-[11px] text-zinc-500" title={displayText(folder.path)}>
                    {displayText(folder.path)}
                  </div>
                  <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
                    <Badge tone={confidence.tone} className="text-[10px]">
                      <span title={folder.reason}>{confidence.label}</span>
                    </Badge>
                    {folder.lastModifiedDate ? (
                      <span className="text-[11px] text-zinc-500">
                        Modifié le {folder.lastModifiedDate}
                      </span>
                    ) : null}
                    {folder.containsSensitiveFiles ? (
                      <span className="inline-flex items-center gap-1 text-[11px] text-amber-300">
                        <ShieldAlert className="h-3 w-3" />
                        Fichiers sensibles
                      </span>
                    ) : null}
                  </div>
                </li>
              );
            })}
          </ul>
        </>
      )}
    </section>
  );
}
