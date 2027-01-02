import { useEffect, useState } from "react";
import { Archive, ArchiveRestore, Cloud, Save, ShieldAlert } from "lucide-react";
import type { GameSaves, OrphanConfidence, SavesRestorePlan } from "../../types/inventory";
import {
  archiveGameSaves,
  executeRestoreGameSaves,
  getGameSaves,
  prepareRestoreGameSaves,
} from "../../services/inventoryService";
import { loadItemDetail } from "../../utils/itemDetailCache";
import { appendActivityEntry } from "../../utils/activityJournal";
import { appendGameSaveArchive } from "../../utils/gameSavesJournal";
import { formatBytes } from "../../utils/format";
import { isMacPlatform } from "../../utils/platform";
import { Badge } from "../ui/Badge";

interface GameSavesSectionProps {
  itemId: string;
  itemName?: string;
  scanId: number | null;
  displayText: (value: string) => string;
}

const CONFIDENCE_META: Record<OrphanConfidence, { label: string; tone: "emerald" | "amber" | "neutral" }> = {
  high: { label: "Correspondance sûre", tone: "emerald" },
  medium: { label: "Correspondance probable", tone: "amber" },
  low: { label: "À vérifier", tone: "neutral" },
};

type Feedback = { tone: "success" | "error"; text: string } | null;

const errorText = (err: unknown) => (err instanceof Error ? err.message : String(err));

/**
 * Copie les sauvegardes du jeu dans un `.zip`, dans un dossier choisi par la boîte de dialogue
 * système. Les originaux restent en place.
 */
export function ArchiveSavesButton({
  itemId,
  itemName,
  displayText,
  label = "Archiver les sauvegardes",
}: {
  itemId: string;
  itemName?: string;
  displayText: (value: string) => string;
  label?: string;
}) {
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState<Feedback>(null);
  return (
    <div className="space-y-1.5">
      <button
        type="button"
        disabled={busy}
        onClick={async () => {
          setBusy(true);
          setFeedback(null);
          try {
            const result = await archiveGameSaves(itemId);
            if (result) {
              const saved = appendGameSaveArchive({
                itemId,
                gameName: itemName ?? itemId,
                archivePath: result.archivePath,
                foldersArchived: result.foldersArchived,
                filesArchived: result.filesArchived,
                archiveBytes: result.archiveBytes,
              });
              appendActivityEntry({
                category: "game_saves",
                title: `Archive sauvegardes · ${itemName ?? itemId}`,
                subtitle: `${result.filesArchived} fichier(s) · ${result.foldersArchived} dossier(s)`,
                detail: result.archivePath,
                status: "done",
                restoreRef: { kind: "game_save", targetId: saved.id },
              });
              setFeedback({
                tone: "success",
                text: `${result.filesArchived} fichier(s) de ${result.foldersArchived} dossier(s) copiés dans ${displayText(result.archivePath)} (${formatBytes(result.archiveBytes)}).`,
              });
            }
          } catch (err) {
            setFeedback({ tone: "error", text: errorText(err) });
          } finally {
            setBusy(false);
          }
        }}
        className="inline-flex items-center gap-1.5 rounded-lg border border-emerald-500/40 bg-emerald-500/12 px-2.5 py-1.5 text-xs font-medium text-emerald-200 hover:bg-emerald-500/20 disabled:opacity-60 cursor-pointer disabled:cursor-default"
      >
        <Archive className="h-3.5 w-3.5" />
        {busy ? "Archivage…" : label}
      </button>
      {feedback ? <FeedbackLine feedback={feedback} /> : null}
    </div>
  );
}

function FeedbackLine({ feedback }: { feedback: NonNullable<Feedback> }) {
  return (
    <p
      role={feedback.tone === "error" ? "alert" : "status"}
      className={`text-[11px] break-words ${feedback.tone === "error" ? "text-rose-300" : "text-emerald-300"}`}
    >
      {feedback.text}
    </p>
  );
}

