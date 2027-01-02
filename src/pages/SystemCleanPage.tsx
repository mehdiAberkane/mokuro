import { useMemo, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Database,
  Eraser,
  Folder,
  File as FileIcon,
  Globe,
  History,
  RefreshCw,
  ShieldAlert,
  Terminal,
  Trash2,
} from "lucide-react";
import type {
  CleanCategorySummary,
  SystemCleanExecutionReport,
  SystemCleanReport,
} from "../types/inventory";
import { executeSystemClean, scanSystemClean } from "../services/inventoryService";
import { useSessionState } from "../hooks/useSessionState";
import { formatBytes } from "../utils/format";
import { anonymizePathText } from "../utils/privacy";
import { appendActivityEntry } from "../utils/activityJournal";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { EmptyState } from "../components/ui/EmptyState";
import { BrowserCleanSection } from "../components/clean/BrowserCleanSection";
import { RegistryAuditSection } from "../components/clean/RegistryAuditSection";
import { RestorePointsSection } from "../components/clean/RestorePointsSection";
import { isMacPlatform } from "../utils/platform";

interface SystemCleanPageProps {
  privacyMode: boolean;
}

export function SystemCleanPage({ privacyMode }: SystemCleanPageProps) {
  const [activeTab, setActiveTab] = useState<"system" | "browsers" | "registry" | "restore">(
    "system",
  );
  const [report, setReport] = useSessionState<SystemCleanReport | null>(
    "systemClean.report",
    null,
  );
  const [scanning, setScanning] = useState(false);
  const [cleaning, setCleaning] = useState(false);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [expandedIds, setExpandedIds] = useState<Set<string>>(() => new Set());
  const [confirming, setConfirming] = useState(false);
  const [lastExecution, setLastExecution] = useState<SystemCleanExecutionReport | null>(null);
  const [error, setError] = useState<string | null>(null);

  const handleScan = async () => {
    setScanning(true);
    setError(null);
    setConfirming(false);
    try {
      const next = await scanSystemClean();
      setReport(next);
      setSelectedIds(
        new Set(
          next.categories
            .filter((c) => c.defaultSelected && c.available && c.sizeBytes > 0)
            .map((c) => c.id),
        ),
      );
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(privacyMode ? anonymizePathText(msg) : msg);
    } finally {
      setScanning(false);
    }
  };

  const selectedCategories = useMemo(() => {
    if (!report) return [];
    return report.categories.filter((c) => selectedIds.has(c.id));
  }, [report, selectedIds]);

  const selectedBytes = useMemo(
    () => selectedCategories.reduce((sum, c) => sum + c.sizeBytes, 0),
    [selectedCategories],
  );

  const toggleCategory = (id: string) => {
    setConfirming(false);
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const toggleExpanded = (id: string) => {
    setExpandedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const handleExecuteClean = async () => {
    if (selectedCategories.length === 0) return;
    setCleaning(true);
    setError(null);
    try {
      const ids = selectedCategories.map((c) => c.id);
      const labels = selectedCategories.map((c) => c.label).join(", ");
      const exec = await executeSystemClean(ids);
      setLastExecution(exec);
      setConfirming(false);
      const itemErrors = exec.results.filter((r) => r.error).map((r) => `${r.label} : ${r.error}`);
      appendActivityEntry({
        category: "clean_system",
        title: `Nettoyage système (${ids.length} catégorie(s))`,
        subtitle: labels,
        detail: `${exec.totalRemovedCount} fichier(s) supprimé(s)${exec.totalSkippedCount > 0 ? `, ${exec.totalSkippedCount} ignoré(s)` : ""}`,
        status: itemErrors.length > 0 && exec.totalRemovedCount === 0 ? "failed" : "done",
        freedBytes: exec.totalFreedBytes,
        error: itemErrors.length > 0 ? itemErrors.join(" · ") : null,
      });
      // Rescanne automatiquement pour refléter l'espace restant réel.
      const refreshed = await scanSystemClean();
      setReport(refreshed);
      setSelectedIds(new Set());
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(privacyMode ? anonymizePathText(msg) : msg);
      appendActivityEntry({
        category: "clean_system",
        title: `Nettoyage système (${selectedCategories.length} catégorie(s))`,
        status: "failed",
        error: msg,
      });
    } finally {
      setCleaning(false);
    }
  };

  const systemCategories = useMemo(
    () => (report ? report.categories.filter((c) => c.group === "system") : []),
    [report],
  );
  const devCategories = useMemo(
    () => (report ? report.categories.filter((c) => c.group === "dev") : []),
    [report],
  );

  const renderCategoryList = (
    title: string,
    icon: React.ReactNode,
    list: CleanCategorySummary[],
  ) => {
    if (list.length === 0) return null;
    return (
      <Card className="p-5 space-y-3">
        <h3 className="flex items-center gap-2 text-sm font-semibold text-white">
          {icon}
          {title}
        </h3>
        <div className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/80 bg-surface-950/40">
          {list.map((cat) => {
            const checked = selectedIds.has(cat.id);
            const expanded = expandedIds.has(cat.id);
            const disabled = !cat.available || (cat.sizeBytes === 0 && cat.fileCount === 0);
            const safePath = privacyMode ? anonymizePathText(cat.path) : cat.path;

            return (
              <div
                key={cat.id}
                className={`p-4 space-y-2 transition-colors ${
                  checked ? "bg-indigo-500/10" : ""
                }`}
              >
                <div className="flex items-start gap-3">
                  <input
                    type="checkbox"
                    checked={checked}
                    disabled={disabled || cleaning}
                    aria-label={`Sélectionner ${cat.label}`}
                    onChange={() => toggleCategory(cat.id)}
                    className="mt-1 h-4 w-4 shrink-0 rounded border-zinc-700 bg-surface-900 accent-indigo-500 cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed"
                  />
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-2 min-w-0">
                        <span className="font-medium text-zinc-100">{cat.label}</span>
                        {cat.requiresAdmin ? (
                          <Badge tone="amber" className="gap-1">
                            <ShieldAlert className="h-3 w-3" />
                            Droits admin
                          </Badge>
                        ) : null}
                        {!cat.available ? (
                          <Badge tone="neutral">Absent</Badge>
                        ) : cat.sizeBytes === 0 && cat.fileCount === 0 ? (
                          <Badge tone="emerald">Déjà propre</Badge>
                        ) : (
                          <span className="text-xs tabular-nums text-zinc-500">
                            {cat.fileCount.toLocaleString("fr-FR")} fichier(s)
                          </span>
                        )}
                      </div>
                      <span className="font-semibold tabular-nums text-sm text-zinc-100">
                        {formatBytes(cat.sizeBytes)}
                      </span>
                    </div>
                    <p className="text-xs text-zinc-400">{cat.description}</p>
                    <p className="truncate font-mono text-[11px] text-zinc-500">{safePath}</p>

                    {cat.sampleEntries.length > 0 ? (
                      <div className="pt-1">
                        <button
                          type="button"
                          onClick={() => toggleExpanded(cat.id)}
                          className="inline-flex items-center gap-1 text-[11px] text-indigo-300 hover:text-indigo-200 cursor-pointer"
                        >
                          {expanded ? (
                            <ChevronDown className="h-3 w-3" />
                          ) : (
                            <ChevronRight className="h-3 w-3" />
                          )}
                          Aperçu des {cat.sampleEntries.length} plus gros éléments
                        </button>
                        {expanded ? (
                          <ul className="mt-1.5 space-y-1 rounded-lg border border-zinc-800/80 bg-surface-900/70 p-2.5 text-[11px]">
                            {cat.sampleEntries.map((sample) => (
                              <li
                                key={`${cat.id}-${sample.name}`}
                                className="flex items-center justify-between gap-2 text-zinc-300"
                              >
                                <span className="flex items-center gap-1.5 truncate font-mono">
                                  {sample.isDir ? (
                                    <Folder className="h-3 w-3 shrink-0 text-amber-400" />
                                  ) : (
                                    <FileIcon className="h-3 w-3 shrink-0 text-zinc-500" />
                                  )}
                                  <span className="truncate">{sample.name}</span>
                                </span>
                                <span className="shrink-0 tabular-nums text-zinc-400">
                                  {formatBytes(sample.sizeBytes)}
                                </span>
                              </li>
                            ))}
                          </ul>
                        ) : null}
                      </div>
                    ) : null}
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      </Card>
    );
  };

  return (
    <div className="mx-auto max-w-7xl space-y-6">
      <div
        role="tablist"
        aria-label="Catégories de nettoyage"
        className="inline-flex rounded-xl border border-zinc-800/80 bg-surface-900 p-1"
      >
        <button
          type="button"
          role="tab"
          aria-selected={activeTab === "system"}
          onClick={() => setActiveTab("system")}
          className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-2 text-xs font-medium transition-colors cursor-pointer ${
            activeTab === "system"
              ? "bg-indigo-600 text-white"
              : "text-zinc-400 hover:text-zinc-100"
          }`}
        >
          <Eraser className="h-3.5 w-3.5" />
          Système &amp; caches
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={activeTab === "browsers"}
          onClick={() => setActiveTab("browsers")}
          className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-2 text-xs font-medium transition-colors cursor-pointer ${
            activeTab === "browsers"
              ? "bg-indigo-600 text-white"
              : "text-zinc-400 hover:text-zinc-100"
          }`}
        >
          <Globe className="h-3.5 w-3.5" />
          Navigateurs
        </button>
        {!isMacPlatform() ? (
          <>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "registry"}
              onClick={() => setActiveTab("registry")}
              className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-2 text-xs font-medium transition-colors cursor-pointer ${
                activeTab === "registry"
                  ? "bg-indigo-600 text-white"
                  : "text-zinc-400 hover:text-zinc-100"
              }`}
            >
              <Database className="h-3.5 w-3.5" />
              Registre Windows
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "restore"}
              onClick={() => setActiveTab("restore")}
              className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-2 text-xs font-medium transition-colors cursor-pointer ${
                activeTab === "restore"
                  ? "bg-indigo-600 text-white"
                  : "text-zinc-400 hover:text-zinc-100"
              }`}
            >
              <History className="h-3.5 w-3.5" />
              Points de restauration
            </button>
          </>
        ) : null}
      </div>

      {activeTab === "browsers" ? (
        <BrowserCleanSection privacyMode={privacyMode} />
      ) : activeTab === "registry" ? (
        <RegistryAuditSection privacyMode={privacyMode} />
      ) : activeTab === "restore" ? (
        <RestorePointsSection privacyMode={privacyMode} />
      ) : (
        <>
          <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="space-y-1">
            <h2 className="flex items-center gap-2 text-base font-semibold text-white">
              <Eraser className="h-4 w-4 text-indigo-400" />
              Nettoyage système &amp; caches
            </h2>
            <p className="text-xs text-zinc-400">
              Liste blanche stricte de dossiers temporaires et caches reconstructibles. Les fichiers
              en cours d&apos;utilisation sont ignorés automatiquement sans interrompre le nettoyage.
            </p>
          </div>
          <Button
            variant="primary"
            size="sm"
            disabled={scanning || cleaning}
            onClick={() => void handleScan()}
          >
            <RefreshCw className={`h-3.5 w-3.5 ${scanning ? "animate-spin" : ""}`} />
            {scanning ? "Analyse en cours…" : report ? "Réanalyser" : "Analyser les caches"}
          </Button>
        </div>

        {report ? (
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-800/80 bg-surface-950/60 px-4 py-3 text-xs">
            <div className="space-y-0.5">
              <p className="text-zinc-300">
                Total analysé :{" "}
                <strong className="text-zinc-100 tabular-nums">
                  {formatBytes(report.totalBytes)}
                </strong>{" "}
                ({report.totalFiles.toLocaleString("fr-FR")} fichiers)
              </p>
              <p className="text-zinc-400">
                Sélectionné pour nettoyage :{" "}
                <strong className="text-sm font-semibold text-white tabular-nums">
                  {formatBytes(selectedBytes)}
                </strong>{" "}
                ({selectedCategories.length} catégorie(s))
              </p>
            </div>

            {confirming ? (
              <div className="flex flex-wrap items-center gap-2 rounded-lg border border-amber-500/35 bg-amber-500/10 px-3 py-2 text-amber-100">
                <AlertTriangle className="h-4 w-4 shrink-0 text-amber-400" />
                <span>
                  Nettoyer {selectedCategories.length} catégorie(s) ({formatBytes(selectedBytes)}) ?
                </span>
                <Button
                  variant="danger"
                  size="sm"
                  disabled={cleaning}
                  onClick={() => void handleExecuteClean()}
                >
                  {cleaning ? (
                    <RefreshCw className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Trash2 className="h-3.5 w-3.5" />
                  )}
                  Confirmer le nettoyage
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  disabled={cleaning}
                  onClick={() => setConfirming(false)}
                >
                  Annuler
                </Button>
              </div>
            ) : (
              <Button
                variant="danger"
                size="sm"
                disabled={selectedCategories.length === 0 || cleaning}
                onClick={() => setConfirming(true)}
              >
                <Trash2 className="h-3.5 w-3.5" />
                Nettoyer la sélection ({formatBytes(selectedBytes)})
              </Button>
            )}
          </div>
        ) : null}

        {report?.runningAsAdmin ? (
          <div className="flex items-start gap-2 rounded-xl border border-amber-500/35 bg-amber-500/10 px-4 py-2.5 text-xs text-amber-100">
            <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
            <p>
              <strong>Mode administrateur détecté :</strong> par sécurité, le nettoyage de{" "}
              <code>Windows\Temp</code> est limité aux fichiers directs (sans descente dans les
              sous-dossiers).
            </p>
          </div>
        ) : null}

        {lastExecution ? (
          <div className="rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-4 py-3 text-xs text-emerald-100 space-y-1">
            <p className="flex items-center gap-2 font-medium text-sm">
              <CheckCircle2 className="h-4 w-4 text-emerald-400" />
              Nettoyage terminé : {formatBytes(lastExecution.totalFreedBytes)} libérés (
              {lastExecution.totalRemovedCount.toLocaleString("fr-FR")} fichier(s) supprimé(s)
              {lastExecution.totalSkippedCount > 0
                ? `, ${lastExecution.totalSkippedCount} ignoré(s) car verrouillé(s) ou protégé(s)`
                : ""}
              ).
            </p>
            {lastExecution.results
              .filter((r) => r.error)
              .map((r) => (
                <p key={r.id} className="text-amber-200">
                  {r.label} : {privacyMode ? anonymizePathText(r.error ?? "") : r.error}
                </p>
              ))}
          </div>
        ) : null}

        {error ? (
          <div className="rounded-xl border border-rose-500/35 bg-rose-500/10 px-4 py-3 text-xs text-rose-100">
            {error}
          </div>
        ) : null}
      </Card>

      {!report ? (
        <EmptyState
          icon={Eraser}
          title="Prêt à analyser les fichiers temporaires et caches"
          description="Cliquez sur « Analyser les caches » pour calculer l'espace récupérable par catégorie (fichiers temporaires, miniatures, rapports, Corbeille et caches dev) avant toute suppression."
        />
      ) : (
        <>
          {renderCategoryList(
            "Système & fichiers temporaires",
            <Eraser className="h-4 w-4 text-indigo-400" />,
            systemCategories,
          )}
          {renderCategoryList(
            "Caches développeur (optionnels)",
            <Terminal className="h-4 w-4 text-sky-400" />,
            devCategories,
          )}
        </>
      )}
        </>
      )}
    </div>
  );
}
