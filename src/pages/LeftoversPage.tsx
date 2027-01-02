import { useMemo, useState } from "react";
import {
  AlertTriangle,
  Archive,
  Check,
  ExternalLink,
  FolderSearch,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import type {
  FootprintCategory,
  OrphanConfidence,
  OrphanLeftover,
  OrphanScanReport,
} from "../types/inventory";
import {
  archiveOrphanLeftover,
  cancelOrphanScan,
  openOrphanLocation,
  scanOrphanLeftovers,
  trashOrphanLeftover,
} from "../services/inventoryService";
import { useSessionState } from "../hooks/useSessionState";
import { anonymizePathText } from "../utils/privacy";
import { formatBytes } from "../utils/format";
import { isMacPlatform } from "../utils/platform";
import { appendActivityEntry } from "../utils/activityJournal";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { openFullDiskAccessSettings } from "../services/fullDiskAccessService";
import { EmptyState } from "../components/ui/EmptyState";

interface LeftoversPageProps {
  privacyMode?: boolean;
}

const WINDOWS_CATEGORIES: Partial<Record<FootprintCategory, string>> = {
  appdata_local: "AppData Local",
  appdata_roaming: "AppData Roaming",
  program_data: "ProgramData",
  my_games: "Documents\\My Games",
  steam_shadercache: "Steam Shaders",
};

const MAC_CATEGORIES: Partial<Record<FootprintCategory, string>> = {
  mac_application_support: "Application Support",
  mac_caches: "Caches",
  mac_preferences: "Préférences",
  mac_containers: "Conteneurs",
  mac_group_containers: "Conteneurs de groupe",
  mac_saved_state: "État des fenêtres",
  mac_logs: "Journaux",
  mac_http_storages: "Stockage HTTP",
  mac_webkit: "WebKit",
};

const CONFIDENCE_META: Record<
  OrphanConfidence,
  { label: string; tone: "emerald" | "amber" | "neutral" }
> = {
  high: { label: "Confiance élevée", tone: "emerald" },
  medium: { label: "Confiance moyenne", tone: "amber" },
  low: { label: "À vérifier", tone: "neutral" },
};

export function LeftoversPage({ privacyMode = false }: LeftoversPageProps) {
  const mac = isMacPlatform();
  const categoryLabels = mac ? MAC_CATEGORIES : WINDOWS_CATEGORIES;
  const [report, setReport] = useSessionState<OrphanScanReport | null>("leftovers.report", null);
  const unreadable = report?.unreadablePaths ?? [];
  const [scanning, setScanning] = useSessionState("leftovers.scanning", false);
  const [error, setError] = useSessionState<string | null>("leftovers.error", null);
  const [notice, setNotice] = useSessionState<string | null>("leftovers.notice", null);
  const [confidenceFilter, setConfidenceFilter] = useSessionState<"all" | OrphanConfidence>("leftovers.confidenceFilter", "all");
  const [categoryFilter, setCategoryFilter] = useSessionState<"all" | FootprintCategory>("leftovers.categoryFilter", "all");
  const [confirmingId, setConfirmingId] = useState<string | null>(null);
  const [selectedIds, setSelectedIds] = useState<ReadonlySet<string>>(() => new Set());
  const [confirmingBulk, setConfirmingBulk] = useState(false);
  const [bulkBusy, setBulkBusy] = useState(false);
  const [busyIds, setBusyIds] = useSessionState<ReadonlySet<string>>("leftovers.busyIds", () => new Set());

  const runScan = async () => {
    setScanning(true);
    setError(null);
    setNotice(null);
    setConfirmingId(null);
    setConfirmingBulk(false);
    setSelectedIds(new Set());
    try {
      const res = await scanOrphanLeftovers();
      if (res.cancelled) {
        setNotice("Analyse des résidus annulée.");
      } else {
        setReport(res);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setScanning(false);
    }
  };

  const handleCancelScan = async () => {
    try {
      await cancelOrphanScan();
    } catch {
      // Hors contexte Tauri
    }
  };

  const handleOpen = async (item: OrphanLeftover) => {
    setError(null);
    try {
      await openOrphanLocation(item.id);
    } catch (err) {
      setError(`${item.name} : ${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const handleArchive = async (item: OrphanLeftover) => {
    if (busyIds.has(item.id)) return;
    setBusyIds((prev) => new Set(prev).add(item.id));
    setError(null);
    setNotice(null);
    try {
      const archived = await archiveOrphanLeftover(item.id);
      const archiveFileName = archived.archivePath.split(/[\\/]/).pop() ?? "";
      appendActivityEntry({
        category: "leftovers",
        title: `Archive résidu · ${item.name}`,
        subtitle: `${archived.filesArchived} fichier(s) · ${formatBytes(archived.archiveBytes)}`,
        detail: archived.archivePath,
        status: "done",
        restoreRef: archiveFileName
          ? { kind: "orphan", targetId: archiveFileName }
          : null,
      });
      setNotice(
        `Archive .zip créée pour « ${item.name} » (${archived.filesArchived} fichier(s), ${formatBytes(archived.archiveBytes)}) : ${displayPath(archived.archivePath)}`,
      );
    } catch (err) {
      setError(`${item.name} : ${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setBusyIds((prev) => new Set([...prev].filter((id) => id !== item.id)));
    }
  };

  const handleTrashConfirm = async (item: OrphanLeftover) => {
    if (busyIds.has(item.id)) return;
    setBusyIds((prev) => new Set(prev).add(item.id));
    setError(null);
    setNotice(null);
    try {
      await trashOrphanLeftover(item.id);
      setConfirmingId((prev) => (prev === item.id ? null : prev));
      setSelectedIds((prev) => {
        if (!prev.has(item.id)) return prev;
        const next = new Set(prev);
        next.delete(item.id);
        return next;
      });
      setReport((prev) => {
        if (!prev) return prev;
        const remaining = prev.items.filter((o) => o.id !== item.id);
        return {
          ...prev,
          items: remaining,
          totalBytes: remaining.reduce((acc, o) => acc + o.sizeBytes, 0),
          highConfidenceCount: remaining.filter((o) => o.confidence === "high").length,
        };
      });
      setNotice(
        `« ${item.name} » (${formatBytes(item.sizeBytes)}) a été déplacé vers la Corbeille (réversible).`,
      );
      appendActivityEntry({
        category: "leftovers",
        title: `Résidu vers la Corbeille : ${item.name}`,
        detail: item.path,
        status: "done",
        freedBytes: item.sizeBytes,
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(`${item.name} : ${msg}`);
      appendActivityEntry({
        category: "leftovers",
        title: `Résidu vers la Corbeille : ${item.name}`,
        detail: item.path,
        status: "failed",
        error: msg,
      });
    } finally {
      setBusyIds((prev) => new Set([...prev].filter((id) => id !== item.id)));
    }
  };

  const filteredItems = useMemo(() => {
    if (!report) return [];
    return report.items.filter((item) => {
      if (confidenceFilter !== "all" && item.confidence !== confidenceFilter) return false;
      if (categoryFilter !== "all" && item.category !== categoryFilter) return false;
      return true;
    });
  }, [report, confidenceFilter, categoryFilter]);

  const selectedItems = useMemo(() => {
    if (!report || selectedIds.size === 0) return [];
    return report.items.filter((item) => selectedIds.has(item.id));
  }, [report, selectedIds]);

  const selectedTotalBytes = useMemo(
    () => selectedItems.reduce((acc, item) => acc + item.sizeBytes, 0),
    [selectedItems],
  );

  const selectedSavesCount = useMemo(
    () => selectedItems.filter((item) => item.probableSaves || item.category === "my_games").length,
    [selectedItems],
  );

  const selectedSensitiveCount = useMemo(
    () => selectedItems.filter((item) => item.containsSensitiveFiles).length,
    [selectedItems],
  );

  const filteredSelectedCount = useMemo(
    () => filteredItems.filter((item) => selectedIds.has(item.id)).length,
    [filteredItems, selectedIds],
  );

  const toggleSelectItem = (id: string) => {
    setConfirmingBulk(false);
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) {
        next.delete(id);
      } else {
        next.add(id);
      }
      return next;
    });
  };

  const handleSelectAllFiltered = () => {
    setConfirmingBulk(false);
    setSelectedIds((prev) => {
      const next = new Set(prev);
      for (const item of filteredItems) {
        if (!busyIds.has(item.id)) {
          next.add(item.id);
        }
      }
      return next;
    });
  };

  const handleDeselectAllFiltered = () => {
    setConfirmingBulk(false);
    setSelectedIds((prev) => {
      const next = new Set(prev);
      for (const item of filteredItems) {
        next.delete(item.id);
      }
      return next;
    });
  };

  const handleBulkTrashConfirm = async () => {
    if (bulkBusy || selectedItems.length === 0) return;
    const targets = selectedItems.filter((item) => !busyIds.has(item.id));
    if (targets.length === 0) return;

    setBulkBusy(true);
    setConfirmingBulk(false);
    setConfirmingId(null);
    setError(null);
    setNotice(null);

    let trashedCount = 0;
    let freedBytes = 0;
    const failedMessages: string[] = [];

    try {
      for (const item of targets) {
        setBusyIds((prev) => new Set(prev).add(item.id));
        try {
          await trashOrphanLeftover(item.id);
          trashedCount += 1;
          freedBytes += item.sizeBytes;
          setSelectedIds((prev) => {
            if (!prev.has(item.id)) return prev;
            const next = new Set(prev);
            next.delete(item.id);
            return next;
          });
          setReport((prev) => {
            if (!prev) return prev;
            const remaining = prev.items.filter((o) => o.id !== item.id);
            return {
              ...prev,
              items: remaining,
              totalBytes: remaining.reduce((acc, o) => acc + o.sizeBytes, 0),
              highConfidenceCount: remaining.filter((o) => o.confidence === "high").length,
            };
          });
        } catch (err) {
          failedMessages.push(
            `${item.name} : ${err instanceof Error ? err.message : String(err)}`,
          );
        } finally {
          setBusyIds((prev) => new Set([...prev].filter((id) => id !== item.id)));
        }
      }

      if (trashedCount > 0) {
        setNotice(
          `${trashedCount} dossier(s) envoyé(s) vers la Corbeille (${formatBytes(freedBytes)} libérés, réversible).`,
        );
        appendActivityEntry({
          category: "leftovers",
          title: `Résidus vers la Corbeille (${trashedCount} dossier(s))`,
          status: failedMessages.length > 0 ? "done" : "done",
          freedBytes,
          error: failedMessages.length > 0 ? failedMessages.join(" · ") : null,
        });
      }
      if (failedMessages.length > 0) {
        setError(failedMessages.join(" · "));
        if (trashedCount === 0) {
          appendActivityEntry({
            category: "leftovers",
            title: `Résidus vers la Corbeille (${targets.length} dossier(s))`,
            status: "failed",
            error: failedMessages.join(" · "),
          });
        }
      }
    } finally {
      setBulkBusy(false);
    }
  };

  const displayPath = (path: string) => (privacyMode ? anonymizePathText(path) : path);

  return (
    <div className="mx-auto max-w-7xl space-y-6">
      {/* Header & safety notice */}
      <Card className="p-5">
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div className="space-y-1">
            <div className="flex items-center gap-2">
              <ShieldCheck className="h-4 w-4 text-emerald-400" />
              <h2 className="text-base font-semibold text-white">
                Détecteur de résidus orphelins (Corbeille réversible)
              </h2>
            </div>
            <p className="text-xs text-zinc-400">
              {mac ? (
                <>
                  Analyse <code className="font-mono text-zinc-300">~/Library</code>
                </>
              ) : (
                <>
                  Analyse <code className="font-mono text-zinc-300">%APPDATA%</code>,{" "}
                  <code className="font-mono text-zinc-300">%LOCALAPPDATA%</code>,{" "}
                  <code className="font-mono text-zinc-300">%PROGRAMDATA%</code> et{" "}
                  <code className="font-mono text-zinc-300">Documents\My Games</code>
                </>
              )}{" "}
              en excluant les dossiers système et les applications installées. Tout nettoyage envoie uniquement vers
              la <strong>Corbeille</strong>.
            </p>
          </div>

          <div className="flex items-center gap-2">
            {scanning ? (
              <Button variant="secondary" size="sm" onClick={() => void handleCancelScan()}>
                <X className="h-4 w-4" />
                <span>Annuler</span>
              </Button>
            ) : null}
            <Button
              variant="primary"
              size="sm"
              disabled={scanning || busyIds.size > 0}
              onClick={() => void runScan()}
            >
              <RefreshCw className={`h-4 w-4 ${scanning ? "animate-spin" : ""}`} />
              <span>{scanning ? "Analyse en cours…" : report ? "Relancer l'analyse" : "Analyser les résidus"}</span>
            </Button>
          </div>
        </div>
      </Card>

      {error ? (
        <div className="flex items-start gap-2 rounded-xl border border-rose-500/35 bg-rose-500/10 px-4 py-3 text-xs text-rose-200">
          <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-rose-400" />
          <p>{displayPath(error)}</p>
        </div>
      ) : null}

      {notice ? (
        <div className="flex items-start gap-2 rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-4 py-3 text-xs text-emerald-200">
          <Check className="mt-0.5 h-4 w-4 shrink-0 text-emerald-400" />
          <p>{displayPath(notice)}</p>
        </div>
      ) : null}

      {!report ? (
        <EmptyState
          icon={FolderSearch}
          title="Prêt à rechercher les résidus d'anciennes installations"
          description={
            mac
              ? "Cliquez sur « Analyser les résidus » pour trouver, dans votre Bibliothèque, ce qu'ont laissé des applications absentes de ce Mac. macOS peut vous demander d'autoriser l'accès aux données d'autres apps."
              : "Cliquez sur « Analyser les résidus » pour identifier les dossiers AppData, ProgramData ou My Games qui ne correspondent plus à aucun logiciel ou jeu installé."
          }
          action={
            <Button variant="primary" size="sm" disabled={scanning} onClick={() => void runScan()}>
              <Sparkles className="h-4 w-4" />
              <span>Lancer l&apos;analyse des résidus</span>
            </Button>
          }
        />
      ) : (
        <>
          {/* KPIs */}
          <section className="grid gap-4 sm:grid-cols-3" aria-label="Synthèse des résidus">
            <Card className="p-5">
              <p className="text-xs font-medium text-zinc-400">Résidus détectés</p>
              <p className="mt-2 text-2xl font-semibold text-white tabular-nums">
                {report.items.length}
              </p>
              <p className="mt-1 text-xs text-zinc-500">{mac ? "Seuil minimal : 1 Mo par application" : "Seuil minimal : 1 Mo par dossier"}</p>
            </Card>
            <Card className="p-5">
              <p className="text-xs font-medium text-zinc-400">Espace récupérable potentiel</p>
              <p className="mt-2 text-2xl font-semibold text-amber-300 tabular-nums">
                {formatBytes(report.totalBytes)}
              </p>
              <p className="mt-1 text-xs text-zinc-500">Envoi vers la Corbeille</p>
            </Card>
            <Card className="p-5">
              <p className="text-xs font-medium text-zinc-400">Confiance élevée</p>
              <p className="mt-2 text-2xl font-semibold text-emerald-300 tabular-nums">
                {report.highConfidenceCount}
              </p>
              <p className="mt-1 text-xs text-zinc-500">{mac ? "Identifiant d'une app absente de ce Mac" : "Inactifs ≥ 90 j et sans correspondance"}</p>
            </Card>
          </section>

          {unreadable.length > 0 ? (
            <div className="flex items-start gap-2 rounded-xl border border-amber-500/40 bg-amber-500/10 px-4 py-3 text-xs text-amber-100">
              <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
              <div className="min-w-0 space-y-1">
                <p>
                  Liste partielle. {unreadable.length} dossier(s) illisible(s) : leur taille est inconnue et ils ne
                  sont pas dans la liste.
                  {mac
                    ? " Pour les analyser, autorisez Mokuro dans Réglages Système > Confidentialité et sécurité > Accès complet au disque."
                    : ""}
                </p>
                <details>
                  <summary className="cursor-pointer">Voir les dossiers</summary>
                  <ul className="mt-1 space-y-0.5 break-all font-mono text-[11px]">
                    {unreadable.map((path) => (
                      <li key={path}>{displayPath(path)}</li>
                    ))}
                  </ul>
                </details>
                {mac ? (
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() =>
                      void openFullDiskAccessSettings().catch((err: unknown) =>
                        setError(err instanceof Error ? err.message : String(err)),
                      )
                    }
                  >
                    Ouvrir Réglages Système
                  </Button>
                ) : null}
              </div>
            </div>
          ) : null}

          {/* Filters */}
          <Card className="p-3.5">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-2">
                <div className="inline-flex rounded-lg border border-zinc-800 bg-surface-950/90 p-0.5">
                  {(
                    [
                      { id: "all", label: "Tous" },
                      { id: "high", label: "Élevée" },
                      { id: "medium", label: "Moyenne" },
                      { id: "low", label: "À vérifier" },
                    ] as const
                  ).map((tab) => (
                    <button
                      key={tab.id}
                      type="button"
                      onClick={() => setConfidenceFilter(tab.id)}
                      className={`rounded-md px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer ${
                        confidenceFilter === tab.id
                          ? "bg-indigo-600 text-white"
                          : "text-zinc-400 hover:text-zinc-200"
                      }`}
                    >
                      {tab.label}
                    </button>
                  ))}
                </div>

                <select
                  aria-label="Filtrer par zone"
                  value={categoryFilter}
                  onChange={(e) => setCategoryFilter(e.target.value as "all" | FootprintCategory)}
                  className="h-8 rounded-lg border border-zinc-800 bg-surface-950/90 px-2.5 text-xs text-zinc-200 focus:border-indigo-500/70 focus:outline-none cursor-pointer"
                >
                  <option value="all">Toutes les zones</option>
                  {Object.entries(categoryLabels).map(([category, label]) => (
                    <option key={category} value={category}>
                      {label}
                    </option>
                  ))}
                </select>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                {filteredItems.length > 0 ? (
                  <>
                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={bulkBusy || filteredSelectedCount === filteredItems.length}
                      onClick={handleSelectAllFiltered}
                    >
                      Tout sélectionner
                    </Button>
                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={bulkBusy || filteredSelectedCount === 0}
                      onClick={handleDeselectAllFiltered}
                    >
                      Tout désélectionner
                    </Button>
                  </>
                ) : null}
                <span className="text-xs text-zinc-400 tabular-nums">
                  {filteredItems.length} dossier(s) affiché(s)
                </span>
              </div>
            </div>
          </Card>

          {/* Bulk action bar */}
          {selectedItems.length > 0 ? (
            <Card className="border-indigo-500/40 bg-indigo-500/10 p-4 space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="space-y-1">
                  <p className="text-sm font-semibold text-white tabular-nums">
                    {selectedItems.length} dossier(s) sélectionné(s) · {formatBytes(selectedTotalBytes)} récupérables
                  </p>
                  <div className="flex flex-wrap items-center gap-2 text-xs text-zinc-300">
                    <span>Envoi uniquement vers la Corbeille (réversible).</span>
                    {selectedSavesCount > 0 ? (
                      <Badge tone="amber">
                        {selectedSavesCount} avec sauvegardes probables
                      </Badge>
                    ) : null}
                    {selectedSensitiveCount > 0 ? (
                      <Badge tone="rose">
                        {selectedSensitiveCount} avec fichiers sensibles
                      </Badge>
                    ) : null}
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    variant="secondary"
                    size="sm"
                    disabled={bulkBusy}
                    onClick={() => {
                      setConfirmingBulk(false);
                      setSelectedIds(new Set());
                    }}
                  >
                    Annuler la sélection
                  </Button>
                  <Button
                    variant="danger"
                    size="sm"
                    disabled={bulkBusy}
                    onClick={() => setConfirmingBulk((prev) => !prev)}
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                    <span>
                      {bulkBusy ? "Envoi en cours…" : "Envoyer la sélection à la Corbeille"}
                    </span>
                  </Button>
                </div>
              </div>

              {confirmingBulk ? (
                <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-500/40 bg-amber-500/10 px-4 py-3 text-xs text-amber-100">
                  <div className="flex items-start gap-2 min-w-0 flex-1">
                    <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
                    <p>
                      Confirmer l&apos;envoi de <strong>{selectedItems.length} dossier(s)</strong> (
                      {formatBytes(selectedTotalBytes)}) vers la <strong>Corbeille</strong> ?{" "}
                      {mac
                        ? "Vous pourrez les restaurer depuis le Finder."
                        : "Aucune suppression définitive n'est effectuée."}
                      {selectedSavesCount > 0
                        ? ` Attention : ${selectedSavesCount} dossier(s) contiennent des sauvegardes probables (pensez à les archiver en .zip avant).`
                        : ""}
                      {selectedSensitiveCount > 0
                        ? ` Attention : ${selectedSensitiveCount} dossier(s) contiennent des fichiers sensibles.`
                        : ""}
                    </p>
                  </div>
                  <div className="flex items-center gap-2 shrink-0">
                    <Button
                      variant="danger"
                      size="sm"
                      disabled={bulkBusy}
                      onClick={() => void handleBulkTrashConfirm()}
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                      <span>Confirmer l&apos;envoi groupé (Corbeille)</span>
                    </Button>
                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={bulkBusy}
                      onClick={() => setConfirmingBulk(false)}
                    >
                      Annuler
                    </Button>
                  </div>
                </div>
              ) : null}
            </Card>
          ) : null}

          {/* List */}
          {filteredItems.length === 0 ? (
            <EmptyState
              icon={ShieldCheck}
              title="Aucun résidu orphelin dans ce filtre"
              description={mac ? "Aucun reste d'application à signaler ici." : "Vos dossiers AppData, ProgramData et My Games semblent propres."}
            />
          ) : (
            <div className="space-y-3">
              {filteredItems.map((item) => {
                const conf = CONFIDENCE_META[item.confidence];
                const isConfirming = confirmingId === item.id;
                const isBusy = busyIds.has(item.id);
                const isSelected = selectedIds.has(item.id);

                return (
                  <Card
                    key={item.id}
                    className={`p-4 space-y-3 transition-colors ${
                      isSelected ? "border-indigo-500/50 bg-indigo-500/5" : ""
                    }`}
                  >
                    <div className="flex flex-wrap items-start justify-between gap-3">
                      <div className="flex min-w-0 flex-1 items-start gap-3">
                        <input
                          type="checkbox"
                          aria-label={`Sélectionner ${item.name}`}
                          checked={isSelected}
                          disabled={isBusy || bulkBusy}
                          onChange={() => toggleSelectItem(item.id)}
                          className="mt-1 h-4 w-4 shrink-0 rounded border-zinc-700 bg-surface-950 text-indigo-500 focus:ring-indigo-500 cursor-pointer disabled:cursor-not-allowed disabled:opacity-50"
                        />
                        <div className="min-w-0 flex-1 space-y-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <h3 className="text-sm font-semibold text-white">{item.name}</h3>
                            <Badge tone={conf.tone}>{conf.label}</Badge>
                            <Badge tone="sky">{categoryLabels[item.category] ?? item.category}</Badge>
                            {item.probableSaves || item.category === "my_games" ? (
                              <Badge tone="amber">Sauvegardes probables</Badge>
                            ) : null}
                            {item.containsSensitiveFiles ? (
                              <Badge tone="rose">Fichiers sensibles</Badge>
                            ) : null}
                          </div>
                          <p className="break-all font-mono text-xs text-zinc-400">
                            {displayPath(item.path)}
                          </p>
                          <p className="text-xs text-zinc-500">
                            {displayPath(item.reason)}
                            {item.lastModifiedDate ? ` (modifié le ${item.lastModifiedDate})` : ""}
                          </p>
                        </div>
                      </div>

                      <div className="flex items-center gap-2 shrink-0">
                        <span className="pr-1 text-sm font-semibold text-amber-300 tabular-nums">
                          {formatBytes(item.sizeBytes)}
                        </span>
                        <Button
                          variant="secondary"
                          size="sm"
                          disabled={isBusy}
                          onClick={() => void handleOpen(item)}
                        >
                          <ExternalLink className="h-3.5 w-3.5" />
                          <span>Ouvrir</span>
                        </Button>
                        <Button
                          variant="secondary"
                          size="sm"
                          disabled={isBusy}
                          onClick={() => void handleArchive(item)}
                        >
                          <Archive className="h-3.5 w-3.5" />
                          <span>Archiver (.zip)</span>
                        </Button>
                        <Button
                          variant="danger"
                          size="sm"
                          disabled={isBusy}
                          onClick={() =>
                            setConfirmingId((prev) => (prev === item.id ? null : item.id))
                          }
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                          <span>Corbeille…</span>
                        </Button>
                      </div>
                    </div>

                    {isConfirming ? (
                      <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-500/40 bg-amber-500/10 px-4 py-3 text-xs text-amber-100">
                        <div className="flex items-start gap-2 min-w-0 flex-1">
                          <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
                          <p>
                            Envoyer <strong>{item.name}</strong> ({formatBytes(item.sizeBytes)})
                            vers la <strong>Corbeille</strong> ? {" "}
                            {mac
                              ? "Vous pourrez le restaurer depuis le Finder."
                              : "Cette action est refusée si la Corbeille est désactivée ou trop petite (jamais de suppression définitive)."}
                            {item.probableSaves || item.category === "my_games"
                              ? " Sauvegardes probables : utilisez « Archiver (.zip) » avant si vous souhaitez en garder une copie."
                              : ""}
                          </p>
                        </div>
                        <div className="flex items-center gap-2 shrink-0">
                          <Button
                            variant="danger"
                            size="sm"
                            disabled={isBusy}
                            onClick={() => void handleTrashConfirm(item)}
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                            <span>Confirmer (Corbeille)</span>
                          </Button>
                          <Button
                            variant="secondary"
                            size="sm"
                            disabled={isBusy}
                            onClick={() => setConfirmingId(null)}
                          >
                            Annuler
                          </Button>
                        </div>
                      </div>
                    ) : null}
                  </Card>
                );
              })}
            </div>
          )}
        </>
      )}
    </div>
  );
}
