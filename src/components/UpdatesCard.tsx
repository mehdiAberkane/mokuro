import {
  ArrowDownToLine,
  CheckCircle2,
  RefreshCw,
  ShieldCheck,
  XCircle,
} from "lucide-react";
import type { UpdateState } from "../services/updaterService";
import { Card } from "./ui/Card";
import { Badge } from "./ui/Badge";
import { Button } from "./ui/Button";

interface UpdatesCardProps {
  appVersion: string;
  updateState: UpdateState;
  onCheckForUpdates: () => void;
  onInstallUpdate: () => void;
}

function formatMegabytes(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1).replace(".", ",")} Mo`;
}

export function UpdatesCard({
  appVersion,
  updateState,
  onCheckForUpdates,
  onInstallUpdate,
}: UpdatesCardProps) {
  const isBusy =
    updateState.status === "checking" ||
    updateState.status === "downloading" ||
    updateState.status === "installing";

  const badge = (() => {
    if (updateState.availableUpdate) {
      return {
        tone: "sky" as const,
        label: `v${updateState.availableUpdate.version} disponible`,
      };
    }
    if (updateState.status === "up-to-date") {
      return { tone: "emerald" as const, label: "À jour" };
    }
    if (updateState.status === "checking") {
      return { tone: "amber" as const, label: "Vérification…" };
    }
    return { tone: "neutral" as const, label: `v${appVersion}` };
  })();

  return (
    <Card className="p-6 space-y-4">
      <div className="flex items-start justify-between gap-3">
        <div className="flex items-center gap-2.5">
          <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-sky-500/15 text-sky-400">
            <ArrowDownToLine className="h-4 w-4" />
          </div>
          <div>
            <h2 className="text-base font-semibold text-white">Mises à jour de l&apos;application</h2>
            <p className="text-xs text-zinc-400">
              Vérifiez, téléchargez et installez automatiquement les nouvelles releases signées
              depuis GitHub.
            </p>
          </div>
        </div>
        <Badge tone={badge.tone}>{badge.label}</Badge>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-800/80 bg-surface-950/60 px-4 py-3">
        <div>
          <p className="text-xs text-zinc-500">Version installée</p>
          <p className="mt-0.5 font-mono text-sm font-semibold text-zinc-100">
            Mokuro v{appVersion}
          </p>
        </div>
        <div className="flex items-center gap-1.5 text-xs text-zinc-400">
          <ShieldCheck className="h-4 w-4 text-emerald-400" />
          <span>Signature cryptographique Minisign vérifiée</span>
        </div>
      </div>

      {updateState.availableUpdate ? (
        <div className="space-y-3 rounded-xl border border-sky-500/30 bg-sky-500/10 p-4">
          <div className="flex items-center justify-between gap-2">
            <p className="text-sm font-semibold text-sky-100">
              Nouvelle version v{updateState.availableUpdate.version} prête à être installée
            </p>
            {updateState.availableUpdate.date ? (
              <span className="font-mono text-[11px] text-sky-300/80">
                {new Date(updateState.availableUpdate.date).toLocaleDateString("fr-FR")}
              </span>
            ) : null}
          </div>

          {updateState.availableUpdate.body ? (
            <pre className="max-h-36 overflow-y-auto whitespace-pre-wrap rounded-lg border border-zinc-800/80 bg-surface-950/70 p-3 font-sans text-xs text-zinc-300">
              {updateState.availableUpdate.body}
            </pre>
          ) : null}

          {updateState.status === "downloading" || updateState.status === "installing" ? (
            <div className="space-y-1.5">
              <div className="flex items-center justify-between text-xs text-sky-200">
                <span>
                  {updateState.status === "installing"
                    ? "Installation et redémarrage…"
                    : "Téléchargement en cours…"}
                </span>
                <span className="font-mono">
                  {updateState.progressPercent !== null
                    ? `${updateState.progressPercent} %`
                    : formatMegabytes(updateState.downloadedBytes)}
                  {updateState.totalBytes
                    ? ` (${formatMegabytes(updateState.downloadedBytes)} / ${formatMegabytes(updateState.totalBytes)})`
                    : ""}
                </span>
              </div>
              <div className="h-2 w-full overflow-hidden rounded-full bg-zinc-800">
                <div
                  className="h-full rounded-full bg-sky-400 transition-all duration-150"
                  style={{ width: `${updateState.progressPercent ?? 35}%` }}
                />
              </div>
            </div>
          ) : null}

          <div>
            <Button variant="primary" size="md" disabled={isBusy} onClick={onInstallUpdate}>
              <ArrowDownToLine className="h-4 w-4" />
              <span>
                {updateState.status === "downloading"
                  ? "Téléchargement…"
                  : updateState.status === "installing"
                    ? "Redémarrage…"
                    : "Installer et redémarrer"}
              </span>
            </Button>
          </div>
        </div>
      ) : null}

      {updateState.status === "up-to-date" && !updateState.availableUpdate ? (
        <div className="flex items-center gap-2 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-4 py-2.5 text-xs text-emerald-200">
          <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-400" />
          <span>Vous utilisez la dernière version de Mokuro.</span>
        </div>
      ) : null}

      {updateState.status === "error" && updateState.error ? (
        <div className="flex items-start gap-2 rounded-xl border border-rose-500/35 bg-rose-500/10 px-4 py-2.5 text-xs text-rose-200">
          <XCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-400" />
          <p className="break-words">{updateState.error}</p>
        </div>
      ) : null}

      <div>
        <Button variant="secondary" size="md" disabled={isBusy} onClick={onCheckForUpdates}>
          <RefreshCw className={`h-4 w-4 ${updateState.status === "checking" ? "animate-spin" : ""}`} />
          <span>
            {updateState.status === "checking"
              ? "Recherche en cours…"
              : "Rechercher des mises à jour"}
          </span>
        </Button>
      </div>
    </Card>
  );
}
