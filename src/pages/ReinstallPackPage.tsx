import { useMemo, useRef, useState } from "react";
import {
  ArrowLeftRight,
  ArrowRight,
  Check,
  Copy,
  Download,
  FileJson,
  PackageCheck,
  RefreshCw,
  Search,
  ShieldCheck,
  Upload,
} from "lucide-react";
import type { InstalledItem, PackageDiscoveryReport } from "../types/inventory";
import { discoverInstalledPackages } from "../services/inventoryService";
import { useSessionState } from "../hooks/useSessionState";
import { useWindowedList } from "../hooks/useWindowedList";
import { compareText } from "../utils/collator";
import { downloadTextFile } from "../utils/exportFiles";
import { useItemAnnotations } from "../utils/itemAnnotations";
import {
  assertImportSize,
  buildMokuroPackManifest,
  buildWingetImportManifest,
  compareInventories,
  parseImportedManifest,
  stableRowKeys,
  type ImportedManifest,
  type MokuroPackItem,
  type WingetPackageRef,
} from "../utils/reinstallPack";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { EmptyState } from "../components/ui/EmptyState";

interface ReinstallPackPageProps {
  items: InstalledItem[];
  onSelectItem: (item: InstalledItem) => void;
}

type ActiveTab = "pack" | "diff";
type PackFilter = "all" | "winget" | "program" | "game";
type DiffFilter = "missing" | "version" | "only_local" | "matching";

function downloadJsonFile(filename: string, payload: unknown) {
  downloadTextFile(filename, `${JSON.stringify(payload, null, 2)}\n`, "application/json");
}

