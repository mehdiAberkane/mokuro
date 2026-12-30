import { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  ExternalLink,
  History,
  Lock,
  PlusCircle,
  RefreshCw,
  Shield,
  ShieldAlert,
  Trash2,
} from "lucide-react";
import type { RestorePointsReport } from "../../types/inventory";
import {
  createRestorePoint,
  deleteRestorePoint,
  listRestorePoints,
  openSystemProtectionSettings,
} from "../../services/inventoryService";
import { anonymizePathText } from "../../utils/privacy";
import { appendActivityEntry } from "../../utils/activityJournal";
import { Card } from "../ui/Card";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { EmptyState } from "../ui/EmptyState";

interface RestorePointsSectionProps {
  privacyMode: boolean;
}

export function RestorePointsSection({ privacyMode }: RestorePointsSectionProps) {
  const [report, setReport] = useState<RestorePointsReport | null>(null);
  const [loading, setLoading] = useState(true);
  const [creating, setCreating] = useState(false);
  const [deletingSeq, setDeletingSeq] = useState<number | null>(null);
  const [confirmSeq, setConfirmSeq] = useState<number | null>(null);
  const [newLabel, setNewLabel] = useState("Avant nettoyage Mokuro");
  const [banner, setBanner] = useState<{ tone: "ok" | "err"; text: string } | null>(null);

  const loadPoints = useCallback(
    async (elevate = false) => {
      setLoading(true);
      setBanner(null);
      setConfirmSeq(null);
      try {
        const next = await listRestorePoints(elevate);
        setReport(next);
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        setBanner({ tone: "err", text: privacyMode ? anonymizePathText(msg) : msg });
      } finally {
        setLoading(false);
      }
    },
    [privacyMode],
  );

  useEffect(() => {
    void loadPoints(false);
  }, [loadPoints]);

  const handleCreate = async () => {
    setCreating(true);
    setBanner(null);
    try {
      const res = await createRestorePoint(newLabel);
      setBanner({ tone: "ok", text: res.message });
      appendActivityEntry({
        category: "restore_point",
        title: `Point de restauration créé : ${newLabel.trim() || "Mokuro"}`,
        detail: res.message,
        status: "done",
      });
      await loadPoints(true);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setBanner({ tone: "err", text: privacyMode ? anonymizePathText(msg) : msg });
      appendActivityEntry({
        category: "restore_point",
        title: `Création de point de restauration : ${newLabel.trim() || "Mokuro"}`,
        status: "failed",
        error: msg,
      });
    } finally {
      setCreating(false);
    }
  };

  const handleDelete = async (sequenceNumber: number) => {
    setDeletingSeq(sequenceNumber);
    setBanner(null);
    try {
      const res = await deleteRestorePoint(sequenceNumber);
      setConfirmSeq(null);
      setBanner({ tone: "ok", text: res.message });
      appendActivityEntry({
        category: "restore_point",
        title: `Point de restauration #${sequenceNumber} supprimé`,
        detail: res.message,
        status: "done",
      });
      setReport((prev) =>
        prev
          ? {
              ...prev,
              entries: prev.entries.filter((e) => e.sequenceNumber !== sequenceNumber),
            }
          : prev,
      );
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setBanner({ tone: "err", text: privacyMode ? anonymizePathText(msg) : msg });
      appendActivityEntry({
        category: "restore_point",
        title: `Suppression du point de restauration #${sequenceNumber}`,
        status: "failed",
        error: msg,
      });
    } finally {
      setDeletingSeq(null);
    }
  };

  const handleOpenSettings = async () => {
    setBanner(null);
    try {
      await openSystemProtectionSettings();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setBanner({ tone: "err", text: privacyMode ? anonymizePathText(msg) : msg });
    }
  };

  return (
    <div className="space-y-6">
      <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="space-y-1">
            <h2 className="flex items-center gap-2 text-base font-semibold text-white">
              <History className="h-4 w-4 text-indigo-400" />
              Points de restauration système (Windows)
            </h2>
            <p className="text-xs text-zinc-400">
              Créez un point de restauration avant un gros nettoyage ou supprimez d&apos;anciens
              points pour récupérer de l&apos;espace disque. Le point le plus récent est toujours
              verrouillé par sécurité.
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              variant="secondary"
              size="sm"
              onClick={() => void handleOpenSettings()}
            >
              <ExternalLink className="h-3.5 w-3.5" />
              Protection du système
            </Button>
            <Button
              variant="secondary"
              size="sm"
              disabled={loading || creating}
              onClick={() => void loadPoints(Boolean(report?.requiresElevation))}
            >
              <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
              Actualiser
            </Button>
          </div>
        </div>

        {/* Formulaire de création */}
        {report?.supported !== false ? (
          <div className="flex flex-wrap items-center gap-2.5 rounded-xl border border-zinc-800/80 bg-surface-950/60 p-3.5">
            <input
              type="text"
              value={newLabel}
              onChange={(e) => setNewLabel(e.target.value)}
              maxLength={120}
              aria-label="Libellé du nouveau point de restauration"
              placeholder="Libellé du point de restauration…"
              className="h-9 min-w-[220px] flex-1 rounded-lg border border-zinc-800 bg-surface-900 px-3 text-xs text-zinc-200 placeholder:text-zinc-500 focus:border-indigo-500/70 focus:outline-none"
            />
            <Button
              variant="primary"
              size="sm"
              disabled={creating || loading || report?.protectionEnabled === false}
              onClick={() => void handleCreate()}
            >
              {creating ? (
                <RefreshCw className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <PlusCircle className="h-3.5 w-3.5" />
              )}
              {creating ? "Création en cours…" : "Créer un point (UAC)"}
            </Button>
          </div>
        ) : null}
      </Card>

      {report && report.supported && !report.protectionEnabled ? (
        <div
          role="alert"
          className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-500/35 bg-amber-500/10 px-4 py-3 text-sm text-amber-100"
        >
          <div className="flex items-start gap-2.5">
            <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
            <span>
              La <strong>Protection du système</strong> est désactivée sur ce PC. Ouvrez les
              réglages Windows pour l&apos;activer sur le disque système avant de créer des points
              de restauration.
            </span>
          </div>
          <Button variant="secondary" size="sm" onClick={() => void handleOpenSettings()}>
            Activer dans Windows
          </Button>
        </div>
      ) : null}

      {banner ? (
        <div
          role="status"
          className={`flex items-center gap-2.5 rounded-xl border px-4 py-3 text-sm ${
            banner.tone === "ok"
              ? "border-emerald-500/35 bg-emerald-500/10 text-emerald-200"
              : "border-rose-500/35 bg-rose-500/10 text-rose-200"
          }`}
        >
          {banner.tone === "ok" ? (
            <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-400" />
          ) : (
            <AlertTriangle className="h-4 w-4 shrink-0 text-rose-400" />
          )}
          <span>{banner.text}</span>
        </div>
      ) : null}

      {loading && !report ? (
        <Card className="p-8 text-center text-sm text-zinc-400">
          Vérification des points de restauration…
        </Card>
      ) : !report || !report.supported ? (
        <EmptyState
          icon={History}
          title="Disponible uniquement sous Windows"
          description="La gestion des points de restauration système est spécifique à Windows."
        />
      ) : report.requiresElevation ? (
        <Card className="p-6 text-center space-y-3">
          <Shield className="mx-auto h-8 w-8 text-indigo-400" />
          <div className="space-y-1">
            <h3 className="text-sm font-semibold text-white">
              Droits administrateur requis pour lister les points
            </h3>
            <p className="mx-auto max-w-lg text-xs text-zinc-400">
              {report.message ??
                "Windows exige une élévation UAC pour lire les points de restauration enregistrés."}
            </p>
          </div>
          <Button
            variant="primary"
            size="sm"
            disabled={loading}
            onClick={() => void loadPoints(true)}
          >
            <Shield className="h-3.5 w-3.5" />
            Lister les points (droits admin UAC)
          </Button>
        </Card>
      ) : report.entries.length === 0 ? (
        <EmptyState
          icon={History}
          title="Aucun point de restauration trouvé"
          description="Créez un premier point de restauration ci-dessus pour sécuriser votre système avant un nettoyage."
        />
      ) : (
        <Card className="p-5 space-y-3">
          <div className="flex items-center justify-between text-xs text-zinc-400">
            <span className="font-medium text-zinc-200">
              {report.entries.length} point(s) de restauration enregistré(s)
            </span>
            <span>Triés du plus récent au plus ancien</span>
          </div>

          <div className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/80 bg-surface-950/40">
            {report.entries.map((entry) => {
              const isDeleting = deletingSeq === entry.sequenceNumber;
              const isConfirming = confirmSeq === entry.sequenceNumber;

              return (
                <div
                  key={entry.sequenceNumber}
                  className="flex flex-wrap items-center justify-between gap-4 p-4"
                >
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="font-mono text-xs text-zinc-500">
                        #{entry.sequenceNumber}
                      </span>
                      <span className="text-sm font-medium text-zinc-100">
                        {entry.description}
                      </span>
                      <Badge tone="neutral">{entry.restorePointType}</Badge>
                      {entry.locked ? (
                        <Badge tone="emerald">
                          <Lock className="mr-1 inline h-3 w-3" />
                          Plus récent · Verrouillé
                        </Badge>
                      ) : null}
                    </div>
                    <div className="text-xs text-zinc-500">Créé le {entry.createdAt}</div>
                    {entry.locked && entry.lockedReason ? (
                      <div className="text-xs text-emerald-300/80">{entry.lockedReason}</div>
                    ) : null}
                  </div>

                  <div className="shrink-0">
                    {entry.locked ? (
                      <span className="inline-flex items-center gap-1.5 rounded-lg border border-zinc-800 bg-surface-900/70 px-2.5 py-1.5 text-xs text-zinc-500">
                        <Lock className="h-3.5 w-3.5" />
                        Protégé
                      </span>
                    ) : isConfirming ? (
                      <div className="flex items-center gap-2">
                        <Button
                          variant="ghost"
                          size="sm"
                          disabled={isDeleting}
                          onClick={() => setConfirmSeq(null)}
                        >
                          Annuler
                        </Button>
                        <Button
                          variant="primary"
                          size="sm"
                          disabled={isDeleting}
                          onClick={() => void handleDelete(entry.sequenceNumber)}
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                          {isDeleting ? "Suppression…" : "Confirmer la suppression"}
                        </Button>
                      </div>
                    ) : (
                      <Button
                        variant="secondary"
                        size="sm"
                        disabled={deletingSeq !== null}
                        onClick={() => setConfirmSeq(entry.sequenceNumber)}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                        Supprimer
                      </Button>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </Card>
      )}
    </div>
  );
}
