import { useMemo, useState, type FormEvent } from "react";
import {
  AlertTriangle,
  Box,
  CheckCircle2,
  ExternalLink,
  FolderPlus,
  RefreshCw,
  Search,
  ShieldAlert,
  Square,
  Trash2,
  X,
} from "lucide-react";
import type {
  VirtualizationEngine,
  VirtualizationItem,
  VirtualizationReport,
} from "../types/inventory";
import {
  cancelVirtualizationScan,
  deleteVirtualizationItem,
  openVirtualizationLocation,
  scanVirtualization,
} from "../services/inventoryService";
import { openFullDiskAccessSettings } from "../services/fullDiskAccessService";
import { useSessionState } from "../hooks/useSessionState";
import { formatBytes } from "../utils/format";
import { anonymizePathText } from "../utils/privacy";
import { appendActivityEntry } from "../utils/activityJournal";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { EmptyState } from "../components/ui/EmptyState";

interface VirtualizationPageProps {
  privacyMode: boolean;
}

const CUSTOM_DIRS_KEY = "mokuro:virtualization-custom-dirs:v1";
const RECYCLE_BIN_WARNING_BYTES = 4 * 1024 * 1024 * 1024; // 4 Go

const ENGINE_LABELS: Record<VirtualizationEngine, string> = {
  docker: "Docker",
  vmware: "VMware",
  virtualbox: "VirtualBox",
  hyperv_wsl: "Hyper-V / WSL",
  utm: "UTM",
  parallels: "Parallels",
};