export function ReinstallPackPage({ items, onSelectItem }: ReinstallPackPageProps) {
  const [activeTab, setActiveTab] = useSessionState<ActiveTab>("reinstall.activeTab", "pack");
  const annotations = useItemAnnotations();

  // Découverte winget (commune aux deux onglets)
  const [discovery, setDiscovery] = useSessionState<PackageDiscoveryReport | null>("reinstall.discovery", null);
  const [discovering, setDiscovering] = useSessionState("reinstall.discovering", false);
  const [discoveryError, setDiscoveryError] = useSessionState<string | null>("reinstall.discoveryError", null);

  // Onglet Pack de réinstallation
  const [packLabel, setPackLabel] = useSessionState("reinstall.packLabel", "Pack PC Mokuro");
  const [packSearch, setPackSearch] = useSessionState("reinstall.packSearch", "");
  const [packFilter, setPackFilter] = useSessionState<PackFilter>("reinstall.packFilter", "all");
  const [selectedIds, setSelectedIds] = useSessionState<Set<string>>("reinstall.selectedIds", () => new Set());
  const [hasCustomizedSelection, setHasCustomizedSelection] = useSessionState("reinstall.hasCustomizedSelection", false);
  const [feedback, setFeedback] = useSessionState<string | null>("reinstall.feedback", null);
  const [copyError, setCopyError] = useState<string | null>(null);
  const [copiedKind, setCopiedKind] = useState<"winget" | "mokuro" | null>(null);

  // Onglet Comparateur PC Diff
  const [remoteManifest, setRemoteManifest] = useSessionState<ImportedManifest | null>("reinstall.remoteManifest", null);
  const [pasteInput, setPasteInput] = useSessionState("reinstall.pasteInput", "");
  const [importError, setImportError] = useSessionState<string | null>("reinstall.importError", null);
  const [diffFilter, setDiffFilter] = useSessionState<DiffFilter>("reinstall.diffFilter", "missing");
  const [diffSearch, setDiffSearch] = useSessionState("reinstall.diffSearch", "");
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const itemsById = useMemo(
    () => new Map(items.map((item) => [item.id, item])),
    [items],
  );

  const wingetByItemId = useMemo(
    () => discovery?.matchedByItemId ?? {},
    [discovery],
  );

  const wingetSourceById = useMemo(() => {
    const map = new Map<string, string>();
    for (const pkg of discovery?.packages ?? []) {
      map.set(pkg.packageIdentifier.toLowerCase(), pkg.source);
    }
    return map;
  }, [discovery]);

  // Tant que l'utilisateur n'a pas personnalisé sa sélection, tous les logiciels sont sélectionnés par défaut
  const effectiveSelectedIds = useMemo(() => {
    if (hasCustomizedSelection) {
      return selectedIds;
    }
    return new Set(items.map((item) => item.id));
  }, [hasCustomizedSelection, items, selectedIds]);

  const filteredPackItems = useMemo(() => {
    const q = packSearch.trim().toLowerCase();
    return items
      .filter((item) => {
        if (packFilter === "winget" && !wingetByItemId[item.id]) return false;
        if (packFilter === "program" && item.kind !== "program") return false;
        if (packFilter === "game" && item.kind !== "game") return false;
        if (!q) return true;
        const wid = wingetByItemId[item.id]?.toLowerCase() ?? "";
        return (
          item.name.toLowerCase().includes(q) ||
          (item.publisher?.toLowerCase().includes(q) ?? false) ||
          wid.includes(q)
        );
      })
      .sort((a, b) => compareText(a.name, b.name));
  }, [items, packFilter, packSearch, wingetByItemId]);

  const selectedItems = useMemo(
    () => items.filter((item) => effectiveSelectedIds.has(item.id)),
    [effectiveSelectedIds, items],
  );

  const selectedWingetPackages = useMemo<WingetPackageRef[]>(() => {
    const refs: WingetPackageRef[] = [];
    for (const item of selectedItems) {
      const wid = wingetByItemId[item.id];
      if (!wid) continue;
      refs.push({
        packageIdentifier: wid,
        source: wingetSourceById.get(wid.toLowerCase()) ?? "winget",
      });
    }
    return refs;
  }, [selectedItems, wingetByItemId, wingetSourceById]);

  const matchedWingetCount = useMemo(
    () => items.filter((item) => Boolean(wingetByItemId[item.id])).length,
    [items, wingetByItemId],
  );

  const diffReport = useMemo(() => {
    if (!remoteManifest) return null;
    return compareInventories(items, wingetByItemId, remoteManifest);
  }, [items, remoteManifest, wingetByItemId]);

  const missingWingetRefs = useMemo<WingetPackageRef[]>(() => {
    if (!diffReport) return [];
    return diffReport.missingLocally
      .filter((item): item is typeof item & { wingetId: string } => Boolean(item.wingetId))
      .map((item) => ({
        packageIdentifier: item.wingetId,
        source: item.source === "msstore" ? "msstore" : "winget",
      }));
  }, [diffReport]);

  const runWingetDiscovery = async () => {
    setDiscovering(true);
    setDiscoveryError(null);
    setFeedback(null);
    try {
      const report = await discoverInstalledPackages();
      setDiscovery(report);
      if (report.error) {
        setDiscoveryError(report.error);
      } else {
        const matched = Object.keys(report.matchedByItemId).length;
        setFeedback(
          `${report.packages.length} paquet(s) winget détecté(s) dont ${matched} associé(s) à votre inventaire Mokuro.`,
        );
      }
    } catch (err) {
      setDiscoveryError(
        err instanceof Error
          ? err.message
          : "Impossible d'interroger winget export sur cette machine.",
      );
    } finally {
      setDiscovering(false);
    }
  };

  const toggleItemSelection = (id: string) => {
    const next = new Set(effectiveSelectedIds);
    if (next.has(id)) {
      next.delete(id);
    } else {
      next.add(id);
    }
    setHasCustomizedSelection(true);
    setSelectedIds(next);
  };

  const selectAllVisible = () => {
    const next = new Set(effectiveSelectedIds);
    for (const item of filteredPackItems) {
      next.add(item.id);
    }
    setHasCustomizedSelection(true);
    setSelectedIds(next);
  };

  const selectOnlyWinget = () => {
    const next = new Set<string>();
    for (const item of items) {
      if (wingetByItemId[item.id]) {
        next.add(item.id);
      }
    }
    setHasCustomizedSelection(true);
    setSelectedIds(next);
  };

  const clearSelection = () => {
    setHasCustomizedSelection(true);
    setSelectedIds(new Set());
  };

  const handleDownloadWingetPack = () => {
    const manifest = buildWingetImportManifest(selectedWingetPackages);
    downloadJsonFile("mokuro-winget-pack.json", manifest);
    setFeedback(
      `Manifeste winget import exporté (${selectedWingetPackages.length} paquet(s)). Utilisez : winget import -i mokuro-winget-pack.json`,
    );
  };

  const copyManifest = async (kind: "winget" | "mokuro", manifest: unknown) => {
    setCopyError(null);
    try {
      await navigator.clipboard.writeText(`${JSON.stringify(manifest, null, 2)}\n`);
      setCopiedKind(kind);
      window.setTimeout(() => setCopiedKind(null), 2000);
    } catch {
      setCopyError(
        "Copie impossible : l'accès au presse-papiers a été refusé. Utilisez l'export en fichier.",
      );
    }
  };

  const handleCopyWingetPack = () =>
    copyManifest("winget", buildWingetImportManifest(selectedWingetPackages));

  const handleDownloadMokuroPack = () => {
    const manifest = buildMokuroPackManifest(
      selectedItems,
      wingetByItemId,
      packLabel,
      new Date(),
      annotations,
    );
    downloadJsonFile("mokuro-reinstall-pack.json", manifest);
    setFeedback(
      `Pack Mokuro anonymisé exporté (${manifest.itemCount} logiciel(s), aucun chemin personnel inclus).`,
    );
  };

  const handleCopyMokuroPack = () =>
    copyManifest("mokuro", buildMokuroPackManifest(selectedItems, wingetByItemId, packLabel, new Date(), annotations));

  const handleImportJsonText = (raw: string) => {
    setImportError(null);
    try {
      const parsed = parseImportedManifest(raw);
      setRemoteManifest(parsed);
      setDiffFilter("missing");
    } catch (err) {
      setImportError(err instanceof Error ? err.message : "Impossible d'importer ce fichier JSON.");
    }
  };

  const handleFileChange = async (event: React.ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (!file) return;
    try {
      assertImportSize(file.size);
    } catch (err) {
      setImportError(err instanceof Error ? err.message : "Fichier trop volumineux.");
      event.target.value = "";
      return;
    }
    try {
      const text = await file.text();
      handleImportJsonText(text);
    } catch {
      setImportError("Impossible de lire le fichier sélectionné.");
    } finally {
      event.target.value = "";
    }
  };

  const handleExportMissingWinget = () => {
    if (missingWingetRefs.length === 0) return;
    const manifest = buildWingetImportManifest(missingWingetRefs);
    downloadJsonFile("mokuro-diff-manquants-winget.json", manifest);
    setFeedback(
      `Manifeste winget des logiciels manquants exporté (${missingWingetRefs.length} paquet(s)).`,
    );
  };

  const filteredDiffRows = useMemo(() => {
    if (!diffReport) return [];
    const q = diffSearch.trim().toLowerCase();
    const matchesQuery = (text: string | null | undefined) =>
      !q || (text?.toLowerCase().includes(q) ?? false);

    switch (diffFilter) {
      case "missing":
        return diffReport.missingLocally.filter(
          (item) =>
            matchesQuery(item.name) ||
            matchesQuery(item.publisher) ||
            matchesQuery(item.wingetId),
        );
      case "version":
        return diffReport.versionDiffs.filter(
          (item) =>
            matchesQuery(item.name) ||
            matchesQuery(item.publisher) ||
            matchesQuery(item.wingetId),
        );
      case "only_local":
        return diffReport.onlyLocal.filter(
          (item) =>
            matchesQuery(item.name) ||
            matchesQuery(item.publisher) ||
            matchesQuery(item.wingetId),
        );
      case "matching":
        return diffReport.matching.filter(
          (item) => matchesQuery(item.name) || matchesQuery(item.wingetId),
        );
    }
  }, [diffFilter, diffReport, diffSearch]);
  const visibleDiffRows = useMemo(() => new Set<unknown>(filteredDiffRows), [filteredDiffRows]);

  const diffRowKeys = useMemo(() => {
    const packIdentity = (row: MokuroPackItem) =>
      [row.source, row.wingetId ?? row.steamAppId, row.name].join("|");
    return {
      missing: stableRowKeys(diffReport?.missingLocally ?? [], packIdentity),
      onlyLocal: stableRowKeys(diffReport?.onlyLocal ?? [], packIdentity),
      version: stableRowKeys(diffReport?.versionDiffs ?? [], (row) => row.localItemId),
      matching: stableRowKeys(diffReport?.matching ?? [], (row) => row.localItemId),
    };
  }, [diffReport]);

  const packRows = useWindowedList({ count: filteredPackItems.length, estimateSize: 57 });

  return (
    <div className="mx-auto max-w-7xl space-y-6">
      {/* Bandeau d'en-tête & découverte winget */}
      <Card>
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div className="space-y-1">
            <div className="flex flex-wrap items-center gap-2">
              <PackageCheck className="h-5 w-5 text-indigo-400" />
              <h2 className="text-base font-semibold text-white">
                Pack de réinstallation PC &amp; Comparateur inter-machines
              </h2>
              <Badge tone="emerald">
                <ShieldCheck className="mr-1 h-3 w-3" />
                100 % anonymisé · aucun chemin personnel
              </Badge>
            </div>
            <p className="text-sm text-zinc-400">
              Exportez votre sélection au format officiel{" "}
              <code className="rounded bg-surface-950 px-1.5 py-0.5 text-xs text-indigo-300">
                winget import
              </code>{" "}
              ou Pack Mokuro JSON, puis comparez deux machines pour repérer les logiciels manquants
              et les écarts de versions.
            </p>
          </div>
          <Button
            variant="primary"
            onClick={() => void runWingetDiscovery()}
            disabled={discovering}
          >
            <RefreshCw className={`h-4 w-4 ${discovering ? "animate-spin" : ""}`} />
            {discovering
              ? "Analyse winget…"
              : discovery
                ? `Rafraîchir IDs winget (${matchedWingetCount})`
                : "Détecter les IDs winget"}
          </Button>
        </div>

        {/* Sélecteur d'onglets */}
        <div className="mt-5 flex flex-wrap items-center gap-2 border-t border-zinc-800/80 pt-4">
          <button
            type="button"
            onClick={() => setActiveTab("pack")}
            className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-2 text-sm font-medium transition-colors cursor-pointer ${
              activeTab === "pack"
                ? "border border-indigo-500/35 bg-indigo-500/15 text-indigo-200"
                : "border border-transparent text-zinc-400 hover:bg-surface-800 hover:text-zinc-100"
            }`}
          >
            <FileJson className="h-4 w-4" />
            Pack de réinstallation ({selectedItems.length})
          </button>
          <button
            type="button"
            onClick={() => setActiveTab("diff")}
            className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-2 text-sm font-medium transition-colors cursor-pointer ${
              activeTab === "diff"
                ? "border border-indigo-500/35 bg-indigo-500/15 text-indigo-200"
                : "border border-transparent text-zinc-400 hover:bg-surface-800 hover:text-zinc-100"
            }`}
          >
            <ArrowLeftRight className="h-4 w-4" />
            Comparateur PC Diff
            {diffReport ? (
              <Badge tone="amber" className="ml-1">
                {diffReport.missingLocally.length} manquant(s)
              </Badge>
            ) : null}
          </button>
        </div>

        {discoveryError ? (
          <div className="mt-4 rounded-xl border border-amber-500/30 bg-amber-500/10 px-4 py-3 text-sm text-amber-200">
            {discoveryError}
          </div>
        ) : null}

        {copyError ? (
          <div
            role="alert"
            className="mt-4 rounded-xl border border-rose-500/30 bg-rose-500/10 px-4 py-3 text-sm text-rose-200"
          >
            {copyError}
          </div>
        ) : null}

        {feedback ? (
          <div className="mt-4 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-4 py-3 text-sm text-emerald-200">
            {feedback}
          </div>
        ) : null}
      </Card>

      {activeTab === "pack" ? (
        <div className="space-y-6">
          {/* Panneau d'export */}
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
            <Card className="space-y-4">
              <div className="flex items-start justify-between gap-3">
                <div>
                  <h3 className="text-sm font-semibold text-white">
                    Manifeste officiel <code className="text-indigo-300">winget import</code>
                  </h3>
                  <p className="mt-1 text-xs text-zinc-400">
                    Prêt à réinstaller automatiquement vos logiciels sur un nouvel ordinateur Windows.
                  </p>
                </div>
                <Badge tone={selectedWingetPackages.length > 0 ? "indigo" : "neutral"}>
                  {selectedWingetPackages.length} paquet(s)
                </Badge>
              </div>

              <div className="rounded-lg border border-zinc-800 bg-surface-950/90 px-3 py-2 font-mono text-xs text-zinc-300">
                winget import -i mokuro-winget-pack.json --accept-package-agreements
                --accept-source-agreements
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <Button
                  variant="primary"
                  size="sm"
                  onClick={handleDownloadWingetPack}
                  disabled={selectedWingetPackages.length === 0}
                >
                  <Download className="h-3.5 w-3.5" />
                  Exporter winget import (.json)
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => void handleCopyWingetPack()}
                  disabled={selectedWingetPackages.length === 0}
                >
                  {copiedKind === "winget" ? (
                    <Check className="h-3.5 w-3.5 text-emerald-400" />
                  ) : (
                    <Copy className="h-3.5 w-3.5" />
                  )}
                  {copiedKind === "winget" ? "Copié" : "Copier JSON"}
                </Button>
              </div>
              {!discovery ? (
                <p className="text-xs text-amber-300/90">
                  Cliquez d&apos;abord sur « Détecter les IDs winget » pour associer vos logiciels
                  aux paquets officiels winget.
                </p>
              ) : null}
            </Card>

            <Card className="space-y-4">
              <div className="flex items-start justify-between gap-3">
                <div>
                  <h3 className="text-sm font-semibold text-white">
                    Pack Mokuro JSON anonymisé
                  </h3>
                  <p className="mt-1 text-xs text-zinc-400">
                    Inclut tous les logiciels et jeux sélectionnés (noms, versions, IDs winget/Steam)
                    sans aucun chemin disque personnel, idéal pour le comparateur PC Diff.
                  </p>
                </div>
                <Badge tone="emerald">{selectedItems.length} élément(s)</Badge>
              </div>

              <div className="flex items-center gap-2">
                <label htmlFor="pack-label-input" className="text-xs text-zinc-400 shrink-0">
                  Libellé du PC :
                </label>
                <input
                  id="pack-label-input"
                  type="text"
                  value={packLabel}
                  onChange={(e) => setPackLabel(e.target.value)}
                  maxLength={80}
                  placeholder="Ex. PC Bureau"
                  className="h-8 flex-1 rounded-lg border border-zinc-800 bg-surface-950 px-2.5 text-xs text-zinc-100 placeholder:text-zinc-500 focus:border-indigo-500/60 focus:outline-none"
                />
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <Button
                  variant="primary"
                  size="sm"
                  onClick={handleDownloadMokuroPack}
                  disabled={selectedItems.length === 0}
                >
                  <Download className="h-3.5 w-3.5" />
                  Exporter Pack Mokuro (.json)
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => void handleCopyMokuroPack()}
                  disabled={selectedItems.length === 0}
                >
                  {copiedKind === "mokuro" ? (
                    <Check className="h-3.5 w-3.5 text-emerald-400" />
                  ) : (
                    <Copy className="h-3.5 w-3.5" />
                  )}
                  {copiedKind === "mokuro" ? "Copié" : "Copier JSON"}
                </Button>
              </div>
            </Card>
          </div>

          {/* Liste de sélection des logiciels */}
          <Card className="space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="relative min-w-[240px] flex-1 max-w-md">
                <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-zinc-500" />
                <input
                  type="search"
                  value={packSearch}
                  onChange={(e) => setPackSearch(e.target.value)}
                  placeholder="Filtrer les logiciels ou IDs winget…"
                  aria-label="Filtrer les logiciels du pack"
                  className="h-9 w-full rounded-lg border border-zinc-800 bg-surface-950 pl-9 pr-3 text-sm text-zinc-100 placeholder:text-zinc-500 focus:border-indigo-500/60 focus:outline-none"
                />
              </div>

              <div className="flex flex-wrap items-center gap-1.5">
                {(
                  [
                    ["all", "Tous"],
                    ["winget", "Avec ID winget"],
                    ["program", "Logiciels"],
                    ["game", "Jeux"],
                  ] as const
                ).map(([key, label]) => (
                  <button
                    key={key}
                    type="button"
                    onClick={() => setPackFilter(key)}
                    className={`rounded-lg px-2.5 py-1.5 text-xs font-medium transition-colors cursor-pointer ${
                      packFilter === key
                        ? "bg-indigo-500/20 text-indigo-200 border border-indigo-500/35"
                        : "bg-surface-950 text-zinc-400 border border-zinc-800 hover:text-zinc-200"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>

              <div className="flex flex-wrap items-center gap-1.5">
                <Button variant="ghost" size="sm" onClick={selectAllVisible}>
                  Tout sélectionner
                </Button>
                {matchedWingetCount > 0 ? (
                  <Button variant="ghost" size="sm" onClick={selectOnlyWinget}>
                    Seulement winget ({matchedWingetCount})
                  </Button>
                ) : null}
                <Button variant="ghost" size="sm" onClick={clearSelection}>
                  Aucun
                </Button>
              </div>
            </div>

            {filteredPackItems.length === 0 ? (
              <EmptyState
                icon={PackageCheck}
                title="Aucun logiciel dans cette vue"
                description="Ajustez le filtre ou lancez la détection winget pour voir les paquets compatibles."
              />
            ) : (
              <div
                data-scroll-container
                className="max-h-[460px] overflow-y-auto rounded-xl border border-zinc-800/80 bg-surface-950/50"
              >
                <div
                  ref={packRows.listRef}
                  className="divide-y divide-zinc-800/70 [overflow-anchor:none]"
                  style={{
                    paddingTop: packRows.paddingTop,
                    paddingBottom: packRows.paddingBottom,
                  }}
                >
                  {packRows.indexes.map((index) => {
                    const item = filteredPackItems[index];
                    const checked = effectiveSelectedIds.has(item.id);
                    const wingetId = wingetByItemId[item.id] ?? null;
                    return (
                      <label
                        key={item.id}
                        ref={packRows.rowRef}
                        data-index={index}
                        className="flex items-center justify-between gap-3 px-4 py-2.5 hover:bg-surface-900/70 cursor-pointer"
                      >
                        <div className="flex min-w-0 items-center gap-3">
                          <input
                            type="checkbox"
                            checked={checked}
                            onChange={() => toggleItemSelection(item.id)}
                            className="h-4 w-4 rounded border-zinc-700 bg-surface-950 text-indigo-500 focus:ring-indigo-500"
                          />
                          <div className="min-w-0">
                            <div className="flex items-center gap-2">
                              <span className="truncate text-sm font-medium text-zinc-100">
                                {item.name}
                              </span>
                              {item.version ? (
                                <span className="text-xs font-mono text-zinc-500">
                                  v{item.version}
                                </span>
                              ) : null}
                            </div>
                            <p className="truncate text-xs text-zinc-500">
                              {item.publisher ?? "Éditeur inconnu"}
                            </p>
                          </div>
                        </div>
                        <div className="flex shrink-0 items-center gap-2">
                          {wingetId ? (
                            <Badge tone="indigo" className="font-mono text-[11px]">
                              {wingetId}
                            </Badge>
                          ) : (
                            <Badge tone="neutral">JSON uniquement</Badge>
                          )}
                        </div>
                      </label>
                    );
                  })}
                </div>
              </div>
            )}
          </Card>
        </div>
      ) : (
        <div className="space-y-6">
          {/* Import d'un manifeste distant */}
          <Card className="space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div>
                <h3 className="text-sm font-semibold text-white">
                  Charger l&apos;inventaire d&apos;un autre PC
                </h3>
                <p className="mt-1 text-xs text-zinc-400">
                  Accepte un Pack Mokuro (<code className="text-zinc-300">.json</code>), un export
                  anonymisé Mokuro ou un manifeste officiel{" "}
                  <code className="text-zinc-300">winget export</code>.
                </p>
              </div>
              <div className="flex items-center gap-2">
                <input
                  ref={fileInputRef}
                  type="file"
                  accept=".json,application/json"
                  onChange={(e) => void handleFileChange(e)}
                  className="hidden"
                  aria-label="Importer un manifeste JSON"
                />
                <Button
                  variant="primary"
                  size="sm"
                  onClick={() => fileInputRef.current?.click()}
                >
                  <Upload className="h-3.5 w-3.5" />
                  Importer un fichier JSON
                </Button>
              </div>
            </div>

            <div className="space-y-2">
              <textarea
                value={pasteInput}
                onChange={(e) => setPasteInput(e.target.value)}
                rows={4}
                placeholder='Ou collez directement ici le JSON d’un Pack Mokuro ou d’un manifeste winget…'
                aria-label="Coller un manifeste JSON"
                className="w-full rounded-xl border border-zinc-800 bg-surface-950 p-3 font-mono text-xs text-zinc-200 placeholder:text-zinc-500 focus:border-indigo-500/60 focus:outline-none"
              />
              <div className="flex items-center justify-between gap-2">
                <span className="text-xs text-zinc-500">
                  Comparaison locale uniquement : rien n&apos;est envoyé sur le réseau.
                </span>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => handleImportJsonText(pasteInput)}
                  disabled={pasteInput.trim().length === 0}
                >
                  <ArrowLeftRight className="h-3.5 w-3.5" />
                  Comparer avec ce PC
                </Button>
              </div>
            </div>

            {importError ? (
              <div
                role="alert"
                className="rounded-xl border border-rose-500/30 bg-rose-500/10 px-4 py-3 text-sm text-rose-200"
              >
                {importError}
              </div>
            ) : null}
          </Card>

          {/* Résultats du PC Diff */}
          {diffReport ? (
            <div className="space-y-4">
              <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
                {(
                  [
                    [
                      "missing",
                      "Manquants sur ce PC",
                      diffReport.missingLocally.length,
                      "border-rose-500/30 text-rose-300",
                    ],
                    [
                      "version",
                      "Écarts de version",
                      diffReport.versionDiffs.length,
                      "border-amber-500/30 text-amber-300",
                    ],
                    [
                      "only_local",
                      "Uniquement sur ce PC",
                      diffReport.onlyLocal.length,
                      "border-sky-500/30 text-sky-300",
                    ],
                    [
                      "matching",
                      "Identiques",
                      diffReport.matching.length,
                      "border-emerald-500/30 text-emerald-300",
                    ],
                  ] as const
                ).map(([key, label, count, accent]) => (
                  <button
                    key={key}
                    type="button"
                    onClick={() => setDiffFilter(key)}
                    className={`rounded-xl border p-4 text-left transition-colors cursor-pointer ${
                      diffFilter === key
                        ? `${accent} bg-surface-900`
                        : "border-zinc-800 bg-surface-900/50 text-zinc-400 hover:border-zinc-700"
                    }`}
                  >
                    <p className="text-xs font-medium text-zinc-400">{label}</p>
                    <p className="mt-1 text-2xl font-bold tabular-nums text-white">{count}</p>
                  </button>
                ))}
              </div>

              <Card className="space-y-4">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div className="flex items-center gap-2">
                    <h3 className="text-sm font-semibold text-white">
                      Comparaison avec « {diffReport.remoteLabel} »
                    </h3>
                    <Badge tone="neutral">{diffReport.remoteFormat}</Badge>
                  </div>

                  <div className="flex flex-wrap items-center gap-2">
                    <div className="relative">
                      <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-zinc-500" />
                      <input
                        type="search"
                        value={diffSearch}
                        onChange={(e) => setDiffSearch(e.target.value)}
                        placeholder="Rechercher dans le diff…"
                        aria-label="Rechercher dans le comparateur"
                        className="h-8 rounded-lg border border-zinc-800 bg-surface-950 pl-8 pr-2.5 text-xs text-zinc-100 placeholder:text-zinc-500 focus:border-indigo-500/60 focus:outline-none"
                      />
                    </div>
                    {missingWingetRefs.length > 0 ? (
                      <Button variant="primary" size="sm" onClick={handleExportMissingWinget}>
                        <Download className="h-3.5 w-3.5" />
                        Exporter les manquants ({missingWingetRefs.length} winget)
                      </Button>
                    ) : null}
                  </div>
                </div>

                {filteredDiffRows.length === 0 ? (
                  <EmptyState
                    icon={ArrowLeftRight}
                    title="Aucun élément dans cette catégorie"
                    description="Sélectionnez un autre compteur ci-dessus pour explorer le reste de la comparaison."
                  />
                ) : (
                  <div className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/80 bg-surface-950/50">
                    {diffFilter === "missing"
                      ? diffReport.missingLocally
                          .filter((row) => visibleDiffRows.has(row))
                          .map((item) => (
                            <div
                              key={diffRowKeys.missing.get(item)}
                              className="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
                            >
                              <div className="min-w-0">
                                <p className="truncate text-sm font-medium text-white">
                                  {item.name}
                                </p>
                                <p className="truncate text-xs text-zinc-500">
                                  {item.publisher ?? "Éditeur inconnu"}
                                  {item.version ? ` · v${item.version}` : ""}
                                </p>
                                {item.note ? (
                                  <p className="mt-0.5 truncate text-xs italic text-violet-200/80" title={item.note}>
                                    {item.note}
                                  </p>
                                ) : null}
                              </div>
                              <div className="flex flex-wrap items-center gap-2">
                                {item.tags?.map((tag) => (
                                  <Badge key={tag} tone="violet">
                                    {tag}
                                  </Badge>
                                ))}
                                {item.wingetId ? (
                                  <Badge tone="indigo" className="font-mono text-[11px]">
                                    {item.wingetId}
                                  </Badge>
                                ) : null}
                                <Badge tone="rose">Absent de ce PC</Badge>
                              </div>
                            </div>
                          ))
                      : null}

                    {diffFilter === "version"
                      ? diffReport.versionDiffs
                          .filter((row) => visibleDiffRows.has(row))
                          .map((row) => {
                            const localItem = itemsById.get(row.localItemId);
                            return (
                              <div
                                key={diffRowKeys.version.get(row)}
                                className="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
                              >
                                <div className="min-w-0">
                                  <p className="truncate text-sm font-medium text-white">
                                    {row.name}
                                  </p>
                                  <div className="mt-1 flex items-center gap-2 text-xs font-mono">
                                    <span className="text-zinc-400">Ce PC : {row.localVersion}</span>
                                    <ArrowRight className="h-3 w-3 text-amber-400" />
                                    <span className="text-amber-300">
                                      Autre PC : {row.remoteVersion}
                                    </span>
                                  </div>
                                </div>
                                <div className="flex items-center gap-2">
                                  {row.wingetId ? (
                                    <Badge tone="indigo" className="font-mono text-[11px]">
                                      {row.wingetId}
                                    </Badge>
                                  ) : null}
                                  {localItem ? (
                                    <Button
                                      variant="ghost"
                                      size="sm"
                                      onClick={() => onSelectItem(localItem)}
                                    >
                                      Fiche
                                    </Button>
                                  ) : null}
                                </div>
                              </div>
                            );
                          })
                      : null}

                    {diffFilter === "only_local"
                      ? diffReport.onlyLocal
                          .filter((row) => visibleDiffRows.has(row))
                          .map((item) => (
                            <div
                              key={diffRowKeys.onlyLocal.get(item)}
                              className="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
                            >
                              <div className="min-w-0">
                                <p className="truncate text-sm font-medium text-white">
                                  {item.name}
                                </p>
                                <p className="truncate text-xs text-zinc-500">
                                  {item.publisher ?? "Éditeur inconnu"}
                                  {item.version ? ` · v${item.version}` : ""}
                                </p>
                              </div>
                              <Badge tone="sky">Uniquement local</Badge>
                            </div>
                          ))
                      : null}

                    {diffFilter === "matching"
                      ? diffReport.matching
                          .filter((row) => visibleDiffRows.has(row))
                          .map((row) => {
                            const localItem = itemsById.get(row.localItemId);
                            return (
                              <div
                                key={diffRowKeys.matching.get(row)}
                                className="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
                              >
                                <div className="min-w-0">
                                  <p className="truncate text-sm font-medium text-white">
                                    {row.name}
                                  </p>
                                  {row.version ? (
                                    <p className="text-xs font-mono text-zinc-500">
                                      v{row.version}
                                    </p>
                                  ) : null}
                                </div>
                                <div className="flex items-center gap-2">
                                  <Badge tone="emerald">Identique</Badge>
                                  {localItem ? (
                                    <Button
                                      variant="ghost"
                                      size="sm"
                                      onClick={() => onSelectItem(localItem)}
                                    >
                                      Fiche
                                    </Button>
                                  ) : null}
                                </div>
                              </div>
                            );
                          })
                      : null}
                  </div>
                )}
              </Card>
            </div>
          ) : null}
        </div>
      )}
    </div>
  );
}
