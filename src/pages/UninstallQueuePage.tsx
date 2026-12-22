import {
  AlertTriangle,
  CheckCircle2,
  Clock,
  Download,
  FolderSearch,
  ListChecks,
  Loader2,
  Play,
  RefreshCw,
  ShieldAlert,
  Square,
  Trash2,
  X,
  XCircle,
} from "lucide-react";
import {
  formatUninstallCommand,
  type QueueItemStatus,
  type UninstallQueueController,
} from "../hooks/useUninstallQueue";
import { formatBytes, formatSourceLabel } from "../utils/format";
import { anonymizePathText } from "../utils/privacy";
import { downloadTextFile, fileDateStamp } from "../utils/exportFiles";
import {
  formatOutcomeLabel,
  journalToAnonymizedCsv,
  journalToAnonymizedJson,
} from "../utils/uninstallJournal";
import { Card } from "../components/ui/Card";
import { Button } from "../components/ui/Button";
import { Badge } from "../components/ui/Badge";
import { EmptyState } from "../components/ui/EmptyState";

interface UninstallQueuePageProps {
  queue: UninstallQueueController;
  privacyMode: boolean;
  isScanning: boolean;
  onRefreshInventory: () => void;
  onOpenLeftovers: () => void;
}

function statusBadge(status: QueueItemStatus) {
  switch (status) {
    case "inspecting":
      return (
        <Badge tone="neutral" className="gap-1">
          <Loader2 className="h-3 w-3 animate-spin" />
          Inspection…
        </Badge>
      );
    case "ready":
      return <Badge tone="sky">Prêt</Badge>;
    case "unavailable":
      return <Badge tone="amber">Indisponible</Badge>;
    case "pending":
      return (
        <Badge tone="neutral" className="gap-1">
          <Clock className="h-3 w-3" />
          En attente
        </Badge>
      );
    case "running":
      return (
        <Badge tone="indigo" className="gap-1">
          <Loader2 className="h-3 w-3 animate-spin" />
          En cours
        </Badge>
      );
    case "done":
      return (
        <Badge tone="emerald" className="gap-1">
          <CheckCircle2 className="h-3 w-3" />
          Terminé
        </Badge>
      );
    case "failed":
      return (
        <Badge tone="rose" className="gap-1">
          <XCircle className="h-3 w-3" />
          Échec
        </Badge>
      );
    case "cancelled":
      return <Badge tone="amber">Annulé</Badge>;
  }
}

