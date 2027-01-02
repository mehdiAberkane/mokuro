import { useMemo, useState } from "react";
import {
  Archive,
  File as FileIcon,
  FileText,
  Film,
  Folder,
  FolderOpen,
  HardDrive,
  Image as ImageIcon,
  Music,
  RefreshCw,
  Search,
  Square,
  Trash2,
} from "lucide-react";
import type {
  AnalyzedFileEntry,
  DiskAnalysisReport,
  DriveVolumeInfo,
  FileTypeCategory,
} from "../../types/inventory";
import {
  analyzeDiskSpace,
  cancelDiskAnalysis,
  openAnalyzedFileLocation,
  pickDiskAnalyzerFolder,
  trashAnalyzedFile,
} from "../../services/inventoryService";
import { useSessionState } from "../../hooks/useSessionState";
import { formatBytes } from "../../utils/format";
import { anonymizePathText } from "../../utils/privacy";
import { Card } from "../ui/Card";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { EmptyState } from "../ui/EmptyState";

interface DiskAnalyzerSectionProps {
  drives: DriveVolumeInfo[];
  privacyMode: boolean;
}

const PRESET_TARGETS: Array<{ id: string; label: string }> = [
  { id: "downloads", label: "Téléchargements" },
  { id: "videos", label: "Vidéos" },
  { id: "documents", label: "Documents" },
  { id: "pictures", label: "Images" },
  { id: "desktop", label: "Bureau" },
  { id: "home", label: "Dossier personnel" },
];

const CATEGORY_COLORS: Record<FileTypeCategory, string> = {
  video: "bg-rose-500",
  archive: "bg-amber-500",
  image: "bg-sky-500",
  document: "bg-indigo-500",
  audio: "bg-emerald-500",
  other: "bg-zinc-500",
};

function CategoryIcon({ category }: { category: FileTypeCategory }) {
  const cls = "h-3.5 w-3.5 shrink-0";
  switch (category) {
    case "video":
      return <Film className={`${cls} text-rose-400`} />;
    case "archive":
      return <Archive className={`${cls} text-amber-400`} />;
    case "image":
      return <ImageIcon className={`${cls} text-sky-400`} />;
    case "document":
      return <FileText className={`${cls} text-indigo-400`} />;
    case "audio":
      return <Music className={`${cls} text-emerald-400`} />;
    default:
      return <FileIcon className={`${cls} text-zinc-400`} />;
  }
}

