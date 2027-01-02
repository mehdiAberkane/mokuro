import { useMemo, useState } from "react";
import {
  AlertTriangle,
  Archive,
  CheckCircle2,
  Database,
  FolderOpen,
  RefreshCw,
  RotateCcw,
  Shield,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import type {
  RegistryAuditReport,
  RegistryCleanResult,
  RegistryIssueCategory,
} from "../../types/inventory";
import {
  cleanRegistryEntries,
  openRegistryBackupsDir,
  restoreRegistryBackup,
  scanRegistryAudit,
} from "../../services/inventoryService";
import { useSessionState } from "../../hooks/useSessionState";
import { formatBytes } from "../../utils/format";
import { anonymizePathText } from "../../utils/privacy";
import { appendActivityEntry } from "../../utils/activityJournal";
import { Card } from "../ui/Card";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { EmptyState } from "../ui/EmptyState";

interface RegistryAuditSectionProps {
  privacyMode: boolean;
}

type CategoryFilter = "all" | RegistryIssueCategory;

export function RegistryAuditSection({ privacyMode }: RegistryAuditSectionProps) {
  const [report, setReport] = useSessionState<RegistryAuditReport | null>(
    "registryAudit.report",
    null,
  );
  const [scanning, setScanning] = useState(false);
  const [cleaning, setCleaning] = useState(false);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [categoryFilter, setCategoryFilter] = useState<CategoryFilter>("all");
  const [confirming, setConfirming] = useState(false);
  const [lastResult, setLastResult] = useState<RegistryCleanResult | null>(null);
  const [banner, setBanner] = useState<{ tone: "ok" | "err"; text: string } | null>(null);

  const handleScan = async () => {
    setScanning(true);
    setBanner(null);
    setConfirming(false);
    try {
      const next = await scanRegistryAudit();
      setReport(next);
      // Revue explicite obligatoire : rien n'est pré-coché par défaut.
      setSelectedIds(new Set());
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setBanner({ tone: "err", text: privacyMode ? anonymizePathText(msg) : msg });
    } finally {
      setScanning(false);
    }
  };

  const filteredEntries = useMemo(() => {
    if (!report) return [];
    if (categoryFilter === "all") return report.entries;
    return report.entries.filter((e) => e.category === categoryFilter);
  }, [report, categoryFilter]);

  const toggleId = (id: string) => {
    setConfirming(false);
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const selectAllVisible = () => {
    setConfirming(false);
    setSelectedIds(new Set(filteredEntries.map((e) => e.id)));
  };

  const clearSelection = () => {
    setConfirming(false);
    setSelectedIds(new Set());
  };

  const handleClean = async () => {
    if (selectedIds.size === 0) return;
    setCleaning(true);
    setBanner(null);
    try {
      const result = await cleanRegistryEntries(Array.from(selectedIds));
      setLastResult(result);
      setConfirming(false);
      setSelectedIds(new Set());
      const backupFileName = result.backupPath.split(/[\\/]/).pop() ?? "";
      appendActivityEntry({
        category: "registry",
        title: `Nettoyage Registre Windows (${result.removedCount} entrée(s))`,
        detail: result.backupPath,
        status: result.errors.length > 0 && result.removedCount === 0 ? "failed" : "done",
        error: result.errors.length > 0 ? result.errors.join(" · ") : null,
        restoreRef: backupFileName
          ? { kind: "registry", targetId: backupFileName }
          : null,
      });
      const refreshed = await scanRegistryAudit();
      setReport(refreshed);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setBanner({ tone: "err", text: privacyMode ? anonymizePathText(msg) : msg });
      appendActivityEntry({
        category: "registry",
        title: `Nettoyage Registre Windows (${selectedIds.size} entrée(s))`,
        status: "failed",
        error: msg,
      });
    } finally {
      setCleaning(false);
    }
  };

  const handleOpenBackups = async () => {
    setBanner(null);
    try {
      await openRegistryBackupsDir();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setBanner({ tone: "err", text: privacyMode ? anonymizePathText(msg) : msg });
    }
  };

  const handleRestore = async (fileName: string) => {
    setBanner(null);
    try {
      await restoreRegistryBackup(fileName);
      setBanner({
        tone: "ok",
        text: `Restauration de « ${fileName} » lancée dans l'Éditeur du Registre Windows.`,
      });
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
              <Database className="h-4 w-4 text-indigo-400" />
              Audit prudent du Registre Windows
            </h2>
            <p className="text-xs text-zinc-400">
              Détecte uniquement les entrées manifestement orphelines (Uninstall morts, App Paths
              inexistants, caches Shell) pointant vers un disque fixe monté. Une sauvegarde{" "}
              <code className="text-zinc-300">.reg</code> est créée automatiquement avant toute
              suppression.
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              variant="secondary"
              size="sm"
              onClick={() => void handleOpenBackups()}
            >
              <FolderOpen className="h-3.5 w-3.5" />
              Dossier des sauvegardes .reg
            </Button>
            <Button
              variant="primary"
              size="sm"
              disabled={scanning || cleaning}
              onClick={() => void handleScan()}
            >
              <RefreshCw className={`h-3.5 w-3.5 ${scanning ? "animate-spin" : ""}`} />
              {scanning ? "Audit en cours…" : report ? "Réanalyser" : "Analyser le Registre"}
            </Button>
          </div>
        </div>

        <div className="flex items-start gap-2.5 rounded-xl border border-emerald-500/25 bg-emerald-500/5 px-3.5 py-2.5 text-xs text-emerald-200/90">
          <ShieldCheck className="mt-0.5 h-4 w-4 shrink-0 text-emerald-400" />
          <span>
            Périmètre conservateur : les composants système, paquets MSI, fichiers{" "}
            <code className="text-emerald-100">C:\Windows</code> et lecteurs amovibles ou réseau
            déconnectés sont exclus. Aucune clé n&apos;est pré-cochée.
          </span>
        </div>
      </Card>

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

      {lastResult ? (
        <Card className="border-emerald-500/30 bg-emerald-500/10 p-4 space-y-2 text-xs text-emerald-100">
          <div className="flex items-center gap-2 font-medium">
            <CheckCircle2 className="h-4 w-4 text-emerald-400" />
            <span>
              {lastResult.removedCount} entrée(s) nettoyée(s) avec sauvegarde automatique.
            </span>
          </div>
          <div className="font-mono text-[11px] text-emerald-200/80">
            Sauvegarde .reg :{" "}
            {privacyMode ? anonymizePathText(lastResult.backupPath) : lastResult.backupPath}
          </div>
          {lastResult.errors.length > 0 ? (
            <ul className="list-disc pl-5 text-amber-200">
              {lastResult.errors.map((e, i) => (
                <li key={i}>{privacyMode ? anonymizePathText(e) : e}</li>
              ))}
            </ul>
          ) : null}
        </Card>
      ) : null}

      {!report ? (
        <EmptyState
          icon={Database}
          title="Prêt à auditer le Registre"
          description="Cliquez sur « Analyser le Registre » pour inspecter les entrées Uninstall, App Paths et caches Shell orphelins."
        />
      ) : !report.supported ? (
        <EmptyState
          icon={Database}
          title="Disponible uniquement sous Windows"
          description="L'audit du Registre Windows n'est pas applicable sur ce système d'exploitation."
        />
      ) : (
        <>
          <Card className="p-5 space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-2">
                {(
                  [
                    { id: "all", label: `Toutes (${report.entries.length})` },
                    {
                      id: "uninstall_orphan",
                      label: `Uninstall (${report.entries.filter((e) => e.category === "uninstall_orphan").length})`,
                    },
                    {
                      id: "app_paths_orphan",
                      label: `App Paths (${report.entries.filter((e) => e.category === "app_paths_orphan").length})`,
                    },
                    {
                      id: "mui_cache_orphan",
                      label: `Cache Shell (${report.entries.filter((e) => e.category === "mui_cache_orphan").length})`,
                    },
                  ] as const
                ).map((tab) => (
                  <button
                    key={tab.id}
                    type="button"
                    onClick={() => setCategoryFilter(tab.id)}
                    className={`rounded-lg px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer ${
                      categoryFilter === tab.id
                        ? "bg-indigo-600 text-white"
                        : "bg-surface-950/80 text-zinc-400 hover:text-zinc-200 border border-zinc-800"
                    }`}
                  >
                    {tab.label}
                  </button>
                ))}
              </div>

              <div className="flex flex-wrap items-center gap-2 text-xs text-zinc-500">
                <span>
                  {report.scannedKeys} clés inspectées en {report.durationMs} ms
                </span>
                {filteredEntries.length > 0 ? (
                  <>
                    <Button variant="ghost" size="sm" onClick={selectAllVisible}>
                      Tout cocher
                    </Button>
                    {selectedIds.size > 0 ? (
                      <Button variant="ghost" size="sm" onClick={clearSelection}>
                        Tout décocher
                      </Button>
                    ) : null}
                  </>
                ) : null}
              </div>
            </div>

            {selectedIds.size > 0 ? (
              <div className="rounded-xl border border-amber-500/35 bg-amber-500/10 p-3.5 space-y-2.5">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <span className="text-xs text-amber-100">
                    <strong>{selectedIds.size}</strong> entrée(s) sélectionnée(s) pour nettoyage. Une
                    sauvegarde <code className="text-amber-50">.reg</code> sera générée avant toute
                    suppression.
                  </span>
                  {!confirming ? (
                    <Button
                      variant="primary"
                      size="sm"
                      disabled={cleaning}
                      onClick={() => setConfirming(true)}
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                      Sauvegarder (.reg) et nettoyer
                    </Button>
                  ) : (
                    <div className="flex items-center gap-2">
                      <Button
                        variant="ghost"
                        size="sm"
                        disabled={cleaning}
                        onClick={() => setConfirming(false)}
                      >
                        Annuler
                      </Button>
                      <Button
                        variant="primary"
                        size="sm"
                        disabled={cleaning}
                        onClick={() => void handleClean()}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                        {cleaning ? "Nettoyage…" : "Confirmer le nettoyage"}
                      </Button>
                    </div>
                  )}
                </div>
              </div>
            ) : null}

            {filteredEntries.length === 0 ? (
              <EmptyState
                icon={ShieldCheck}
                title="Aucune clé orpheline détectée"
                description="Le Registre ne présente aucune entrée morte dans ce périmètre."
              />
            ) : (
              <div className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/80 bg-surface-950/40">
                {filteredEntries.map((entry) => {
                  const checked = selectedIds.has(entry.id);
                  const shownTarget = privacyMode
                    ? anonymizePathText(entry.missingTarget)
                    : entry.missingTarget;
                  const shownKey = `${entry.hive}\\${entry.keyPath}`;

                  return (
                    <label
                      key={entry.id}
                      className={`flex items-start gap-3 p-3.5 cursor-pointer transition-colors ${
                        checked ? "bg-indigo-500/10" : "hover:bg-surface-900/50"
                      }`}
                    >
                      <input
                        type="checkbox"
                        checked={checked}
                        disabled={cleaning}
                        aria-label={`Sélectionner ${entry.displayName}`}
                        onChange={() => toggleId(entry.id)}
                        className="mt-1 h-4 w-4 shrink-0 rounded border-zinc-700 bg-surface-900 accent-indigo-500 cursor-pointer"
                      />
                      <div className="min-w-0 flex-1 space-y-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="text-sm font-medium text-zinc-100">
                            {entry.displayName}
                          </span>
                          <Badge tone="neutral">{entry.categoryLabel}</Badge>
                          <Badge tone="neutral">{entry.hive}</Badge>
                          {entry.requiresAdmin ? (
                            <Badge tone="indigo">
                              <Shield className="mr-1 inline h-3 w-3" />
                              Admin / UAC
                            </Badge>
                          ) : null}
                        </div>
                        <div className="truncate font-mono text-[11px] text-zinc-400">
                          Cible absente : {shownTarget}
                        </div>
                        <div className="truncate font-mono text-[11px] text-zinc-500">
                          {shownKey}
                          {entry.valueName
                            ? ` → ${privacyMode ? anonymizePathText(entry.valueName) : entry.valueName}`
                            : ""}
                        </div>
                        <p className="text-xs text-zinc-500">{entry.reason}</p>
                      </div>
                    </label>
                  );
                })}
              </div>
            )}
          </Card>

          {/* Sauvegardes .reg existantes */}
          <Card className="p-5 space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <Archive className="h-4 w-4 text-indigo-400" />
                <h3 className="text-sm font-semibold text-white">
                  Sauvegardes .reg locales ({report.backups.length})
                </h3>
              </div>
              <Button variant="ghost" size="sm" onClick={() => void handleOpenBackups()}>
                <FolderOpen className="h-3.5 w-3.5" />
                Ouvrir le dossier
              </Button>
            </div>

            {report.backups.length === 0 ? (
              <p className="text-xs text-zinc-500">
                Aucune sauvegarde .reg encore créée. Une sauvegarde sera automatiquement enregistrée
                ici lors de votre premier nettoyage.
              </p>
            ) : (
              <div className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/70 bg-surface-950/40">
                {report.backups.map((b) => (
                  <div
                    key={b.fileName}
                    className="flex flex-wrap items-center justify-between gap-3 px-4 py-2.5 text-xs"
                  >
                    <div className="min-w-0 space-y-0.5">
                      <div className="font-mono text-zinc-200">{b.fileName}</div>
                      <div className="text-zinc-500">
                        {formatBytes(b.sizeBytes)}
                        {b.createdAt ? ` · ${b.createdAt}` : ""}
                      </div>
                    </div>
                    <Button
                      variant="secondary"
                      size="sm"
                      onClick={() => void handleRestore(b.fileName)}
                    >
                      <RotateCcw className="h-3.5 w-3.5" />
                      Restaurer (.reg)
                    </Button>
                  </div>
                ))}
              </div>
            )}
          </Card>
        </>
      )}
    </div>
  );
}