function loadCustomDirs(): string[] {
  try {
    const raw = window.localStorage.getItem(CUSTOM_DIRS_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((v): v is string => typeof v === "string" && v.trim().length > 0);
  } catch {
    return [];
  }
}

function saveCustomDirs(dirs: string[]): void {
  try {
    window.localStorage.setItem(CUSTOM_DIRS_KEY, JSON.stringify(dirs));
  } catch {
    // Ignoré
  }
}

export function VirtualizationPage({ privacyMode }: VirtualizationPageProps) {
  const [report, setReport] = useSessionState<VirtualizationReport | null>(
    "virtualization.report",
    null,
  );
  const [customDirs, setCustomDirs] = useState<string[]>(() => loadCustomDirs());
  const [dirInput, setDirInput] = useState("");
  const [scanning, setScanning] = useState(false);
  const [engineFilter, setEngineFilter] = useState<"all" | VirtualizationEngine>("all");
  const [searchQuery, setSearchQuery] = useState("");
  const [confirmingId, setConfirmingId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const safe = (text: string) => (privacyMode ? anonymizePathText(text) : text);

  const handleScan = async (dirsOverride?: string[]) => {
    setScanning(true);
    setError(null);
    setNotice(null);
    setConfirmingId(null);
    try {
      const res = await scanVirtualization(dirsOverride ?? customDirs);
      if (res.cancelled) {
        setNotice("Analyse de virtualisation annulée.");
      } else {
        setReport(res);
      }
    } catch (err) {
      setError(safe(err instanceof Error ? err.message : String(err)));
    } finally {
      setScanning(false);
    }
  };

  const handleCancelScan = async () => {
    try {
      await cancelVirtualizationScan();
    } catch {
      // Hors contexte Tauri
    }
  };

  const handleAddCustomDir = (e: FormEvent) => {
    e.preventDefault();
    const trimmed = dirInput.trim();
    if (!trimmed) return;
    if (customDirs.includes(trimmed)) {
      setDirInput("");
      return;
    }
    const next = [...customDirs, trimmed];
    setCustomDirs(next);
    saveCustomDirs(next);
    setDirInput("");
  };

  const handleRemoveCustomDir = (dir: string) => {
    const next = customDirs.filter((d) => d !== dir);
    setCustomDirs(next);
    saveCustomDirs(next);
  };

  const handleOpen = async (item: VirtualizationItem) => {
    setError(null);
    try {
      await openVirtualizationLocation(item.id);
    } catch (err) {
      setError(safe(`${item.name} : ${err instanceof Error ? err.message : String(err)}`));
    }
  };

  const handleDeleteConfirm = async (item: VirtualizationItem) => {
    if (busyId !== null) return;
    setBusyId(item.id);
    setError(null);
    setNotice(null);
    try {
      const msg = await deleteVirtualizationItem(item.id);
      setConfirmingId(null);
      setReport((prev) => {
        if (!prev) return prev;
        const remaining = prev.items.filter((i) => i.id !== item.id);
        return {
          ...prev,
          items: remaining,
          totalBytes: remaining.reduce((sum, i) => sum + i.sizeBytes, 0),
        };
      });
      setNotice(`${item.name} : ${msg}`);
      appendActivityEntry({
        category: "clean_system",
        title: `Virtualisation supprimée : ${item.name}`,
        subtitle: ENGINE_LABELS[item.engine],
        detail: item.path ?? item.subtitle,
        status: "done",
        freedBytes: item.sizeBytes,
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(safe(`${item.name} : ${msg}`));
      appendActivityEntry({
        category: "clean_system",
        title: `Suppression virtualisation : ${item.name}`,
        subtitle: ENGINE_LABELS[item.engine],
        status: "failed",
        error: msg,
      });
    } finally {
      setBusyId(null);
    }
  };

  const filteredItems = useMemo(() => {
    if (!report) return [];
    const needle = searchQuery.trim().toLowerCase();
    return report.items.filter((item) => {
      if (engineFilter !== "all" && item.engine !== engineFilter) return false;
      if (needle.length > 0) {
        const hay = `${item.name} ${item.subtitle ?? ""} ${ENGINE_LABELS[item.engine]} ${item.path ?? ""}`.toLowerCase();
        if (!hay.includes(needle)) return false;
      }
      return true;
    });
  }, [report, engineFilter, searchQuery]);

  const runningCount = useMemo(
    () => report?.items.filter((i) => i.running).length ?? 0,
    [report],
  );

  const skippedSources = report?.skippedSources ?? [];
  const hasFullDiskAccessSkipped = skippedSources.some(
    (s) => s.reason === "full_disk_access_required",
  );

  const handleOpenFullDiskAccess = async () => {
    setError(null);
    try {
      await openFullDiskAccessSettings();
    } catch (err) {
      setError(safe(err instanceof Error ? err.message : String(err)));
    }
  };

  return (
    <div className="mx-auto max-w-7xl space-y-6">
      {/* Header & custom VM folders */}
      <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="space-y-1">
            <h2 className="flex items-center gap-2 text-base font-semibold text-white">
              <Box className="h-4 w-4 text-indigo-400" />
              Machines virtuelles &amp; Docker
            </h2>
            <p className="text-xs text-zinc-400">
              Recense les VM (VMware, VirtualBox, Hyper-V/WSL, UTM, Parallels) ainsi que vos images
              et conteneurs Docker, avec leur taille sur disque et leur dernière utilisation. Toute
              VM ou conteneur actif est strictement protégé contre la suppression.
            </p>
          </div>
          <div className="flex items-center gap-2">
            {scanning ? (
              <Button variant="secondary" size="sm" onClick={() => void handleCancelScan()}>
                <Square className="h-3.5 w-3.5" />
                Annuler
              </Button>
            ) : null}
            <Button
              variant="primary"
              size="sm"
              disabled={scanning || busyId !== null}
              onClick={() => void handleScan()}
            >
              <RefreshCw className={`h-4 w-4 ${scanning ? "animate-spin" : ""}`} />
              <span>
                {scanning ? "Analyse en cours…" : report ? "Relancer l'analyse" : "Scanner les VM et Docker"}
              </span>
            </Button>
          </div>
        </div>

        {/* Dossiers personnalisés de VM */}
        <div className="rounded-xl border border-zinc-800/80 bg-surface-950/50 p-3.5 space-y-2.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium text-zinc-200">
              Dossiers personnalisés de machines virtuelles
            </span>
            <Badge tone="neutral">{customDirs.length} dossier(s)</Badge>
          </div>
          <form onSubmit={handleAddCustomDir} className="flex flex-wrap gap-2">
            <input
              type="text"
              value={dirInput}
              onChange={(e) => setDirInput(e.target.value)}
              placeholder="Ex. D:\MesVM ou /Volumes/SSD/VMs"
              aria-label="Chemin d'un dossier personnalisé de VM"
              className="h-8 flex-1 min-w-[220px] rounded-lg border border-zinc-800 bg-surface-900 px-3 font-mono text-xs text-zinc-100 placeholder:text-zinc-500"
            />
            <Button type="submit" variant="secondary" size="sm" disabled={!dirInput.trim()}>
              <FolderPlus className="h-3.5 w-3.5" />
              Ajouter
            </Button>
          </form>
          {customDirs.length > 0 ? (
            <div className="flex flex-wrap gap-1.5">
              {customDirs.map((dir) => (
                <span
                  key={dir}
                  className="inline-flex items-center gap-1.5 rounded-full border border-zinc-700 bg-surface-900 px-2.5 py-0.5 font-mono text-[11px] text-zinc-300"
                >
                  {safe(dir)}
                  <button
                    type="button"
                    aria-label={`Retirer ${safe(dir)}`}
                    onClick={() => handleRemoveCustomDir(dir)}
                    className="text-zinc-500 hover:text-white cursor-pointer"
                  >
                    <X className="h-3 w-3" />
                  </button>
                </span>
              ))}
            </div>
          ) : null}
        </div>
      </Card>

      {error ? (
        <div className="flex items-start gap-2 rounded-xl border border-rose-500/35 bg-rose-500/10 px-4 py-3 text-xs text-rose-200">
          <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-rose-400" />
          <p>{error}</p>
        </div>
      ) : null}

      {notice ? (
        <div className="flex items-start gap-2 rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-4 py-3 text-xs text-emerald-200">
          <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-emerald-400" />
          <p>{notice}</p>
        </div>
      ) : null}

      {!report ? (
        <EmptyState
          icon={Box}
          title="Prêt à inventorier vos VM et images Docker"
          description="Cliquez sur « Scanner les VM et Docker » pour mesurer l'espace occupé par VMware, VirtualBox, Hyper-V/WSL, UTM, Parallels et Docker."
          action={
            <Button variant="primary" size="sm" disabled={scanning} onClick={() => void handleScan()}>
              <RefreshCw className="h-4 w-4" />
              Scanner maintenant
            </Button>
          }
        />
      ) : (
        <>
          {/* KPIs */}
          <section className="grid gap-4 sm:grid-cols-3" aria-label="Synthèse virtualisation">
            <Card className="p-5">
              <p className="text-xs font-medium text-zinc-400">VM &amp; ressources détectées</p>
              <p className="mt-2 text-2xl font-semibold text-white tabular-nums">
                {report.items.length}
              </p>
              <p className="mt-1 text-xs text-zinc-500">
                {runningCount > 0 ? `${runningCount} actif(s) (protégé(s))` : "Aucun élément actif"}
              </p>
            </Card>
            <Card className="p-5">
              <p className="text-xs font-medium text-zinc-400">Espace total occupé</p>
              <p className="mt-2 text-2xl font-semibold text-amber-300 tabular-nums">
                {formatBytes(report.totalBytes)}
              </p>
              <p className="mt-1 text-xs text-zinc-500">Disques VM + images/conteneurs Docker</p>
            </Card>
            <Card className="p-5">
              <p className="text-xs font-medium text-zinc-400">État Docker</p>
              <p className="mt-2 text-lg font-semibold text-white">
                {report.docker.daemonRunning
                  ? "Actif"
                  : report.docker.installed
                    ? report.docker.cliAvailable === false
                      ? "CLI introuvable"
                      : "Éteint"
                    : "Non détecté"}
              </p>
              <p className="mt-1 text-xs text-zinc-500">
                {report.docker.diskSizeBytes
                  ? `Disque Docker : ${formatBytes(report.docker.diskSizeBytes)}`
                  : report.docker.note ?? "—"}
              </p>
            </Card>
          </section>

          {skippedSources.length > 0 ? (
            <div className="rounded-xl border border-amber-500/35 bg-amber-500/10 px-4 py-3 text-xs text-amber-100 space-y-2">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="flex items-start gap-2 min-w-0 flex-1">
                  <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
                  <div className="space-y-1">
                    <p className="font-semibold">
                      Sources non lues ({skippedSources.length})
                    </p>
                    <p className="text-amber-100/90">
                      {hasFullDiskAccessSkipped
                        ? "Certains dossiers protégés par macOS n'ont pas été lus sans l'accès complet au disque."
                        : "Certains dossiers de machines virtuelles n'ont pas pu être lus."}
                    </p>
                  </div>
                </div>
                {hasFullDiskAccessSkipped ? (
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => void handleOpenFullDiskAccess()}
                  >
                    Ouvrir Réglages Système
                  </Button>
                ) : null}
              </div>
              <ul className="space-y-1 pl-6 list-disc text-amber-100/90">
                {skippedSources.map((source) => (
                  <li key={`${source.label}:${source.path}`}>
                    <span className="font-medium text-amber-50">{source.label}</span> —{" "}
                    {source.detail}{" "}
                    <span className="font-mono text-[11px] text-amber-200/75 break-all">
                      ({safe(source.path)})
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          ) : null}

          {report.docker.note ? (
            <div className="flex items-start gap-2 rounded-xl border border-amber-500/35 bg-amber-500/10 px-4 py-3 text-xs text-amber-100">
              <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
              <p>{report.docker.note}</p>
            </div>
          ) : null}

          {/* Filters */}
          <Card className="p-3.5">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-2">
                <select
                  aria-label="Filtrer par moteur"
                  value={engineFilter}
                  onChange={(e) => setEngineFilter(e.target.value as "all" | VirtualizationEngine)}
                  className="h-8 rounded-lg border border-zinc-800 bg-surface-950/90 px-2.5 text-xs text-zinc-200 cursor-pointer"
                >
                  <option value="all">Tous les moteurs</option>
                  {(Object.entries(ENGINE_LABELS) as [VirtualizationEngine, string][]).map(
                    ([id, label]) => (
                      <option key={id} value={id}>
                        {label}
                      </option>
                    ),
                  )}
                </select>
                <div className="relative min-w-[200px]">
                  <Search className="pointer-events-none absolute left-2.5 top-2 h-3.5 w-3.5 text-zinc-500" />
                  <input
                    type="search"
                    aria-label="Rechercher une VM ou image"
                    value={searchQuery}
                    onChange={(e) => setSearchQuery(e.target.value)}
                    placeholder="Rechercher une VM ou image…"
                    className="h-8 w-full rounded-lg border border-zinc-800 bg-surface-950/90 pl-8 pr-3 text-xs text-zinc-200 placeholder:text-zinc-500"
                  />
                </div>
              </div>
              <span className="text-xs text-zinc-400 tabular-nums">
                {filteredItems.length} élément(s) affiché(s)
              </span>
            </div>
          </Card>

          {/* Items list */}
          {filteredItems.length === 0 ? (
            <EmptyState
              icon={Box}
              title={
                skippedSources.length > 0 && report.items.length === 0
                  ? "Aucune VM lue dans les dossiers accessibles"
                  : "Aucune VM ou image dans ce filtre"
              }
              description={
                skippedSources.length > 0 && report.items.length === 0
                  ? "Certaines sources protégées n'ont pas été lues (voir la liste ci-dessus). Accordez l'accès complet au disque ou ajoutez un dossier personnalisé."
                  : "Ajoutez un dossier personnalisé de VM ci-dessus ou démarrez Docker Desktop si vous utilisez des conteneurs."
              }
            />
          ) : (
            <div className="space-y-3">
              {filteredItems.map((item) => {
                const isConfirming = confirmingId === item.id;
                const isBusy = busyId === item.id;
                const largeTrashWarning =
                  item.deleteMode === "trash" && item.sizeBytes >= RECYCLE_BIN_WARNING_BYTES;

                return (
                  <Card key={item.id} className="p-4 space-y-3">
                    <div className="flex flex-wrap items-start justify-between gap-3">
                      <div className="min-w-0 flex-1 space-y-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <h3 className="text-sm font-semibold text-white">{item.name}</h3>
                          <Badge tone="sky">{ENGINE_LABELS[item.engine]}</Badge>
                          <Badge tone={item.running ? "amber" : "emerald"}>
                            {item.running ? "Actif" : "Arrêté"}
                          </Badge>
                        </div>
                        {item.subtitle ? (
                          <p className="text-xs text-zinc-400">{item.subtitle}</p>
                        ) : null}
                        {item.path ? (
                          <p className="break-all font-mono text-[11px] text-zinc-500">
                            {safe(item.path)}
                          </p>
                        ) : null}
                        <p className="text-xs text-zinc-500">
                          Dernière utilisation : {item.lastUsedDate ?? "Inconnue"}
                          {item.runningReason ? ` · ${item.runningReason}` : ""}
                        </p>
                      </div>

                      <div className="flex items-center gap-2 shrink-0">
                        <span className="pr-1 text-sm font-semibold text-amber-300 tabular-nums">
                          {formatBytes(item.sizeBytes)}
                        </span>
                        {item.canOpenLocation ? (
                          <Button
                            variant="secondary"
                            size="sm"
                            disabled={isBusy}
                            onClick={() => void handleOpen(item)}
                          >
                            <ExternalLink className="h-3.5 w-3.5" />
                            Ouvrir
                          </Button>
                        ) : null}
                        <Button
                          variant="danger"
                          size="sm"
                          disabled={!item.canDelete || isBusy || busyId !== null}
                          title={item.runningReason ?? undefined}
                          onClick={() =>
                            setConfirmingId((prev) => (prev === item.id ? null : item.id))
                          }
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                          <span>Supprimer…</span>
                        </Button>
                      </div>
                    </div>

                    {isConfirming ? (
                      <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-500/40 bg-amber-500/10 px-4 py-3 text-xs text-amber-100">
                        <div className="flex items-start gap-2 min-w-0 flex-1">
                          <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
                          <p>
                            Confirmer la suppression de <strong>{item.name}</strong> (
                            {formatBytes(item.sizeBytes)}) ?{" "}
                            {item.deleteMode === "trash"
                              ? "Le dossier sera déplacé vers la Corbeille."
                              : "Cette ressource Docker sera supprimée définitivement."}
                            {largeTrashWarning
                              ? " Attention : sa taille dépasse 4 Go et peut excéder la capacité de la Corbeille."
                              : ""}
                          </p>
                        </div>
                        <div className="flex items-center gap-2 shrink-0">
                          <Button
                            variant="danger"
                            size="sm"
                            disabled={isBusy}
                            onClick={() => void handleDeleteConfirm(item)}
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                            Confirmer la suppression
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
