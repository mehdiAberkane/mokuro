import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Archive,
  ArchiveRestore,
  CheckCircle2,
  Database,
  ExternalLink,
  FolderOpen,
  Gamepad2,
  Info,
  Power,
  RefreshCw,
  RotateCcw,
  ShieldAlert,
} from "lucide-react";
import type {
  InstalledItem,
  ManagedStartupEntry,
  OrphanArchiveInfo,
  RegistryBackupInfo,
  SavesRestorePlan,
} from "../types/inventory";
import {
  executeRestoreGameSaves,
  listOrphanArchives,
  listRegistryBackups,
  listStartupEntries,
  openOrphanBackupsDir,
  openRegistryBackupsDir,
  prepareRestoreGameSaves,
  restoreOrphanArchive,
  restoreRegistryBackup,
  toggleStartupEntry,
} from "../services/inventoryService";
import {
  GAME_SAVES_ARCHIVES_UPDATED_EVENT,
  loadGameSaveArchives,
  type GameSaveArchiveRecord,
} from "../utils/gameSavesJournal";
import { loadStartupJournal, type StartupJournalEntry } from "../utils/startupJournal";
import type { RestoreSafetyNetKind, RestoreTargetRef } from "../utils/activityJournal";
import { formatBytes } from "../utils/format";
import { anonymizePathText } from "../utils/privacy";
import { isMacPlatform } from "../utils/platform";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { EmptyState } from "../components/ui/EmptyState";

interface RestoreCenterPageProps {
  items: InstalledItem[];
  privacyMode: boolean;
  highlightedRef: RestoreTargetRef | null;
  onClearHighlight?: () => void;
  onSelectItem: (item: InstalledItem) => void;
  onOpenStartup: () => void;
  onOpenSystemClean: () => void;
}

type FilterKind = "all" | RestoreSafetyNetKind;

interface UnifiedRestoreRow {
  key: string;
  kind: RestoreSafetyNetKind;
  targetId: string;
  sortDate: string;
  dateLabel: string;
  originLabel: string;
  title: string;
  detail: string | null;
  sizeBytes: number | null;
  registry?: RegistryBackupInfo;
  orphan?: OrphanArchiveInfo;
  gameSave?: GameSaveArchiveRecord;
  startup?: StartupJournalEntry;
}

const KIND_LABELS: Record<RestoreSafetyNetKind, string> = {
  registry: "Registre .reg",
  orphan: "Archive résidu",
  game_save: "Sauvegarde jeu",
  startup: "Démarrage désactivé",
};

function formatDateLabel(raw: string | null): string {
  if (!raw) return "Date inconnue";
  const parsed = new Date(raw.includes("UTC") ? raw.replace(" UTC", "Z").replace(" ", "T") : raw);
  if (Number.isNaN(parsed.getTime())) return raw;
  return parsed.toLocaleString("fr-FR", { dateStyle: "short", timeStyle: "short" });
}

function toSortIso(raw: string | null): string {
  if (!raw) return "";
  if (raw.includes("UTC")) {
    return raw.replace(" UTC", "Z").replace(" ", "T");
  }
  return raw;
}

