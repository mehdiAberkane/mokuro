import { useEffect, useMemo, useState } from "react";
import { Copy, FolderOpen, FolderPlus, RefreshCw, Search, Square, Trash2, X } from "lucide-react";
import type { DuplicateFile, DuplicateProgress, DuplicateReport } from "../../types/inventory";
import {
  cancelDuplicateSearch,
  findDuplicateFiles,
  listenDuplicateProgress,
  openDuplicateLocation,
  pickDiskAnalyzerFolder,
  trashDuplicateFiles,
} from "../../services/inventoryService";
import { useSessionState } from "../../hooks/useSessionState";
import {
  isLastKept,
  parseExtensions,
  reclaimedBytes,
  selectAllBut,
  withoutFiles,
} from "../../utils/duplicates";
import { formatBytes } from "../../utils/format";
import { isMacPlatform } from "../../utils/platform";
import { anonymizePathText } from "../../utils/privacy";
import { appendActivityEntry } from "../../utils/activityJournal";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { Card } from "../ui/Card";
import { EmptyState } from "../ui/EmptyState";

interface DuplicateFinderSectionProps {
  privacyMode: boolean;
}

const PRESET_FOLDERS = [
  { id: "downloads", label: "Téléchargements" },
  { id: "pictures", label: "Images" },
  { id: "documents", label: "Documents" },
  { id: "videos", label: "Vidéos" },
  { id: "desktop", label: "Bureau" },
];

const MB = 1024 * 1024;
const MIN_SIZES = [
  { value: 100 * 1024, label: "100 Ko" },
  { value: MB, label: "1 Mo" },
  { value: 10 * MB, label: "10 Mo" },
  { value: 100 * MB, label: "100 Mo" },
];

const PAGE_SIZE = 50;
/** `MAX_GROUPS` côté Rust. */
const GROUP_LIMIT = 300;
const NO_SELECTION: ReadonlySet<string> = new Set();

function progressText(progress: DuplicateProgress | null): string {
  if (!progress) return "Recherche en cours…";
  if (progress.phase === "listing") {
    return `Liste des fichiers… ${progress.scannedFiles.toLocaleString("fr-FR")} parcourus`;
  }
  return `Comparaison du contenu… ${formatBytes(progress.doneBytes)} sur ${formatBytes(progress.totalBytes)}`;
}