/** Dossiers de sauvegardes probables d'un jeu, avec archivage et restauration. */
export function GameSavesSection({ itemId, itemName, scanId, displayText }: GameSavesSectionProps) {
  const [saves, setSaves] = useState<GameSaves | null>(null);
  const [state, setState] = useState<"loading" | "ready" | "unavailable">("loading");
  const [preparingRestore, setPreparingRestore] = useState(false);
  const [restoring, setRestoring] = useState(false);
  const [pendingPlan, setPendingPlan] = useState<SavesRestorePlan | null>(null);
  const [restoreFeedback, setRestoreFeedback] = useState<Feedback>(null);

  const prepareRestore = async () => {
    setPreparingRestore(true);
    setRestoreFeedback(null);
    setPendingPlan(null);
    try {
      const plan = await prepareRestoreGameSaves(itemId);
      if (plan) {
        setPendingPlan(plan);
      }
    } catch (err) {
      setRestoreFeedback({ tone: "error", text: errorText(err) });
    } finally {
      setPreparingRestore(false);
    }
  };

  const confirmRestore = async () => {
    if (!pendingPlan) return;
    setRestoring(true);
    setRestoreFeedback(null);
    try {
      const result = await executeRestoreGameSaves(itemId, pendingPlan.token);
      setPendingPlan(null);
      const aside = result.setAside.length
        ? ` Dossier(s) existant(s) gardé(s) à côté : ${result.setAside.map(displayText).join(", ")}.`
        : "";
      setRestoreFeedback({
        tone: "success",
        text: `${result.filesRestored} fichier(s) restauré(s) dans ${result.foldersRestored} dossier(s).${aside}`,
      });
      // Les dossiers ont changé : relire sans passer par le cache du scan.
      setSaves(await getGameSaves(itemId));
    } catch (err) {
      setPendingPlan(null);
      setRestoreFeedback({ tone: "error", text: errorText(err) });
    } finally {
      setRestoring(false);
    }
  };

  useEffect(() => {
    let active = true;
    setSaves(null);
    setPendingPlan(null);
    setRestoreFeedback(null);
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
          {isMacPlatform()
            ? "Aucun dossier de sauvegardes repéré dans Steam."
            : "Aucun dossier de sauvegardes repéré dans My Games, Saved Games, AppData ou Steam."}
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

      {state === "ready" ? (
        <div className="space-y-2 border-t border-zinc-800/70 pt-3">
          <div className="flex flex-wrap items-start gap-2">
            {saves && saves.folders.length > 0 ? (
              <ArchiveSavesButton itemId={itemId} itemName={itemName} displayText={displayText} />
            ) : null}
            <button
              type="button"
              disabled={preparingRestore || restoring}
              onClick={() => void prepareRestore()}
              className="inline-flex items-center gap-1.5 rounded-lg border border-zinc-700 px-2.5 py-1.5 text-xs text-zinc-300 hover:border-zinc-500 hover:text-white disabled:opacity-60 cursor-pointer disabled:cursor-default"
            >
              <ArchiveRestore className="h-3.5 w-3.5" />
              {preparingRestore ? "Inspection…" : "Restaurer une archive…"}
            </button>
          </div>
          {pendingPlan ? (
            <div
              role="region"
              aria-label="Aperçu de la restauration"
              className="rounded-lg border border-amber-500/40 bg-amber-500/8 p-3 space-y-2 text-xs"
            >
              <p className="font-medium text-amber-200">
                Vérifiez les dossiers visés avant d&apos;écrire ({pendingPlan.totalFiles} fichier(s) ·{" "}
                {formatBytes(pendingPlan.totalBytes)})
              </p>
              <p className="truncate font-mono text-[11px] text-zinc-400" title={displayText(pendingPlan.archivePath)}>
                Archive : {displayText(pendingPlan.archivePath)}
              </p>
              <ul className="space-y-1">
                {pendingPlan.folders.map((folder) => (
                  <li
                    key={folder.targetPath}
                    className="rounded border border-zinc-800/80 bg-surface-950/70 px-2.5 py-1.5 space-y-0.5"
                  >
                    <div className="truncate font-mono text-[11px] text-zinc-200" title={displayText(folder.targetPath)}>
                      {displayText(folder.targetPath)}
                    </div>
                    <div className="flex flex-wrap items-center gap-2 text-[11px] text-zinc-400">
                      <span>
                        {folder.filesCount} fichier(s) · {formatBytes(folder.sizeBytes)}
                      </span>
                      {folder.willSetAsideExisting ? (
                        <Badge tone="amber" className="text-[10px]">
                          Existant mis de côté
                        </Badge>
                      ) : null}
                    </div>
                  </li>
                ))}
              </ul>
              <div className="flex flex-wrap items-center gap-2 pt-1">
                <button
                  type="button"
                  disabled={restoring}
                  onClick={() => void confirmRestore()}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-emerald-500/50 bg-emerald-500/15 px-2.5 py-1.5 text-xs font-medium text-emerald-200 hover:bg-emerald-500/25 disabled:opacity-60 cursor-pointer disabled:cursor-default"
                >
                  <ArchiveRestore className="h-3.5 w-3.5" />
                  {restoring ? "Restauration…" : "Confirmer la restauration"}
                </button>
                <button
                  type="button"
                  disabled={restoring}
                  onClick={() => setPendingPlan(null)}
                  className="rounded-lg border border-zinc-700 px-2.5 py-1.5 text-xs text-zinc-300 hover:border-zinc-500 hover:text-white disabled:opacity-60 cursor-pointer disabled:cursor-default"
                >
                  Annuler
                </button>
              </div>
            </div>
          ) : null}
          {restoreFeedback ? <FeedbackLine feedback={restoreFeedback} /> : null}
          <p className="text-[11px] text-zinc-500">
            L&apos;archive est une copie : les dossiers restent en place. À la restauration, un dossier
            déjà présent est renommé à côté, jamais écrasé.
          </p>
        </div>
      ) : null}
    </section>
  );
}
