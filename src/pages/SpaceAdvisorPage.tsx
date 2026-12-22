import { useMemo, useState } from "react";
import {
  AlertTriangle,
  Check,
  Copy,
  FolderSearch,
  HardDrive,
  Info,
  Layers,
  ListChecks,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  Trash2,
} from "lucide-react";
import type { DriveVolumeInfo, InstalledItem, OrphanLeftover } from "../types/inventory";
import { scanOrphanLeftovers, trashOrphanLeftover } from "../services/inventoryService";
import { useSessionState } from "../hooks/useSessionState";
import { buildSpaceAdvice, pickSuggestionsForGoal } from "../utils/spaceAdvisor";
import { anonymizePathText } from "../utils/privacy";
import { formatBytes, formatSourceLabel } from "../utils/format";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { EmptyState } from "../components/ui/EmptyState";

interface SpaceAdvisorPageProps {
  items: InstalledItem[];
  drives: DriveVolumeInfo[];
  privacyMode: boolean;
  onSelectItem: (item: InstalledItem) => void;
  onBatchUninstall: (items: InstalledItem[]) => void;
}

const GB = 1024 * 1024 * 1024;
const GOAL_PRESETS_GB = [10, 25, 50, 100];

export function SpaceAdvisorPage({
  items,
  drives,
  privacyMode,
  onSelectItem,
  onBatchUninstall,
}: SpaceAdvisorPageProps) {
  const [targetDrive, setTargetDrive] = useState<"all" | string>("all");
  const [goalGb, setGoalGb] = useState<number>(25);
  const [dormantDays, setDormantDays] = useState<number>(90);
  const [orphans, setOrphans] = useSessionState<OrphanLeftover[]>("spaceAdvisor.orphans", []);
  const [orphansScanned, setOrphansScanned] = useSessionState("spaceAdvisor.scanned", false);
  const [scanningOrphans, setScanningOrphans] = useState(false);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [confirmTrash, setConfirmTrash] = useState(false);
  const [trashing, setTrashing] = useState(false);
  const [feedback, setFeedback] = useState<{ tone: "emerald" | "rose"; message: string } | null>(
    null,
  );

  const availableDrives = useMemo(() => {
    const set = new Set<string>();
    for (const d of drives) set.add(d.drive);
    for (const i of items) {
      if (i.drive) set.add(i.drive);
    }
    return Array.from(set).sort();
  }, [drives, items]);

  const advice = useMemo(
    () =>
      buildSpaceAdvice({
        items,
        orphans,
        targetDrive,
        dormantThresholdDays: dormantDays,
      }),
    [items, orphans, targetDrive, dormantDays],
  );

  const selectedSuggestions = useMemo(
    () => advice.suggestions.filter((s) => selectedIds.has(s.id)),
    [advice.suggestions, selectedIds],
  );

  const selectedItems = useMemo(
    () =>
      selectedSuggestions
        .map((s) => s.item)
        .filter((item): item is InstalledItem => Boolean(item)),
    [selectedSuggestions],
  );

  const selectedOrphans = useMemo(
    () =>
      selectedSuggestions
        .map((s) => s.orphan)
        .filter((orphan): orphan is OrphanLeftover => Boolean(orphan)),
    [selectedSuggestions],
  );

  const selectedBytes = useMemo(
    () => selectedSuggestions.reduce((sum, s) => sum + s.sizeBytes, 0),
    [selectedSuggestions],
  );

  const goalBytes = Math.max(0, goalGb) * GB;
  const progressPct =
    goalBytes > 0 ? Math.min(100, Math.round((selectedBytes / goalBytes) * 100)) : 0;

  const toggleSuggestion = (id: string) => {
    setConfirmTrash(false);
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const handleAutoPick = () => {
    setConfirmTrash(false);
    setSelectedIds(pickSuggestionsForGoal(advice.suggestions, goalBytes));
  };

  const handleScanOrphans = async () => {
    setScanningOrphans(true);
    setFeedback(null);
    try {
      const report = await scanOrphanLeftovers();
      if (!report.cancelled) {
        setOrphans(report.items);
        setOrphansScanned(true);
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setFeedback({ tone: "rose", message: privacyMode ? anonymizePathText(msg) : msg });
    } finally {
      setScanningOrphans(false);
    }
  };

  const handleTrashSelectedOrphans = async () => {
    if (selectedOrphans.length === 0) return;
    setTrashing(true);
    setFeedback(null);
    let trashedCount = 0;
    let freedBytes = 0;
    const trashedIds = new Set<string>();
    const errors: string[] = [];

    for (const orphan of selectedOrphans) {
      try {
        await trashOrphanLeftover(orphan.id);
        trashedCount += 1;
        freedBytes += orphan.sizeBytes;
        trashedIds.add(orphan.id);
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        errors.push(`${orphan.name} : ${privacyMode ? anonymizePathText(msg) : msg}`);
      }
    }

    if (trashedIds.size > 0) {
      setOrphans((prev) => prev.filter((o) => !trashedIds.has(o.id)));
      setSelectedIds((prev) => {
        const next = new Set(prev);
        for (const id of trashedIds) next.delete(`orphan:${id}`);
        return next;
      });
    }

    setConfirmTrash(false);
    setTrashing(false);

    if (errors.length > 0) {
      setFeedback({
        tone: "rose",
        message: `${trashedCount} élément(s) mis à la Corbeille ; erreurs : ${errors.join(" ; ")}`,
      });
    } else {
      setFeedback({
        tone: "emerald",
        message: `${trashedCount} élément(s) envoyé(s) dans la Corbeille (${formatBytes(freedBytes)} récupérables).`,
      });
    }
  };

  return (
    <div className="mx-auto max-w-7xl space-y-6">
      {/* Objectif utilisateur & barre de progression */}
      <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="space-y-1">
            <h2 className="flex items-center gap-2 text-base font-semibold text-white">
              <Sparkles className="h-4 w-4 text-indigo-400" />
              Assistant « Libérer de l&apos;espace »
            </h2>
            <p className="text-xs text-zinc-400">
              Suggestions classées par risque et gain. Les éléments d&apos;usage inconnu et les
              sauvegardes de jeux sont toujours exclus.
            </p>
          </div>
          <Button
            variant="secondary"
            size="sm"
            disabled={scanningOrphans}
            onClick={() => void handleScanOrphans()}
          >
            <FolderSearch className="h-3.5 w-3.5" />
            {scanningOrphans
              ? "Analyse des caches & résidus…"
              : orphansScanned
                ? "Réanalyser caches & résidus"
                : "Inclure caches & résidus"}
          </Button>
        </div>

        <div className="grid gap-4 md:grid-cols-3">
          <label className="space-y-1.5 text-xs text-zinc-400">
            <span className="flex items-center gap-1.5 font-medium text-zinc-300">
              <HardDrive className="h-3.5 w-3.5 text-sky-400" />
              Volume cible
            </span>
            <select
              aria-label="Volume cible"
              value={targetDrive}
              onChange={(e) => setTargetDrive(e.target.value)}
              className="h-9 w-full rounded-lg border border-zinc-800 bg-surface-950 px-3 text-sm text-zinc-100"
            >
              <option value="all">Tous les volumes</option>
              {availableDrives.map((d) => (
                <option key={d} value={d}>
                  Disque {d}
                </option>
              ))}
            </select>
          </label>

          <div className="space-y-1.5 text-xs text-zinc-400">
            <label htmlFor="space-goal-gb" className="block font-medium text-zinc-300">
              Objectif à libérer (Go)
            </label>
            <div className="flex items-center gap-2">
              <input
                id="space-goal-gb"
                type="number"
                min={1}
                max={10000}
                value={goalGb}
                onChange={(e) => setGoalGb(Math.max(1, Number(e.target.value) || 0))}
                className="h-9 w-24 rounded-lg border border-zinc-800 bg-surface-950 px-3 text-sm tabular-nums text-zinc-100"
              />
              <div className="flex flex-wrap gap-1">
                {GOAL_PRESETS_GB.map((preset) => (
                  <button
                    key={preset}
                    type="button"
                    onClick={() => setGoalGb(preset)}
                    className={`rounded-md px-2 py-1 text-xs cursor-pointer ${
                      goalGb === preset
                        ? "bg-indigo-600 text-white"
                        : "bg-surface-800 text-zinc-400 hover:text-zinc-100"
                    }`}
                  >
                    {preset} Go
                  </button>
                ))}
              </div>
            </div>
          </div>

          <label className="space-y-1.5 text-xs text-zinc-400">
            <span className="block font-medium text-zinc-300">Seuil d&apos;inactivité</span>
            <select
              aria-label="Seuil d'inactivité"
              value={dormantDays}
              onChange={(e) => setDormantDays(Number(e.target.value))}
              className="h-9 w-full rounded-lg border border-zinc-800 bg-surface-950 px-3 text-sm text-zinc-100"
            >
              <option value={60}>Non lancés depuis ≥ 60 jours</option>
              <option value={90}>Non lancés depuis ≥ 90 jours</option>
              <option value={180}>Non lancés depuis ≥ 6 mois</option>
              <option value={365}>Non lancés depuis ≥ 1 an</option>
            </select>
          </label>
        </div>

        {/* Barre de progression et actions */}
        <div className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-4 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
            <span className="text-zinc-300">
              Récupérable sélectionné :{" "}
              <strong className="text-sm font-semibold tabular-nums text-white">
                {formatBytes(selectedBytes)}
              </strong>{" "}
              <span className="text-zinc-500">
                / objectif {goalGb} Go (potentiel total : {formatBytes(advice.totalRecoverableBytes)}
                )
              </span>
            </span>
            <div className="flex items-center gap-2">
              {selectedIds.size > 0 ? (
                <Button variant="ghost" size="sm" onClick={() => setSelectedIds(new Set())}>
                  Tout décocher
                </Button>
              ) : null}
              <Button
                variant="secondary"
                size="sm"
                disabled={advice.suggestions.length === 0}
                onClick={handleAutoPick}
              >
                <Check className="h-3.5 w-3.5" />
                Pré-sélectionner pour l&apos;objectif
              </Button>
            </div>
          </div>

          <div
            role="progressbar"
            aria-label="Progression vers l'objectif d'espace à libérer"
            aria-valuenow={progressPct}
            aria-valuemin={0}
            aria-valuemax={100}
            className="h-2 overflow-hidden rounded-full bg-zinc-800"
          >
            <div
              className={`h-full rounded-full transition-all ${
                progressPct >= 100 ? "bg-emerald-500" : "bg-indigo-500"
              }`}
              style={{ width: `${progressPct}%` }}
            />
          </div>

          {selectedSuggestions.length > 0 ? (
            <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
              {selectedOrphans.length > 0 ? (
                confirmTrash ? (
                  <div className="flex flex-wrap items-center gap-2 rounded-lg border border-amber-500/35 bg-amber-500/10 px-3 py-1.5 text-xs text-amber-100">
                    <span>
                      Envoyer {selectedOrphans.length} dossier(s) à la Corbeille (réversible) ?
                    </span>
                    <Button
                      variant="danger"
                      size="sm"
                      disabled={trashing}
                      onClick={() => void handleTrashSelectedOrphans()}
                    >
                      {trashing ? (
                        <RefreshCw className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Trash2 className="h-3.5 w-3.5" />
                      )}
                      Confirmer Corbeille
                    </Button>
                    <Button variant="ghost" size="sm" onClick={() => setConfirmTrash(false)}>
                      Annuler
                    </Button>
                  </div>
                ) : (
                  <Button variant="secondary" size="sm" onClick={() => setConfirmTrash(true)}>
                    <Trash2 className="h-3.5 w-3.5" />
                    Mettre à la Corbeille ({selectedOrphans.length})
                  </Button>
                )
              ) : null}

              {selectedItems.length > 0 ? (
                <Button
                  variant="primary"
                  size="sm"
                  onClick={() => {
                    onBatchUninstall(selectedItems);
                    setSelectedIds((prev) => {
                      const next = new Set(prev);
                      for (const item of selectedItems) next.delete(`item:${item.id}`);
                      return next;
                    });
                  }}
                >
                  <ListChecks className="h-3.5 w-3.5" />
                  Envoyer vers la file de désinstallation ({selectedItems.length})
                </Button>
              ) : null}
            </div>
          ) : null}
        </div>

        {feedback ? (
          <div
            className={`rounded-xl border px-4 py-2.5 text-xs ${
              feedback.tone === "emerald"
                ? "border-emerald-500/35 bg-emerald-500/10 text-emerald-100"
                : "border-rose-500/35 bg-rose-500/10 text-rose-100"
            }`}
          >
            {feedback.message}
          </div>
        ) : null}
      </Card>

      {/* Suggestions classées */}
      <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-sm font-semibold text-white">
            Suggestions classées par risque et gain ({advice.suggestions.length})
          </h3>
          <span className="text-xs text-zinc-500">
            Cochez les lignes à traiter — rien n&apos;est supprimé sans confirmation.
          </span>
        </div>

        {advice.suggestions.length === 0 ? (
          <EmptyState
            icon={ShieldCheck}
            title="Aucune suggestion pour ces critères"
            description="Lancez « Inclure caches & résidus » pour détecter les caches reconstructibles et résidus orphelins, ou élargissez le volume / seuil d'inactivité."
          />
        ) : (
          <div className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/80 bg-surface-950/40">
            {advice.suggestions.map((s) => {
              const checked = selectedIds.has(s.id);
              const safeSubtitle = privacyMode ? anonymizePathText(s.subtitle) : s.subtitle;
              return (
                <label
                  key={s.id}
                  className={`flex cursor-pointer items-start gap-3 p-4 transition-colors ${
                    checked ? "bg-indigo-500/10" : "hover:bg-surface-900/60"
                  }`}
                >
                  <input
                    type="checkbox"
                    checked={checked}
                    onChange={() => toggleSuggestion(s.id)}
                    aria-label={`Sélectionner ${s.title}`}
                    className="mt-1 h-4 w-4 shrink-0 rounded border-zinc-700 bg-surface-900 accent-indigo-500 cursor-pointer"
                  />
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-2 min-w-0">
                        <span className="font-medium text-zinc-100">{s.title}</span>
                        {s.kind === "reconstructible_cache" ? (
                          <Badge tone="emerald">Cache reconstructible</Badge>
                        ) : s.kind === "orphan_high" ? (
                          <Badge tone="emerald">Résidu confiance haute</Badge>
                        ) : (
                          <Badge tone="amber">Dormant</Badge>
                        )}
                        {s.drive ? <Badge tone="sky">{s.drive}</Badge> : null}
                      </div>
                      <span className="font-semibold tabular-nums text-sm text-zinc-100">
                        {formatBytes(s.sizeBytes)}
                      </span>
                    </div>
                    <p className="truncate font-mono text-[11px] text-zinc-500">{safeSubtitle}</p>
                    <p className="text-xs text-zinc-300">{s.reason}</p>
                    <div className="grid gap-1 pt-0.5 text-[11px] text-zinc-400 sm:grid-cols-2">
                      <span>
                        <strong className="text-zinc-300">Impact :</strong> {s.whatIsLost}
                      </span>
                      <span>
                        <strong className="text-zinc-300">Reconstruction :</strong>{" "}
                        {s.howItRebuilds}
                      </span>
                    </div>
                  </div>
                </label>
              );
            })}
          </div>
        )}
      </Card>

      {/* Doublons de jeux multi-launchers */}
      {advice.duplicateGames.length > 0 ? (
        <Card className="p-5 space-y-3">
          <div className="flex items-center gap-2">
            <Copy className="h-4 w-4 text-amber-400" />
            <h3 className="text-sm font-semibold text-white">
              Jeux détectés dans plusieurs launchers ({advice.duplicateGames.length})
            </h3>
          </div>
          <div className="space-y-3">
            {advice.duplicateGames.map((group) => (
              <div
                key={group.normalizedName}
                className="rounded-xl border border-zinc-800/80 bg-surface-950/50 p-3.5 space-y-2"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-medium text-zinc-100">{group.displayName}</span>
                  {group.reclaimableBytes > 0 ? (
                    <Badge tone="amber">
                      Jusqu&apos;à {formatBytes(group.reclaimableBytes)} en double
                    </Badge>
                  ) : null}
                </div>
                <div className="flex flex-wrap gap-2">
                  {group.items.map((item) => (
                    <button
                      key={item.id}
                      type="button"
                      onClick={() => onSelectItem(item)}
                      className="inline-flex items-center gap-2 rounded-lg border border-zinc-800 bg-surface-900 px-3 py-1.5 text-xs text-zinc-200 hover:border-indigo-500/50 hover:text-white cursor-pointer"
                    >
                      <span>{formatSourceLabel(item.source)}</span>
                      {item.drive ? <Badge tone="sky">{item.drive}</Badge> : null}
                      {item.sizeBytes ? (
                        <span className="tabular-nums text-zinc-400">
                          {formatBytes(item.sizeBytes)}
                        </span>
                      ) : null}
                    </button>
                  ))}
                </div>
              </div>
            ))}
          </div>
        </Card>
      ) : null}

      {/* Doublons de runtimes — informatif uniquement, aucune suppression proposée */}
      {advice.runtimeFamilies.length > 0 ? (
        <Card className="p-5 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Layers className="h-4 w-4 text-sky-400" />
              <h3 className="text-sm font-semibold text-white">
                Versions multiples de runtimes ({advice.runtimeFamilies.length})
              </h3>
            </div>
            <Badge tone="neutral" className="gap-1">
              <Info className="h-3 w-3" />
              Informatif uniquement
            </Badge>
          </div>
          <p className="flex items-start gap-2 rounded-lg border border-amber-500/25 bg-amber-500/8 px-3 py-2 text-xs text-amber-200">
            <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-400" />
            <span>
              Aucune action de suppression n&apos;est proposée ici : retirer un runtime (Visual C++,
              .NET, Java…) peut casser d&apos;autres programmes ou jeux qui en dépendent.
            </span>
          </p>
          <div className="space-y-3">
            {advice.runtimeFamilies.map((family) => (
              <div
                key={family.family}
                className="rounded-xl border border-zinc-800/80 bg-surface-950/50 p-3.5 space-y-2"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-medium text-zinc-100">
                    {family.family} ({family.items.length} versions)
                  </span>
                  {family.totalBytes > 0 ? (
                    <span className="text-xs tabular-nums text-zinc-400">
                      Total : {formatBytes(family.totalBytes)}
                    </span>
                  ) : null}
                </div>
                <p className="text-xs text-zinc-400">{family.dependencyHint}</p>
                <ul className="grid gap-1 text-xs text-zinc-300 sm:grid-cols-2">
                  {family.items.map((item) => (
                    <li key={item.id} className="truncate">
                      • {item.name}
                      {item.version ? (
                        <span className="ml-1 font-mono text-[11px] text-zinc-500">
                          v{item.version}
                        </span>
                      ) : null}
                    </li>
                  ))}
                </ul>
              </div>
            ))}
          </div>
        </Card>
      ) : null}
    </div>
  );
}