export function DuplicateFinderSection({ privacyMode }: DuplicateFinderSectionProps) {
  const [folders, setFolders] = useSessionState<string[]>("duplicates.folders", []);
  const [minSize, setMinSize] = useSessionState("duplicates.minSize", MB);
  const [extensions, setExtensions] = useSessionState("duplicates.extensions", "");
  const [includeHidden, setIncludeHidden] = useSessionState("duplicates.includeHidden", false);
  const [report, setReport] = useSessionState<DuplicateReport | null>("duplicates.report", null);
  const [selected, setSelected] = useSessionState("duplicates.selected", NO_SELECTION);
  const [scanning, setScanning] = useSessionState("duplicates.scanning", false);
  const [progress, setProgress] = useState<DuplicateProgress | null>(null);
  const [visibleCount, setVisibleCount] = useState(PAGE_SIZE);
  const [confirming, setConfirming] = useState(false);
  const [trashing, setTrashing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const safe = (text: string) => (privacyMode ? anonymizePathText(text) : text);
  const showError = (err: unknown) =>
    setError(safe(err instanceof Error ? err.message : String(err)));

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    listenDuplicateProgress((value) => active && setProgress(value))
      .then((stop) => {
        if (active) unlisten = stop;
        else stop();
      })
      .catch(() => {
        // Hors contexte Tauri
      });
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  const toggleFolder = (folder: string) =>
    setFolders((prev) =>
      prev.includes(folder) ? prev.filter((f) => f !== folder) : [...prev, folder],
    );

  const addFolder = async () => {
    setError(null);
    try {
      const picked = await pickDiskAnalyzerFolder();
      if (picked) setFolders((prev) => (prev.includes(picked) ? prev : [...prev, picked]));
    } catch (err) {
      showError(err);
    }
  };

  const runSearch = async () => {
    setScanning(true);
    setProgress(null);
    setConfirming(false);
    setError(null);
    setNotice(null);
    try {
      const result = await findDuplicateFiles(folders, {
        minSizeBytes: minSize,
        extensions: parseExtensions(extensions),
        includeHidden,
      });
      if (result.cancelled) {
        setNotice("Recherche interrompue.");
      } else {
        setReport(result);
        setSelected(NO_SELECTION);
        setVisibleCount(PAGE_SIZE);
      }
    } catch (err) {
      showError(err);
    } finally {
      setScanning(false);
    }
  };

  const cancelSearch = () => {
    cancelDuplicateSearch().catch(() => {
      // Hors contexte Tauri
    });
  };

  const changeSelection = (next: ReadonlySet<string>) => {
    setSelected(next);
    setConfirming(false);
  };

  const toggleFile = (id: string) => {
    const next = new Set(selected);
    if (!next.delete(id)) next.add(id);
    changeSelection(next);
  };

  const openLocation = async (file: DuplicateFile) => {
    setError(null);
    try {
      await openDuplicateLocation(file.id);
    } catch (err) {
      showError(err);
    }
  };

  const groups = useMemo(() => report?.groups ?? [], [report]);
  const reclaimable = groups.reduce((sum, group) => sum + group.reclaimableBytes, 0);
  const selectedBytes = groups.reduce((sum, group) => sum + reclaimedBytes(group, selected), 0);

  const trashSelection = async () => {
    setTrashing(true);
    setError(null);
    setNotice(null);
    try {
      const result = await trashDuplicateFiles([...selected]);
      const trashed = new Set(result.trashedIds);
      const freed = groups.reduce((sum, group) => sum + reclaimedBytes(group, trashed), 0);
      setReport((prev) => prev && { ...prev, groups: withoutFiles(prev.groups, trashed) });
      setSelected(NO_SELECTION);
      if (trashed.size > 0) {
        setNotice(
          `${trashed.size} fichier(s) envoyé(s) vers la Corbeille. ${formatBytes(freed)} seront libérés quand vous la viderez.`,
        );
        appendActivityEntry({
          category: "duplicates",
          title: `Doublons vers la Corbeille (${trashed.size} fichier(s))`,
          status: "done",
          freedBytes: freed,
          error:
            result.failures.length > 0
              ? result.failures.map((f) => `${f.name} : ${f.reason}`).join(" · ")
              : null,
        });
      }
      if (result.failures.length > 0) {
        const details = result.failures
          .slice(0, 3)
          .map((failure) => `« ${failure.name} » : ${failure.reason}`)
          .join(" ");
        setError(safe(`${result.failures.length} fichier(s) non déplacé(s). ${details}`));
        if (trashed.size === 0) {
          appendActivityEntry({
            category: "duplicates",
            title: `Doublons vers la Corbeille (${selected.size} fichier(s))`,
            status: "failed",
            error: details,
          });
        }
      }
    } catch (err) {
      showError(err);
    } finally {
      setTrashing(false);
      setConfirming(false);
    }
  };

  const customFolders = folders.filter((f) => !PRESET_FOLDERS.some((preset) => preset.id === f));
  const busy = scanning || trashing;

  return (
    <div className="space-y-6">
      <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="max-w-3xl space-y-1">
            <h2 className="flex items-center gap-2 text-base font-semibold text-white">
              <Copy className="h-4 w-4 text-indigo-400" />
              Fichiers en double
            </h2>
            <p className="text-xs text-zinc-400">
              Trouve les fichiers au contenu strictement identique dans les dossiers choisis, même
              s&apos;ils portent des noms différents. Les dossiers système, les applications et les
              photothèques ne sont jamais parcourus.
            </p>
          </div>
          {scanning ? (
            <Button key="cancel" variant="danger" size="sm" onClick={cancelSearch}>
              <Square className="h-3.5 w-3.5" />
              Annuler la recherche
            </Button>
          ) : (
            <Button
              key="search"
              variant="primary"
              size="sm"
              disabled={busy || folders.length === 0}
              onClick={() => void runSearch()}
            >
              <Search className="h-3.5 w-3.5" />
              Rechercher les doublons
            </Button>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-2" role="group" aria-label="Dossiers à analyser">
          {PRESET_FOLDERS.map((preset) => {
            const active = folders.includes(preset.id);
            return (
              <Button
                key={preset.id}
                variant={active ? "primary" : "secondary"}
                size="sm"
                aria-pressed={active}
                disabled={busy}
                onClick={() => toggleFolder(preset.id)}
              >
                {preset.label}
              </Button>
            );
          })}
          {customFolders.map((folder) => (
            <Button
              key={folder}
              variant="primary"
              size="sm"
              disabled={busy}
              aria-label={`Retirer le dossier ${safe(folder)}`}
              onClick={() => toggleFolder(folder)}
            >
              <span className="max-w-64 truncate">{safe(folder)}</span>
              <X className="h-3.5 w-3.5" />
            </Button>
          ))}
          <Button variant="ghost" size="sm" disabled={busy} onClick={() => void addFolder()}>
            <FolderPlus className="h-3.5 w-3.5" />
            Ajouter un dossier…
          </Button>
        </div>

        <div className="flex flex-wrap items-center gap-x-5 gap-y-3 text-xs text-zinc-300">
          <label className="flex items-center gap-2">
            Taille minimale
            <select
              value={minSize}
              disabled={busy}
              onChange={(e) => setMinSize(Number(e.target.value))}
              className="h-8 rounded-lg border border-zinc-800 bg-surface-950 px-2 text-xs text-zinc-100"
            >
              {MIN_SIZES.map((size) => (
                <option key={size.value} value={size.value}>
                  {size.label}
                </option>
              ))}
            </select>
          </label>
          <label className="flex items-center gap-2">
            Extensions
            <input
              type="text"
              value={extensions}
              disabled={busy}
              onChange={(e) => setExtensions(e.target.value)}
              placeholder="Toutes (ou : jpg, png)"
              className="h-8 w-48 rounded-lg border border-zinc-800 bg-surface-950 px-3 text-xs text-zinc-100 placeholder:text-zinc-500"
            />
          </label>
          <label className="flex items-center gap-2 cursor-pointer">
            <input
              type="checkbox"
              checked={includeHidden}
              disabled={busy}
              onChange={(e) => setIncludeHidden(e.target.checked)}
              className="accent-indigo-500"
            />
            Inclure les fichiers cachés
          </label>
        </div>

        {scanning ? (
          <div
            role="status"
            className="flex items-center gap-2 rounded-xl border border-indigo-500/30 bg-indigo-500/10 px-4 py-3 text-xs text-indigo-100"
          >
            <RefreshCw className="h-4 w-4 animate-spin text-indigo-400" />
            {progressText(progress)}
          </div>
        ) : null}
        {notice ? (
          <div className="rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-4 py-2.5 text-xs text-emerald-100">
            {notice}
          </div>
        ) : null}
        {error ? (
          <div
            role="alert"
            className="rounded-xl border border-rose-500/35 bg-rose-500/10 px-4 py-2.5 text-xs text-rose-100"
          >
            {error}
          </div>
        ) : null}
      </Card>

      {!report ? (
        <EmptyState
          icon={Copy}
          title="Choisissez les dossiers à comparer"
          description="Sélectionnez un ou plusieurs dossiers ci-dessus, puis lancez la recherche. Rien n'est supprimé sans votre confirmation."
        />
      ) : groups.length === 0 ? (
        <EmptyState
          icon={Copy}
          title="Aucun fichier en double"
          description={`${report.scannedFiles.toLocaleString("fr-FR")} fichier(s) parcouru(s) lors de la dernière recherche.`}
        />
      ) : (
        <>
          <Card className="p-5 space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <p className="text-sm text-zinc-200">
                <strong className="text-white tabular-nums">{formatBytes(reclaimable)}</strong>{" "}
                récupérables dans{" "}
                <strong className="tabular-nums">{groups.length.toLocaleString("fr-FR")}</strong>{" "}
                groupe(s) de fichiers identiques
              </p>
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={busy}
                  onClick={() => changeSelection(selectAllBut(groups, "oldest"))}
                >
                  Garder les plus anciens
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={busy}
                  onClick={() => changeSelection(selectAllBut(groups, "newest"))}
                >
                  Garder les plus récents
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  disabled={busy || selected.size === 0}
                  onClick={() => changeSelection(NO_SELECTION)}
                >
                  Tout désélectionner
                </Button>
              </div>
            </div>

            {report.truncated ? (
              <Badge tone="amber">Recherche limitée aux 500 000 premiers fichiers</Badge>
            ) : null}
            {report.totalGroups > GROUP_LIMIT ? (
              <Badge tone="amber">
                {GROUP_LIMIT} groupes les plus volumineux sur{" "}
                {report.totalGroups.toLocaleString("fr-FR")}
              </Badge>
            ) : null}
            {isMacPlatform() ? (
              <p className="text-xs text-zinc-500">
                Sur ce Mac, une copie faite dans le Finder partage souvent son contenu avec
                l&apos;original (clone APFS) et n&apos;occupe pas de place en plus. Mokuro
                n&apos;en compte pas l&apos;espace comme récupérable.
              </p>
            ) : null}

            <div className="flex flex-wrap items-center justify-between gap-3 border-t border-zinc-800/70 pt-4">
              <p className="text-xs text-zinc-300">
                {selected.size === 0
                  ? "Cochez les copies à retirer."
                  : `${selected.size.toLocaleString("fr-FR")} fichier(s) sélectionné(s), ${formatBytes(selectedBytes)} à libérer`}
              </p>
              {confirming ? (
                <div className="flex items-center gap-2">
                  <Button
                    variant="danger"
                    size="sm"
                    disabled={busy}
                    onClick={() => void trashSelection()}
                  >
                    Confirmer l&apos;envoi vers la Corbeille
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    disabled={busy}
                    onClick={() => setConfirming(false)}
                  >
                    Annuler
                  </Button>
                </div>
              ) : (
                <Button
                  variant="danger"
                  size="sm"
                  disabled={busy || selected.size === 0}
                  onClick={() => setConfirming(true)}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                  Mettre à la Corbeille
                </Button>
              )}
            </div>
          </Card>

          {groups.slice(0, visibleCount).map((group) => (
            <Card key={group.id} className="p-4 space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                <span className="font-medium text-zinc-100">
                  {group.files.length} fichiers identiques de {formatBytes(group.sizeBytes)}
                </span>
                {group.reclaimableBytes > 0 ? (
                  <span className="tabular-nums text-zinc-400">
                    {formatBytes(group.reclaimableBytes)} récupérables
                  </span>
                ) : (
                  <Badge tone="sky">Espace déjà partagé, rien à récupérer</Badge>
                )}
              </div>
              <ul className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/80 bg-surface-950/40">
                {group.files.map((file) => {
                  const lastKept = isLastKept(group, file.id, selected);
                  return (
                    <li key={file.id} className="flex items-center gap-3 p-3 text-xs">
                      <input
                        type="checkbox"
                        aria-label={`Sélectionner ${safe(file.path)}`}
                        title={lastKept ? "Au moins un exemplaire doit être conservé" : undefined}
                        checked={selected.has(file.id)}
                        disabled={busy || lastKept}
                        onChange={() => toggleFile(file.id)}
                        className="accent-indigo-500"
                      />
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-2">
                          <span className="truncate font-medium text-zinc-100">{file.name}</span>
                          {lastKept ? <Badge tone="emerald">Conservé</Badge> : null}
                        </div>
                        <div className="truncate font-mono text-[11px] text-zinc-500">
                          {safe(file.path)}
                        </div>
                      </div>
                      {file.modifiedDate ? (
                        <span className="hidden sm:inline tabular-nums text-zinc-500">
                          {file.modifiedDate}
                        </span>
                      ) : null}
                      <button
                        type="button"
                        aria-label={`Ouvrir l'emplacement de ${safe(file.path)}`}
                        title={isMacPlatform() ? "Afficher dans le Finder" : "Afficher dans l'Explorateur"}
                        onClick={() => void openLocation(file)}
                        className="rounded-md p-1.5 text-zinc-400 hover:bg-surface-800 hover:text-white cursor-pointer"
                      >
                        <FolderOpen className="h-3.5 w-3.5" />
                      </button>
                    </li>
                  );
                })}
              </ul>
            </Card>
          ))}

          {groups.length > visibleCount ? (
            <div className="text-center">
              <Button
                variant="secondary"
                size="sm"
                onClick={() => setVisibleCount((count) => count + PAGE_SIZE)}
              >
                Afficher plus de groupes ({groups.length - visibleCount} restants)
              </Button>
            </div>
          ) : null}
        </>
      )}
    </div>
  );
}