export function DiskAnalyzerSection({ drives, privacyMode }: DiskAnalyzerSectionProps) {
  const [report, setReport] = useSessionState<DiskAnalysisReport | null>(
    "diskAnalyzer.report",
    null,
  );
  const [scanning, setScanning] = useState(false);
  const [categoryFilter, setCategoryFilter] = useState<"all" | FileTypeCategory>("all");
  const [query, setQuery] = useState("");
  const [confirmTrashId, setConfirmTrashId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const runAnalysis = async (target: string) => {
    setScanning(true);
    setError(null);
    setNotice(null);
    setConfirmTrashId(null);
    setCategoryFilter("all");
    try {
      const res = await analyzeDiskSpace(target);
      if (res.cancelled) {
        setNotice("Analyse interrompue.");
      } else {
        setReport(res);
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(privacyMode ? anonymizePathText(msg) : msg);
    } finally {
      setScanning(false);
    }
  };

  const handlePickFolder = async () => {
    setError(null);
    try {
      const picked = await pickDiskAnalyzerFolder();
      if (picked) {
        await runAnalysis(picked);
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(privacyMode ? anonymizePathText(msg) : msg);
    }
  };

  const handleCancel = async () => {
    try {
      await cancelDiskAnalysis();
    } catch {
      // Hors contexte Tauri
    }
  };

  const handleOpen = async (file: AnalyzedFileEntry) => {
    setError(null);
    try {
      await openAnalyzedFileLocation(file.id);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(privacyMode ? anonymizePathText(msg) : msg);
    }
  };

  const handleTrash = async (file: AnalyzedFileEntry) => {
    setBusyId(file.id);
    setError(null);
    try {
      await trashAnalyzedFile(file.id);
      setConfirmTrashId(null);
      setReport((prev) => {
        if (!prev) return prev;
        return {
          ...prev,
          largestFiles: prev.largestFiles.filter((f) => f.id !== file.id),
          totalBytes: Math.max(0, prev.totalBytes - file.sizeBytes),
          totalFiles: Math.max(0, prev.totalFiles - 1),
        };
      });
      setNotice(`« ${file.name} » envoyé vers la Corbeille (${formatBytes(file.sizeBytes)}).`);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(privacyMode ? anonymizePathText(msg) : msg);
    } finally {
      setBusyId(null);
    }
  };

  const visibleFiles = useMemo(() => {
    if (!report) return [];
    const q = query.trim().toLowerCase();
    return report.largestFiles.filter((f) => {
      if (categoryFilter !== "all" && f.category !== categoryFilter) return false;
      if (q && !f.name.toLowerCase().includes(q) && !f.path.toLowerCase().includes(q)) {
        return false;
      }
      return true;
    });
  }, [report, categoryFilter, query]);

  const maxDirBytes = Math.max(1, report?.largestDirs[0]?.totalBytes ?? 1);

  return (
    <div className="space-y-6">
      <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="space-y-1">
            <h2 className="flex items-center gap-2 text-base font-semibold text-white">
              <HardDrive className="h-4 w-4 text-indigo-400" />
              Analyseur d&apos;espace disque (fichiers &amp; dossiers)
            </h2>
            <p className="text-xs text-zinc-400">
              Scanne un dossier ou un volume local pour afficher la répartition par type de fichier
              et les plus gros fichiers individuels. Les dossiers système et fichiers cloud OneDrive
              non téléchargés sont ignorés.
            </p>
          </div>
          <div className="flex items-center gap-2">
            {scanning ? (
              <Button variant="danger" size="sm" onClick={() => void handleCancel()}>
                <Square className="h-3.5 w-3.5" />
                Annuler le scan
              </Button>
            ) : (
              <Button variant="primary" size="sm" onClick={() => void handlePickFolder()}>
                <FolderOpen className="h-3.5 w-3.5" />
                Choisir un dossier…
              </Button>
            )}
          </div>
        </div>

        {/* Raccourcis dossiers & lecteurs */}
        <div className="flex flex-wrap items-center gap-2">
          {PRESET_TARGETS.map((preset) => (
            <Button
              key={preset.id}
              variant="secondary"
              size="sm"
              disabled={scanning}
              onClick={() => void runAnalysis(preset.id)}
            >
              {preset.label}
            </Button>
          ))}
          {drives.map((d) => (
            <Button
              key={d.drive}
              variant="ghost"
              size="sm"
              disabled={scanning}
              onClick={() => void runAnalysis(d.drive.endsWith("\\") || d.drive === "/" ? d.drive : `${d.drive}\\`)}
            >
              <HardDrive className="h-3.5 w-3.5" />
              Disque {d.drive}
            </Button>
          ))}
        </div>

        {scanning ? (
          <div className="flex items-center gap-2 rounded-xl border border-indigo-500/30 bg-indigo-500/10 px-4 py-3 text-xs text-indigo-100">
            <RefreshCw className="h-4 w-4 animate-spin text-indigo-400" />
            Analyse en cours… Vous pouvez l&apos;interrompre à tout moment.
          </div>
        ) : null}

        {notice ? (
          <div className="rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-4 py-2.5 text-xs text-emerald-100">
            {notice}
          </div>
        ) : null}

        {error ? (
          <div className="rounded-xl border border-rose-500/35 bg-rose-500/10 px-4 py-2.5 text-xs text-rose-100">
            {error}
          </div>
        ) : null}
      </Card>

      {!report ? (
        <EmptyState
          icon={HardDrive}
          title="Sélectionnez un dossier ou un volume à analyser"
          description="Choisissez un raccourci ci-dessus (Téléchargements, Vidéos, Documents…) ou un dossier personnalisé pour repérer vos fichiers les plus volumineux."
        />
      ) : (
        <>
          {/* Synthèse + répartition par type */}
          <Card className="p-5 space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="min-w-0">
                <p className="truncate font-mono text-xs text-zinc-400">
                  {privacyMode ? anonymizePathText(report.rootPath) : report.rootPath}
                </p>
                <p className="mt-0.5 text-sm text-zinc-200">
                  <strong className="text-white tabular-nums">
                    {formatBytes(report.totalBytes)}
                  </strong>{" "}
                  répartis sur{" "}
                  <strong className="tabular-nums">
                    {report.totalFiles.toLocaleString("fr-FR")}
                  </strong>{" "}
                  fichier(s) ({Math.max(1, Math.round(report.durationMs / 100) / 10)} s)
                  {report.truncated ? (
                    <Badge tone="amber" className="ml-2">
                      Scan borné (250 000 fichiers max)
                    </Badge>
                  ) : null}
                </p>
              </div>
              {categoryFilter !== "all" ? (
                <Button variant="ghost" size="sm" onClick={() => setCategoryFilter("all")}>
                  Afficher tous les types
                </Button>
              ) : null}
            </div>

            {/* Barre segmentée */}
            <div className="flex h-3 w-full overflow-hidden rounded-full bg-zinc-800">
              {report.categories
                .filter((c) => c.percent > 0.3)
                .map((c) => (
                  <div
                    key={c.category}
                    className={`${CATEGORY_COLORS[c.category]} h-full`}
                    style={{ width: `${c.percent}%` }}
                    title={`${c.label} : ${formatBytes(c.totalBytes)} (${c.percent.toFixed(1)} %)`}
                  />
                ))}
            </div>

            <div className="grid gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
              {report.categories.map((cat) => {
                const active = categoryFilter === cat.category;
                return (
                  <button
                    key={cat.category}
                    type="button"
                    onClick={() =>
                      setCategoryFilter((prev) => (prev === cat.category ? "all" : cat.category))
                    }
                    className={`flex items-center justify-between gap-2 rounded-xl border px-3 py-2.5 text-left transition-colors cursor-pointer ${
                      active
                        ? "border-indigo-500/60 bg-indigo-500/15"
                        : "border-zinc-800/80 bg-surface-950/50 hover:border-zinc-700"
                    }`}
                  >
                    <div className="flex items-center gap-2 min-w-0">
                      <CategoryIcon category={cat.category} />
                      <div className="min-w-0">
                        <div className="truncate text-xs font-medium text-zinc-100">
                          {cat.label}
                        </div>
                        <div className="text-[11px] text-zinc-500 tabular-nums">
                          {cat.fileCount.toLocaleString("fr-FR")} fichier(s)
                        </div>
                      </div>
                    </div>
                    <div className="text-right shrink-0">
                      <div className="text-xs font-semibold tabular-nums text-zinc-100">
                        {formatBytes(cat.totalBytes)}
                      </div>
                      <div className="text-[11px] tabular-nums text-zinc-500">
                        {cat.percent.toFixed(1)} %
                      </div>
                    </div>
                  </button>
                );
              })}
            </div>
          </Card>

          {/* Top dossiers directs */}
          {report.largestDirs.length > 0 ? (
            <Card className="p-5 space-y-3">
              <h3 className="flex items-center gap-2 text-sm font-semibold text-white">
                <Folder className="h-4 w-4 text-amber-400" />
                Sous-dossiers les plus volumineux ({report.largestDirs.length})
              </h3>
              <div className="space-y-2">
                {report.largestDirs.map((dir) => {
                  const pct = Math.max(2, Math.round((dir.totalBytes / maxDirBytes) * 100));
                  return (
                    <button
                      key={dir.path}
                      type="button"
                      disabled={scanning}
                      onClick={() => void runAnalysis(dir.path)}
                      className="block w-full rounded-lg border border-zinc-800/70 bg-surface-950/40 px-3 py-2 text-left hover:border-indigo-500/40 cursor-pointer"
                    >
                      <div className="flex items-center justify-between gap-2 text-xs">
                        <span className="truncate font-medium text-zinc-100">{dir.name}</span>
                        <span className="shrink-0 tabular-nums text-zinc-300">
                          {formatBytes(dir.totalBytes)}{" "}
                          <span className="text-zinc-500">
                            ({dir.fileCount.toLocaleString("fr-FR")} fichiers)
                          </span>
                        </span>
                      </div>
                      <div className="mt-1.5 h-1.5 overflow-hidden rounded-full bg-zinc-800">
                        <div
                          className="h-full rounded-full bg-indigo-500/80"
                          style={{ width: `${pct}%` }}
                        />
                      </div>
                    </button>
                  );
                })}
              </div>
            </Card>
          ) : null}

          {/* Plus gros fichiers individuels */}
          <Card className="p-5 space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <h3 className="text-sm font-semibold text-white">
                Plus gros fichiers ({visibleFiles.length})
              </h3>
              <div className="relative w-64">
                <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-zinc-500" />
                <input
                  type="text"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  placeholder="Filtrer par nom…"
                  aria-label="Filtrer les plus gros fichiers"
                  className="h-8 w-full rounded-lg border border-zinc-800 bg-surface-950 pl-8 pr-3 text-xs text-zinc-100 placeholder:text-zinc-500"
                />
              </div>
            </div>

            {visibleFiles.length === 0 ? (
              <p className="py-4 text-center text-xs text-zinc-500">
                Aucun fichier ne correspond à ce filtre.
              </p>
            ) : (
              <div className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/80 bg-surface-950/40">
                {visibleFiles.map((file) => {
                  const safePath = privacyMode ? anonymizePathText(file.path) : file.path;
                  const isConfirming = confirmTrashId === file.id;
                  const isBusy = busyId === file.id;
                  return (
                    <div
                      key={file.id}
                      className="flex flex-wrap items-center justify-between gap-3 p-3.5 text-xs"
                    >
                      <div className="flex items-start gap-2.5 min-w-0 flex-1">
                        <div className="mt-0.5">
                          <CategoryIcon category={file.category} />
                        </div>
                        <div className="min-w-0">
                          <div className="flex items-center gap-2 min-w-0">
                            <span className="truncate font-medium text-zinc-100">{file.name}</span>
                            {file.isPackage ? (
                              <Badge tone="neutral">Paquet</Badge>
                            ) : null}
                          </div>
                          <div className="truncate font-mono text-[11px] text-zinc-500">
                            {safePath}
                          </div>
                        </div>
                      </div>

                      <div className="flex items-center gap-3 shrink-0">
                        {file.modifiedDate ? (
                          <span className="hidden sm:inline tabular-nums text-zinc-500">
                            {file.modifiedDate}
                          </span>
                        ) : null}
                        <span className="font-semibold tabular-nums text-zinc-100">
                          {formatBytes(file.sizeBytes)}
                        </span>

                        {isConfirming ? (
                          <div className="flex items-center gap-1.5">
                            <Button
                              variant="danger"
                              size="sm"
                              disabled={isBusy}
                              onClick={() => void handleTrash(file)}
                            >
                              Confirmer Corbeille
                            </Button>
                            <Button
                              variant="ghost"
                              size="sm"
                              disabled={isBusy}
                              onClick={() => setConfirmTrashId(null)}
                            >
                              Annuler
                            </Button>
                          </div>
                        ) : (
                          <div className="flex items-center gap-1">
                            <button
                              type="button"
                              aria-label={`Ouvrir l'emplacement de ${file.name}`}
                              title="Révéler dans l'Explorateur / Finder"
                              onClick={() => void handleOpen(file)}
                              className="rounded-md p-1.5 text-zinc-400 hover:bg-surface-800 hover:text-white cursor-pointer"
                            >
                              <FolderOpen className="h-3.5 w-3.5" />
                            </button>
                            {file.canTrash !== false ? (
                              <button
                                type="button"
                                aria-label={`Mettre ${file.name} à la Corbeille`}
                                title="Envoyer à la Corbeille (réversible)"
                                onClick={() => setConfirmTrashId(file.id)}
                                className="rounded-md p-1.5 text-zinc-400 hover:bg-rose-500/20 hover:text-rose-300 cursor-pointer"
                              >
                                <Trash2 className="h-3.5 w-3.5" />
                              </button>
                            ) : null}
                          </div>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </Card>
        </>
      )}
    </div>
  );
}