export function RestoreCenterPage({
  items,
  privacyMode,
  highlightedRef,
  onClearHighlight,
  onSelectItem,
  onOpenStartup,
  onOpenSystemClean,
}: RestoreCenterPageProps) {
  const isMac = isMacPlatform();
  const [loading, setLoading] = useState(true);
  const [filter, setFilter] = useState<FilterKind>("all");
  const [registryBackups, setRegistryBackups] = useState<RegistryBackupInfo[]>([]);
  const [orphanArchives, setOrphanArchives] = useState<OrphanArchiveInfo[]>([]);
  const [gameSaves, setGameSaves] = useState<GameSaveArchiveRecord[]>(() => loadGameSaveArchives());
  const [startupJournal, setStartupJournal] = useState<StartupJournalEntry[]>(() =>
    loadStartupJournal(),
  );
  const [startupEntries, setStartupEntries] = useState<ManagedStartupEntry[]>([]);
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [confirmOrphanFile, setConfirmOrphanFile] = useState<string | null>(null);
  const [pendingGamePlan, setPendingGamePlan] = useState<{
    rowKey: string;
    plan: SavesRestorePlan;
  } | null>(null);
  const [banner, setBanner] = useState<{ tone: "ok" | "err"; text: string } | null>(null);

  const displayText = useCallback(
    (value: string) => (privacyMode ? anonymizePathText(value) : value),
    [privacyMode],
  );

  const refresh = useCallback(async () => {
    setLoading(true);
    setGameSaves(loadGameSaveArchives());
    setStartupJournal(loadStartupJournal());
    const [regRes, orphanRes, startupRes] = await Promise.allSettled([
      isMac ? Promise.resolve([] as RegistryBackupInfo[]) : listRegistryBackups(),
      listOrphanArchives(),
      listStartupEntries(),
    ]);
    if (regRes.status === "fulfilled") setRegistryBackups(regRes.value);
    if (orphanRes.status === "fulfilled") setOrphanArchives(orphanRes.value);
    if (startupRes.status === "fulfilled") setStartupEntries(startupRes.value.entries);
    setLoading(false);
  }, [isMac]);

  useEffect(() => {
    void refresh();
    const syncLocal = () => {
      setGameSaves(loadGameSaveArchives());
      setStartupJournal(loadStartupJournal());
    };
    window.addEventListener(GAME_SAVES_ARCHIVES_UPDATED_EVENT, syncLocal);
    window.addEventListener("storage", syncLocal);
    return () => {
      window.removeEventListener(GAME_SAVES_ARCHIVES_UPDATED_EVENT, syncLocal);
      window.removeEventListener("storage", syncLocal);
    };
  }, [refresh]);

  const highlightedKey = highlightedRef
    ? `${highlightedRef.kind}:${highlightedRef.targetId}`
    : null;

  useEffect(() => {
    if (!highlightedKey) return;
    setFilter("all");
    const timer = window.setTimeout(() => {
      const el = document.querySelector(`[data-restore-key="${CSS.escape(highlightedKey)}"]`);
      if (el && "scrollIntoView" in el) {
        el.scrollIntoView({ behavior: "smooth", block: "center" });
      }
    }, 100);
    return () => window.clearTimeout(timer);
  }, [highlightedKey, loading]);

  const itemsById = useMemo(() => {
    const map = new Map<string, InstalledItem>();
    for (const item of items) map.set(item.id, item);
    return map;
  }, [items]);

  const rows = useMemo<UnifiedRestoreRow[]>(() => {
    const list: UnifiedRestoreRow[] = [];

    for (const b of registryBackups) {
      list.push({
        key: `registry:${b.fileName}`,
        kind: "registry",
        targetId: b.fileName,
        sortDate: toSortIso(b.createdAt),
        dateLabel: formatDateLabel(b.createdAt),
        originLabel: "Nettoyage Registre Windows",
        title: b.fileName,
        detail: b.path,
        sizeBytes: b.sizeBytes,
        registry: b,
      });
    }

    for (const a of orphanArchives) {
      list.push({
        key: `orphan:${a.fileName}`,
        kind: "orphan",
        targetId: a.fileName,
        sortDate: toSortIso(a.createdAt),
        dateLabel: formatDateLabel(a.createdAt),
        originLabel: a.canRestore
          ? `Archivage résidu · ${a.filesArchived ?? 0} fichier(s)`
          : "Archivage résidu (restauration manuelle)",
        title: a.name,
        detail: a.originalPath ?? a.path,
        sizeBytes: a.sizeBytes,
        orphan: a,
      });
    }

    for (const g of gameSaves) {
      list.push({
        key: `game_save:${g.id}`,
        kind: "game_save",
        targetId: g.id,
        sortDate: g.timestamp,
        dateLabel: formatDateLabel(g.timestamp),
        originLabel: `Archivage sauvegardes · ${g.filesArchived} fichier(s), ${g.foldersArchived} dossier(s)`,
        title: g.gameName,
        detail: g.archivePath,
        sizeBytes: g.archiveBytes,
        gameSave: g,
      });
    }

    // Ne retenir que les éléments de démarrage désactivés par Mokuro (le plus récent par nom/source).
    const seenStartup = new Set<string>();
    for (const s of startupJournal) {
      const sig = `${s.source}:${s.entryName}`.toLowerCase();
      if (seenStartup.has(sig)) continue;
      seenStartup.add(sig);
      if (s.newEnabled) continue;
      list.push({
        key: `startup:${s.id}`,
        kind: "startup",
        targetId: s.id,
        sortDate: s.timestamp,
        dateLabel: formatDateLabel(s.timestamp),
        originLabel: `Démarrage désactivé (${s.source})`,
        title: s.entryName,
        detail: s.command,
        sizeBytes: null,
        startup: s,
      });
    }

    list.sort((a, b) => b.sortDate.localeCompare(a.sortDate));
    return list;
  }, [registryBackups, orphanArchives, gameSaves, startupJournal]);

  const filteredRows = useMemo(
    () => (filter === "all" ? rows : rows.filter((r) => r.kind === filter)),
    [rows, filter],
  );

  const counts = useMemo(
    () => ({
      all: rows.length,
      registry: rows.filter((r) => r.kind === "registry").length,
      orphan: rows.filter((r) => r.kind === "orphan").length,
      game_save: rows.filter((r) => r.kind === "game_save").length,
      startup: rows.filter((r) => r.kind === "startup").length,
    }),
    [rows],
  );

  const handleRestoreRegistry = async (row: UnifiedRestoreRow) => {
    if (!row.registry) return;
    setBusyKey(row.key);
    setBanner(null);
    try {
      await restoreRegistryBackup(row.registry.fileName);
      setBanner({
        tone: "ok",
        text: `Sauvegarde Registre « ${row.registry.fileName} » restaurée avec succès.`,
      });
    } catch (err) {
      setBanner({
        tone: "err",
        text: displayText(err instanceof Error ? err.message : String(err)),
      });
    } finally {
      setBusyKey(null);
    }
  };

  const handleRestoreOrphan = async (row: UnifiedRestoreRow) => {
    if (!row.orphan) return;
    setBusyKey(row.key);
    setBanner(null);
    try {
      const res = await restoreOrphanArchive(row.orphan.fileName);
      setConfirmOrphanFile(null);
      const aside = res.setAside
        ? ` L'existant a été renommé à côté : ${displayText(res.setAside)}.`
        : "";
      setBanner({
        tone: "ok",
        text: `${res.filesRestored} fichier(s) restauré(s) vers ${displayText(res.restoredPath)}.${aside}`,
      });
    } catch (err) {
      setBanner({
        tone: "err",
        text: displayText(err instanceof Error ? err.message : String(err)),
      });
    } finally {
      setBusyKey(null);
    }
  };

  const handlePrepareGameSaveRestore = async (row: UnifiedRestoreRow) => {
    if (!row.gameSave) return;
    setBusyKey(row.key);
    setBanner(null);
    setPendingGamePlan(null);
    try {
      const plan = await prepareRestoreGameSaves(row.gameSave.itemId);
      if (plan) {
        setPendingGamePlan({ rowKey: row.key, plan });
      }
    } catch (err) {
      setBanner({
        tone: "err",
        text: displayText(err instanceof Error ? err.message : String(err)),
      });
    } finally {
      setBusyKey(null);
    }
  };

  const handleConfirmGameSaveRestore = async () => {
    if (!pendingGamePlan) return;
    setBusyKey(pendingGamePlan.rowKey);
    setBanner(null);
    try {
      const res = await executeRestoreGameSaves(
        pendingGamePlan.plan.itemId,
        pendingGamePlan.plan.token,
      );
      setPendingGamePlan(null);
      const aside = res.setAside.length
        ? ` Existant mis de côté : ${res.setAside.map(displayText).join(", ")}.`
        : "";
      setBanner({
        tone: "ok",
        text: `${res.filesRestored} fichier(s) restauré(s) dans ${res.foldersRestored} dossier(s).${aside}`,
      });
    } catch (err) {
      setPendingGamePlan(null);
      setBanner({
        tone: "err",
        text: displayText(err instanceof Error ? err.message : String(err)),
      });
    } finally {
      setBusyKey(null);
    }
  };

  const handleReactivateStartup = async (row: UnifiedRestoreRow, match: ManagedStartupEntry) => {
    setBusyKey(row.key);
    setBanner(null);
    try {
      const res = await toggleStartupEntry(match.id, true);
      setBanner({ tone: "ok", text: res.message });
      await refresh();
    } catch (err) {
      setBanner({
        tone: "err",
        text: displayText(err instanceof Error ? err.message : String(err)),
      });
    } finally {
      setBusyKey(null);
    }
  };

  const kindIcon = (kind: RestoreSafetyNetKind) => {
    switch (kind) {
      case "registry":
        return <Database className="h-3.5 w-3.5 text-indigo-400" />;
      case "orphan":
        return <Archive className="h-3.5 w-3.5 text-amber-400" />;
      case "game_save":
        return <Gamepad2 className="h-3.5 w-3.5 text-emerald-400" />;
      case "startup":
        return <Power className="h-3.5 w-3.5 text-sky-400" />;
    }
  };

  return (
    <div className="mx-auto max-w-7xl space-y-6">
      {/* Encart explicatif + ce qui ne se restaure pas + lien Points de restauration */}
      <Card className="p-5 space-y-3">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="space-y-1">
            <h2 className="flex items-center gap-2 text-base font-semibold text-white">
              <RotateCcw className="h-4 w-4 text-emerald-400" />
              Centre de restauration des filets de sécurité
            </h2>
            <p className="text-xs text-zinc-400">
              Retrouvez ici les sauvegardes <code className="text-zinc-300">.reg</code> du Registre,
              les archives <code className="text-zinc-300">.zip</code> de résidus, vos archives de
              sauvegardes de jeux connues et les programmes désactivés au démarrage par Mokuro.
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {!isMac ? (
              <Button variant="secondary" size="sm" onClick={onOpenSystemClean}>
                <ExternalLink className="h-3.5 w-3.5" />
                Points de restauration Windows
              </Button>
            ) : null}
            <Button
              variant="secondary"
              size="sm"
              disabled={loading}
              onClick={() => void refresh()}
            >
              <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
              Actualiser
            </Button>
          </div>
        </div>

        <div className="flex items-start gap-2.5 rounded-xl border border-zinc-800 bg-surface-950/70 px-3.5 py-2.5 text-xs text-zinc-400">
          <Info className="mt-0.5 h-4 w-4 shrink-0 text-sky-400" />
          <p>
            <strong className="text-zinc-200">Ce qui ne se restaure pas :</strong> le{" "}
            <strong>nettoyage système et navigateurs</strong> (fichiers temporaires, caches) ainsi
            qu&apos;une <strong>Corbeille vidée</strong> sont des suppressions définitives et
            n&apos;apparaissent pas ici. Pour un retour arrière global du système sous Windows,
            utilisez les <strong>Points de restauration Windows</strong>.
          </p>
        </div>
      </Card>

      {banner ? (
        <div
          role={banner.tone === "err" ? "alert" : "status"}
          className={`flex items-start gap-2 rounded-xl border px-4 py-3 text-xs ${
            banner.tone === "err"
              ? "border-rose-500/40 bg-rose-500/10 text-rose-200"
              : "border-emerald-500/40 bg-emerald-500/10 text-emerald-200"
          }`}
        >
          {banner.tone === "err" ? (
            <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0" />
          ) : (
            <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0" />
          )}
          <span className="break-words">{banner.text}</span>
        </div>
      ) : null}

      {/* Filtres */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-1.5">
          {(
            [
              ["all", `Tout (${counts.all})`],
              ...(!isMac ? [["registry", `Registre .reg (${counts.registry})`]] : []),
              ["orphan", `Archives résidus (${counts.orphan})`],
              ["game_save", `Sauvegardes jeux (${counts.game_save})`],
              ["startup", `Démarrage désactivé (${counts.startup})`],
            ] as [FilterKind, string][]
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => {
                setFilter(id);
                onClearHighlight?.();
              }}
              className={`rounded-lg border px-2.5 py-1.5 text-xs font-medium transition cursor-pointer ${
                filter === id
                  ? "border-indigo-500/60 bg-indigo-500/15 text-indigo-200"
                  : "border-zinc-800 bg-surface-900/70 text-zinc-400 hover:border-zinc-700 hover:text-zinc-200"
              }`}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {/* Liste unifiée */}
      {loading && rows.length === 0 ? (
        <Card className="p-8 text-center text-xs text-zinc-500">
          Chargement des sauvegardes et filets de sécurité…
        </Card>
      ) : filteredRows.length === 0 ? (
        <EmptyState
          icon={RotateCcw}
          title="Aucun filet de sécurité dans cette catégorie"
          description="Les sauvegardes .reg, archives de résidus, archives de sauvegardes de jeux et programmes désactivés au démarrage apparaîtront ici automatiquement."
        />
      ) : (
        <div className="space-y-2.5">
          {filteredRows.map((row) => {
            const isHighlighted = highlightedKey === row.key;
            const isBusy = busyKey === row.key;
            const startupMatch = row.startup
              ? startupEntries.find(
                  (e) =>
                    !e.enabled &&
                    e.name.toLowerCase() === row.startup!.entryName.toLowerCase() &&
                    e.source === row.startup!.source,
                )
              : undefined;
            const linkedGame = row.gameSave ? itemsById.get(row.gameSave.itemId) : undefined;
            const showingOrphanConfirm =
              row.orphan && confirmOrphanFile === row.orphan.fileName;
            const showingGamePlan = pendingGamePlan?.rowKey === row.key ? pendingGamePlan.plan : null;

            return (
              <Card
                key={row.key}
                data-restore-key={row.key}
                className={`p-4 space-y-2.5 transition ${
                  isHighlighted
                    ? "border-indigo-500/70 bg-indigo-500/10 ring-1 ring-indigo-500/40"
                    : ""
                }`}
              >
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="inline-flex items-center gap-1.5 text-sm font-medium text-white">
                        {kindIcon(row.kind)}
                        {displayText(row.title)}
                      </span>
                      <Badge tone="neutral">{KIND_LABELS[row.kind]}</Badge>
                      <span className="text-[11px] text-zinc-500 tabular-nums">
                        {row.dateLabel}
                      </span>
                      {row.sizeBytes !== null ? (
                        <span className="text-[11px] font-medium text-zinc-300 tabular-nums">
                          {formatBytes(row.sizeBytes)}
                        </span>
                      ) : null}
                    </div>
                    <p className="text-xs text-zinc-400">{row.originLabel}</p>
                    {row.detail ? (
                      <p
                        className="truncate font-mono text-[11px] text-zinc-500"
                        title={displayText(row.detail)}
                      >
                        {displayText(row.detail)}
                      </p>
                    ) : null}
                  </div>

                  <div className="flex flex-wrap items-center gap-2">
                    {row.registry ? (
                      <>
                        <Button
                          variant="primary"
                          size="sm"
                          disabled={isBusy}
                          onClick={() => void handleRestoreRegistry(row)}
                        >
                          <ArchiveRestore className="h-3.5 w-3.5" />
                          {isBusy ? "Restauration…" : "Restaurer"}
                        </Button>
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => void openRegistryBackupsDir()}
                        >
                          <FolderOpen className="h-3.5 w-3.5" />
                          Ouvrir le dossier
                        </Button>
                      </>
                    ) : null}

                    {row.orphan ? (
                      <>
                        {row.orphan.canRestore ? (
                          <Button
                            variant="primary"
                            size="sm"
                            disabled={isBusy}
                            onClick={() =>
                              setConfirmOrphanFile(
                                showingOrphanConfirm ? null : row.orphan!.fileName,
                              )
                            }
                          >
                            <ArchiveRestore className="h-3.5 w-3.5" />
                            Restaurer
                          </Button>
                        ) : null}
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => void openOrphanBackupsDir()}
                        >
                          <FolderOpen className="h-3.5 w-3.5" />
                          Ouvrir le dossier
                        </Button>
                      </>
                    ) : null}

                    {row.gameSave ? (
                      <>
                        {linkedGame ? (
                          <>
                            <Button
                              variant="primary"
                              size="sm"
                              disabled={isBusy}
                              onClick={() => void handlePrepareGameSaveRestore(row)}
                            >
                              <ArchiveRestore className="h-3.5 w-3.5" />
                              {isBusy ? "Inspection…" : "Restaurer…"}
                            </Button>
                            <Button
                              variant="secondary"
                              size="sm"
                              onClick={() => onSelectItem(linkedGame)}
                            >
                              <ExternalLink className="h-3.5 w-3.5" />
                              Fiche du jeu
                            </Button>
                          </>
                        ) : (
                          <Badge tone="amber">Jeu absent de l&apos;inventaire actuel</Badge>
                        )}
                      </>
                    ) : null}

                    {row.startup ? (
                      startupMatch ? (
                        <Button
                          variant="primary"
                          size="sm"
                          disabled={isBusy}
                          onClick={() => void handleReactivateStartup(row, startupMatch)}
                        >
                          <Power className="h-3.5 w-3.5" />
                          {isBusy ? "Réactivation…" : "Réactiver"}
                        </Button>
                      ) : (
                        <Button variant="secondary" size="sm" onClick={onOpenStartup}>
                          <ExternalLink className="h-3.5 w-3.5" />
                          Ouvrir Démarrage
                        </Button>
                      )
                    ) : null}
                  </div>
                </div>

                {/* Confirmation inline pour la restauration d'une archive de résidu */}
                {showingOrphanConfirm && row.orphan ? (
                  <div className="rounded-lg border border-amber-500/40 bg-amber-500/10 p-3 text-xs space-y-2">
                    <p className="text-amber-200">
                      Remettre <strong>{row.orphan.name}</strong> à son emplacement d&apos;origine
                      (si un dossier est déjà présent, il sera renommé à côté, jamais écrasé) :
                    </p>
                    {row.orphan.originalPath ? (
                      <p className="font-mono text-[11px] text-zinc-200 break-all">
                        {displayText(row.orphan.originalPath)}
                      </p>
                    ) : null}
                    <div className="flex flex-wrap items-center gap-2">
                      <Button
                        variant="primary"
                        size="sm"
                        disabled={isBusy}
                        onClick={() => void handleRestoreOrphan(row)}
                      >
                        {isBusy ? "Restauration…" : "Confirmer la restauration"}
                      </Button>
                      <Button
                        variant="ghost"
                        size="sm"
                        disabled={isBusy}
                        onClick={() => setConfirmOrphanFile(null)}
                      >
                        Annuler
                      </Button>
                    </div>
                  </div>
                ) : null}

                {/* Aperçu en deux temps (MOK-97) pour la restauration d'une sauvegarde de jeu */}
                {showingGamePlan ? (
                  <div
                    role="region"
                    aria-label="Aperçu de la restauration"
                    className="rounded-lg border border-amber-500/40 bg-amber-500/10 p-3 text-xs space-y-2"
                  >
                    <p className="font-medium text-amber-200">
                      Vérifiez les dossiers visés avant d&apos;écrire ({showingGamePlan.totalFiles}{" "}
                      fichier(s) · {formatBytes(showingGamePlan.totalBytes)})
                    </p>
                    <ul className="space-y-1">
                      {showingGamePlan.folders.map((folder) => (
                        <li
                          key={folder.targetPath}
                          className="rounded border border-zinc-800/80 bg-surface-950/70 px-2.5 py-1.5"
                        >
                          <div className="truncate font-mono text-[11px] text-zinc-200">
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
                    <div className="flex flex-wrap items-center gap-2">
                      <Button
                        variant="primary"
                        size="sm"
                        disabled={isBusy}
                        onClick={() => void handleConfirmGameSaveRestore()}
                      >
                        {isBusy ? "Restauration…" : "Confirmer la restauration"}
                      </Button>
                      <Button
                        variant="ghost"
                        size="sm"
                        disabled={isBusy}
                        onClick={() => setPendingGamePlan(null)}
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
    </div>
  );
}