export function UninstallQueuePage({
  queue,
  privacyMode,
  isScanning,
  onRefreshInventory,
  onOpenLeftovers,
}: UninstallQueuePageProps) {
  const { entries, running, stopRequested, lastRunSummary, journal } = queue;
  const readyEntries = entries.filter((e) => e.status === "ready" && e.plan !== null);
  const inspectingCount = entries.filter((e) => e.status === "inspecting").length;
  const totalReadyBytes = readyEntries.reduce((sum, e) => sum + (e.item.sizeBytes ?? 0), 0);

  const handleExportJson = () => {
    const content = journalToAnonymizedJson(journal);
    downloadTextFile(
      `mokuro-journal-desinstallations-${fileDateStamp()}.json`,
      content,
      "application/json",
    );
  };

  const handleExportCsv = () => {
    const content = journalToAnonymizedCsv(journal);
    downloadTextFile(
      `mokuro-journal-desinstallations-${fileDateStamp()}.csv`,
      content,
      "text/csv",
    );
  };

  return (
    <div className="mx-auto max-w-7xl space-y-6">
      {/* Section 1 : File de désinstallation */}
      <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="flex items-center gap-2 text-base font-semibold text-white">
              <ListChecks className="h-4 w-4 text-indigo-400" />
              File de désinstallation en lot
            </h2>
            <p className="mt-0.5 text-xs text-zinc-400">
              Un désinstalleur à la fois. La commande exacte est vérifiée avant lancement et aucun
              mode silencieux (<code className="text-zinc-300">/S</code>,{" "}
              <code className="text-zinc-300">/quiet</code>) n&apos;est ajouté automatiquement.
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {running ? (
              <Button
                variant="danger"
                size="sm"
                disabled={stopRequested}
                onClick={queue.stopQueue}
              >
                <Square className="h-3.5 w-3.5" />
                {stopRequested ? "Arrêt demandé…" : "Arrêter la file"}
              </Button>
            ) : (
              <>
                {entries.length > 0 ? (
                  <Button variant="ghost" size="sm" onClick={queue.clearQueue}>
                    Vider la file
                  </Button>
                ) : null}
                <Button
                  variant="danger"
                  size="sm"
                  disabled={readyEntries.length === 0 || inspectingCount > 0}
                  onClick={() => void queue.startQueue()}
                >
                  <Play className="h-3.5 w-3.5" />
                  Lancer la file ({readyEntries.length}
                  {totalReadyBytes > 0 ? `, ${formatBytes(totalReadyBytes)}` : ""})
                </Button>
              </>
            )}
          </div>
        </div>

        {lastRunSummary ? (
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-4 py-3 text-sm text-emerald-100">
            <div className="space-y-0.5">
              <p className="font-medium">
                File terminée : {lastRunSummary.doneCount} retiré(s)
                {lastRunSummary.failedCount > 0 ? `, ${lastRunSummary.failedCount} échec(s)` : ""}
                {lastRunSummary.cancelledCount > 0
                  ? `, ${lastRunSummary.cancelledCount} annulé(s)`
                  : ""}
                {lastRunSummary.estimatedFreedBytes > 0
                  ? ` — ~${formatBytes(lastRunSummary.estimatedFreedBytes)} libérés`
                  : ""}
                .
              </p>
              <p className="text-xs text-emerald-200/80">
                Vous pouvez maintenant analyser les dossiers résiduels laissés par les programmes
                retirés.
              </p>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <Button
                variant="secondary"
                size="sm"
                disabled={isScanning}
                onClick={onRefreshInventory}
              >
                <RefreshCw className={`h-3.5 w-3.5 ${isScanning ? "animate-spin" : ""}`} />
                Actualiser l&apos;inventaire
              </Button>
              <Button variant="primary" size="sm" onClick={onOpenLeftovers}>
                <FolderSearch className="h-3.5 w-3.5" />
                Traiter les résidus
              </Button>
            </div>
          </div>
        ) : null}

        {entries.length === 0 ? (
          <EmptyState
            icon={ListChecks}
            title="Aucun élément dans la file"
            description="Cochez des logiciels ou des jeux dans l'inventaire (ou depuis l'assistant « Libérer de l'espace ») pour préparer un lot de désinstallation avec vérification préalable des commandes."
          />
        ) : (
          <div className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/80 bg-surface-950/50">
            {entries.map((entry) => {
              const rawCommand = entry.plan ? formatUninstallCommand(entry.plan) : null;
              const displayCommand = rawCommand
                ? privacyMode
                  ? anonymizePathText(rawCommand)
                  : rawCommand
                : null;
              const displayError = entry.error
                ? privacyMode
                  ? anonymizePathText(entry.error)
                  : entry.error
                : null;

              return (
                <div key={entry.item.id} className="p-4 space-y-2">
                  <div className="flex flex-wrap items-start justify-between gap-3">
                    <div className="min-w-0 space-y-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="font-medium text-zinc-100">{entry.item.name}</span>
                        {statusBadge(entry.status)}
                        <Badge tone="neutral">{formatSourceLabel(entry.item.source)}</Badge>
                        {entry.item.sizeBytes ? (
                          <span className="text-xs tabular-nums text-zinc-400">
                            {formatBytes(entry.item.sizeBytes)}
                          </span>
                        ) : null}
                        {entry.plan && entry.plan.warnings.length > 0 ? (
                          <Badge tone="amber" className="gap-1">
                            <ShieldAlert className="h-3 w-3" />
                            {entry.plan.warnings.length} avertissement(s)
                          </Badge>
                        ) : null}
                      </div>
                      {displayCommand ? (
                        <p className="break-all rounded-md border border-zinc-800/80 bg-surface-900 px-2.5 py-1.5 font-mono text-[11px] text-zinc-300">
                          {displayCommand}
                        </p>
                      ) : null}
                      {displayError ? (
                        <p className="flex items-start gap-1.5 text-xs text-rose-300">
                          <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                          <span>{displayError}</span>
                        </p>
                      ) : null}
                    </div>

                    <div className="flex items-center gap-2 shrink-0">
                      {entry.status === "running" ? (
                        <Button variant="secondary" size="sm" onClick={queue.markCurrentDone}>
                          <CheckCircle2 className="h-3.5 w-3.5" />
                          Terminé / Suivant
                        </Button>
                      ) : !running ? (
                        <button
                          type="button"
                          aria-label={`Retirer ${entry.item.name} de la file`}
                          onClick={() => queue.removeEntry(entry.item.id)}
                          className="rounded-lg p-1.5 text-zinc-500 hover:bg-surface-800 hover:text-zinc-200 cursor-pointer"
                        >
                          <X className="h-4 w-4" />
                        </button>
                      ) : null}
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </Card>

      {/* Section 2 : Journal local des actions */}
      <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="text-base font-semibold text-white">Journal des désinstallations</h2>
            <p className="mt-0.5 text-xs text-zinc-400">
              Conservé uniquement sur cet ordinateur. Les exports JSON et CSV sont automatiquement
              anonymisés.
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              variant="secondary"
              size="sm"
              disabled={journal.length === 0}
              onClick={handleExportJson}
            >
              <Download className="h-3.5 w-3.5" />
              Exporter JSON
            </Button>
            <Button
              variant="secondary"
              size="sm"
              disabled={journal.length === 0}
              onClick={handleExportCsv}
            >
              <Download className="h-3.5 w-3.5" />
              Exporter CSV
            </Button>
            <Button
              variant="ghost"
              size="sm"
              disabled={journal.length === 0}
              onClick={queue.clearJournal}
            >
              <Trash2 className="h-3.5 w-3.5" />
              Effacer
            </Button>
          </div>
        </div>

        {journal.length === 0 ? (
          <p className="rounded-xl border border-zinc-800/70 bg-surface-950/50 px-4 py-6 text-center text-xs text-zinc-500">
            Aucune action enregistrée pour le moment.
          </p>
        ) : (
          <div className="overflow-x-auto rounded-xl border border-zinc-800/80">
            <table className="w-full text-left text-xs">
              <thead className="border-b border-zinc-800 bg-surface-900/90 text-[11px] uppercase tracking-wider text-zinc-500">
                <tr>
                  <th className="px-3 py-2.5">Date</th>
                  <th className="px-3 py-2.5">Élément</th>
                  <th className="px-3 py-2.5">Commande</th>
                  <th className="px-3 py-2.5">Résultat</th>
                  <th className="px-3 py-2.5 text-right">Espace estimé</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-zinc-800/60 bg-surface-950/40">
                {journal.map((entry) => {
                  const cmd = privacyMode ? anonymizePathText(entry.command) : entry.command;
                  const err = entry.error
                    ? privacyMode
                      ? anonymizePathText(entry.error)
                      : entry.error
                    : null;
                  const dateLabel = new Date(entry.timestamp).toLocaleString("fr-FR", {
                    dateStyle: "short",
                    timeStyle: "short",
                  });
                  return (
                    <tr key={entry.id} className="align-top">
                      <td className="whitespace-nowrap px-3 py-2.5 tabular-nums text-zinc-400">
                        {dateLabel}
                      </td>
                      <td className="px-3 py-2.5">
                        <div className="font-medium text-zinc-100">{entry.itemName}</div>
                        <div className="text-[11px] text-zinc-500">
                          {formatSourceLabel(entry.source)}
                          {entry.origin === "batch" ? " · File en lot" : " · Unitaire"}
                        </div>
                      </td>
                      <td className="max-w-md px-3 py-2.5">
                        <div className="break-all font-mono text-[11px] text-zinc-400">{cmd}</div>
                        {err ? <div className="mt-1 text-[11px] text-rose-300">{err}</div> : null}
                      </td>
                      <td className="whitespace-nowrap px-3 py-2.5">
                        <Badge
                          tone={
                            entry.status === "done"
                              ? "emerald"
                              : entry.status === "failed"
                                ? "rose"
                                : "amber"
                          }
                        >
                          {formatOutcomeLabel(entry.status)}
                        </Badge>
                      </td>
                      <td className="whitespace-nowrap px-3 py-2.5 text-right tabular-nums text-zinc-300">
                        {entry.estimatedFreedBytes > 0
                          ? formatBytes(entry.estimatedFreedBytes)
                          : "—"}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </Card>
    </div>
  );
}
