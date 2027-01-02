import { useMemo, useState } from "react";
import {
  AlertTriangle,
  ArrowRight,
  ArrowUpCircle,
  Check,
  Cpu,
  ExternalLink,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  X,
} from "lucide-react";
import type {
  InstalledItem,
  PackageUpdate,
  PackageUpdatesReport,
} from "../types/inventory";
import {
  cancelPackageUpgrade,
  checkPackageUpdates,
  openPackageUpgradeLog,
  upgradePackage,
} from "../services/inventoryService";
import { useSessionState } from "../hooks/useSessionState";
import { isItemObsolete, itemVersionDate } from "../utils/inventoryFilter";
import { daysSinceIsoDate } from "../utils/storageAnalytics";
import { formatItemSize } from "../utils/format";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { EmptyState } from "../components/ui/EmptyState";
import { ItemIcon } from "../components/inventory/ItemIcon";
import { formatPackageManager, isMacPlatform, platformLabels } from "../utils/platform";
import { appendActivityEntry } from "../utils/activityJournal";
import { DriversSection } from "../components/updates/DriversSection";

interface UpdatesPageProps {
  items: InstalledItem[];
  onSelectItem: (item: InstalledItem) => void;
  onRefreshInventory: () => void;
  isScanning?: boolean;
  privacyMode?: boolean;
}

const STALE_INDEX_DAYS = 3;

function formatIndexDate(ms: number): string {
  try {
    return new Date(ms).toLocaleString("fr-FR", {
      day: "2-digit",
      month: "short",
      year: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return new Date(ms).toISOString().slice(0, 10);
  }
}

export function UpdatesPage({
  items,
  onSelectItem,
  onRefreshInventory,
  isScanning = false,
  privacyMode = false,
}: UpdatesPageProps) {
  const mac = isMacPlatform();
  const [activeTab, setActiveTab] = useState<"packages" | "drivers">("packages");
  const [report, setReport] = useSessionState<PackageUpdatesReport | null>("updates.report", null);
  const [checking, setChecking] = useSessionState("updates.checking", false);
  const [upgradingId, setUpgradingId] = useSessionState<string | null>("updates.upgradingId", null);
  const [acceptAgreements, setAcceptAgreements] = useState(false);
  const [error, setError] = useSessionState<string | null>("updates.error", null);
  const [errorLogPath, setErrorLogPath] = useSessionState<string | null>("updates.errorLogPath", null);
  const [notice, setNotice] = useSessionState<string | null>("updates.notice", null);

  const managerName = report ? formatPackageManager(report.manager) : null;

  const itemsById = useMemo(
    () => new Map(items.map((item) => [item.id, item])),
    [items],
  );

  const obsoleteItems = useMemo(() => {
    const nowMs = Date.now();
    return items
      .filter((item) => isItemObsolete(item, nowMs))
      .map((item) => ({
        item,
        ageDays: daysSinceIsoDate(itemVersionDate(item), nowMs) ?? 730,
      }))
      .sort((a, b) => b.ageDays - a.ageDays || (b.item.sizeBytes ?? 0) - (a.item.sizeBytes ?? 0));
  }, [items]);

  const runCheck = async () => {
    setChecking(true);
    setError(null);
    setErrorLogPath(null);
    setNotice(null);
    try {
      const res = await checkPackageUpdates();
      setReport(res);
      if (res.error) {
        setError(res.error);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setChecking(false);
    }
  };

  const handleUpgrade = async (pkg: PackageUpdate) => {
    setUpgradingId(pkg.packageId);
    setError(null);
    setErrorLogPath(null);
    setNotice(null);
    try {
      const res = await upgradePackage(pkg.packageId, acceptAgreements);
      if (res.success) {
        setReport((prev) =>
          prev
            ? {
                ...prev,
                updates: prev.updates.filter((u) => u.packageId !== pkg.packageId),
              }
            : prev,
        );
        setNotice(res.message);
        appendActivityEntry({
          category: "update",
          title: pkg.name,
          subtitle: `${pkg.currentVersion} → ${pkg.availableVersion} (${managerName || "paquet"})`,
          detail: pkg.packageId,
          status: "done",
        });
      } else {
        setError(`${pkg.name} : ${res.message}`);
        setErrorLogPath(res.logPath ?? null);
        const isCancelled =
          /annul/i.test(res.message) && !/processus utilisent encore/i.test(res.message);
        appendActivityEntry({
          category: "update",
          title: pkg.name,
          subtitle: `${pkg.currentVersion} → ${pkg.availableVersion} (${managerName || "paquet"})`,
          detail: pkg.packageId,
          status: isCancelled ? "cancelled" : "failed",
          error: res.message,
        });
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(`${pkg.name} : ${msg}`);
      appendActivityEntry({
        category: "update",
        title: pkg.name,
        subtitle: `${pkg.currentVersion} → ${pkg.availableVersion} (${managerName || "paquet"})`,
        detail: pkg.packageId,
        status: "failed",
        error: msg,
      });
    } finally {
      setUpgradingId(null);
    }
  };

  const handleOpenErrorLog = async () => {
    if (!errorLogPath) return;
    try {
      await openPackageUpgradeLog(errorLogPath);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleCancelUpgrade = async () => {
    try {
      await cancelPackageUpgrade();
    } catch {
      // Hors contexte Tauri
    }
  };

  const matchedCount = useMemo(
    () => report?.updates.filter((u) => u.matchedItemId !== null).length ?? 0,
    [report],
  );

  const indexAgeDays = useMemo(() => {
    if (!report?.indexUpdatedAtMs) return null;
    const referenceMs = Math.max(report.checkedAtMs, Date.now());
    const diffMs = Math.max(0, referenceMs - report.indexUpdatedAtMs);
    return Math.floor(diffMs / 86_400_000);
  }, [report]);

  const isIndexStale = indexAgeDays !== null && indexAgeDays >= STALE_INDEX_DAYS;
  const hasUnreliableIndex = isIndexStale || Boolean(report?.indexWarning);

  return (
    <div className="mx-auto max-w-7xl space-y-6">
      {!mac ? (
        <div
          className="inline-flex rounded-xl border border-zinc-800 bg-surface-900/80 p-1"
          role="tablist"
          aria-label="Sections de mises à jour"
        >
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === "packages"}
            onClick={() => setActiveTab("packages")}
            className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-1.5 text-xs font-medium transition-colors cursor-pointer ${
              activeTab === "packages"
                ? "bg-indigo-600 text-white"
                : "text-zinc-400 hover:text-zinc-100"
            }`}
          >
            <ArrowUpCircle className="h-3.5 w-3.5" />
            <span>Logiciels ({managerName || "winget"})</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === "drivers"}
            onClick={() => setActiveTab("drivers")}
            className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-1.5 text-xs font-medium transition-colors cursor-pointer ${
              activeTab === "drivers"
                ? "bg-indigo-600 text-white"
                : "text-zinc-400 hover:text-zinc-100"
            }`}
          >
            <Cpu className="h-3.5 w-3.5" />
            <span>Pilotes matériels (Windows Update)</span>
          </button>
        </div>
      ) : null}

      {!mac && activeTab === "drivers" ? (
        <DriversSection privacyMode={privacyMode} />
      ) : (
        <>
      {/* Header card */}
      <Card className="p-5">
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div className="space-y-1">
            <div className="flex items-center gap-2">
              <ArrowUpCircle className="h-4 w-4 text-indigo-400" />
              <h2 className="text-base font-semibold text-white">
                Centre de mises à jour logicielles{managerName ? ` (${managerName})` : ""}
              </h2>
            </div>
            <p className="text-xs text-zinc-400">
              Interroge le gestionnaire de paquets du système de manière asynchrone sans shell pour repérer les logiciels obsolètes (
              <code className="font-mono text-zinc-300">vActuelle → vCible</code>) et lancer la mise
              à jour à la demande.
            </p>
          </div>

          <Button
            variant="primary"
            size="sm"
            disabled={checking || upgradingId !== null}
            onClick={() => void runCheck()}
          >
            <RefreshCw className={`h-4 w-4 ${checking ? "animate-spin" : ""}`} />
            <span>
              {checking
                ? "Vérification…"
                : managerName
                  ? `Revérifier (${managerName})`
                  : "Rechercher les mises à jour"}
            </span>
          </Button>
        </div>
      </Card>

      {error ? (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-rose-500/35 bg-rose-500/10 px-4 py-3 text-xs text-rose-200">
          <div className="flex items-start gap-2 min-w-0 flex-1">
            <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-rose-400" />
            <p className="break-words">{error}</p>
          </div>
          {errorLogPath ? (
            <Button variant="secondary" size="sm" onClick={() => void handleOpenErrorLog()}>
              <ExternalLink className="h-3.5 w-3.5" />
              <span>Ouvrir le journal</span>
            </Button>
          ) : null}
        </div>
      ) : null}

      {notice ? (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-4 py-3 text-xs text-emerald-200">
          <div className="flex items-start gap-2 min-w-0 flex-1">
            <Check className="mt-0.5 h-4 w-4 shrink-0 text-emerald-400" />
            <p>{notice}</p>
          </div>
          <Button variant="secondary" size="sm" disabled={isScanning} onClick={onRefreshInventory}>
            <RefreshCw className="h-3.5 w-3.5" />
            <span>Rafraîchir l&apos;inventaire</span>
          </Button>
        </div>
      ) : null}

      {/* KPIs */}
      <section className="grid gap-4 sm:grid-cols-3" aria-label="Synthèse mises à jour">
        <Card className="p-5">
          <p className="text-xs font-medium text-zinc-400">Mises à jour des paquets</p>
          <p className="mt-2 text-2xl font-semibold text-white tabular-nums">
            {report ? report.updates.length : "—"}
          </p>
          <p className="mt-1 text-xs text-zinc-500">
            {report
              ? `${matchedCount} reliée(s) à votre inventaire`
              : "Lancez une vérification"}
          </p>
        </Card>

        <Card className="p-5">
          <p className="text-xs font-medium text-zinc-400">Logiciels obsolètes (&gt; 2 ans)</p>
          <p className="mt-2 text-2xl font-semibold text-amber-300 tabular-nums">
            {obsoleteItems.length}
          </p>
          <p className="mt-1 text-xs text-zinc-500">
            {mac ? "Version antérieure à 730 jours" : "Date d'installation antérieure à 730 jours"}
          </p>
        </Card>

        <Card className="p-5">
          <p className="text-xs font-medium text-zinc-400">Vérification des signatures</p>
          <p className="mt-2 text-sm font-semibold text-emerald-300">{platformLabels().signatureCheck}</p>
          <p className="mt-1 text-xs text-zinc-500">
            Ouvrez la fiche d&apos;un programme pour inspecter sa signature numérique
          </p>
        </Card>
      </section>

      {/* Liste des mises à jour du gestionnaire de paquets */}
      <section className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-sm font-semibold text-white">
            Mises à jour détectées{managerName ? ` par ${managerName}` : ""}
          </h3>
          {report?.indexUpdatedAtMs ? (
            <Badge tone={isIndexStale ? "amber" : "neutral"}>
              Index {managerName ?? "local"} : {formatIndexDate(report.indexUpdatedAtMs)}
            </Badge>
          ) : null}
        </div>

        {report?.indexWarning ? (
          <div className="flex items-start gap-2 rounded-xl border border-amber-500/35 bg-amber-500/10 px-4 py-3 text-xs text-amber-200">
            <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
            <p>{report.indexWarning}</p>
          </div>
        ) : null}

        {isIndexStale && indexAgeDays !== null ? (
          <div className="flex items-start gap-2 rounded-xl border border-amber-500/35 bg-amber-500/10 px-4 py-3 text-xs text-amber-200">
            <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
            <p>
              L&apos;index local {managerName ?? "du gestionnaire"} date de {indexAgeDays} jour(s)
              : des mises à jour récentes peuvent ne pas apparaître. Relancez « Revérifier » avec
              une connexion réseau.
            </p>
          </div>
        ) : null}

        {!report ? (
          <EmptyState
            icon={ArrowUpCircle}
            title="Vérifiez vos logiciels"
            description="Cliquez sur « Rechercher les mises à jour » pour comparer les versions installées avec le catalogue du gestionnaire de paquets."
            action={
              <Button variant="primary" size="sm" disabled={checking} onClick={() => void runCheck()}>
                <RefreshCw className="h-4 w-4" />
                <span>Lancer la vérification</span>
              </Button>
            }
          />
        ) : !report.managerAvailable && !report.error ? (
          <EmptyState
            icon={ArrowUpCircle}
            title="Aucun gestionnaire de paquets détecté"
            description="Les mises à jour par gestionnaire de paquets apparaîtront ici dès qu'il sera installé sur cette machine."
          />
        ) : report.updates.length === 0 ? (
          <EmptyState
            icon={hasUnreliableIndex ? AlertTriangle : ShieldCheck}
            title={
              hasUnreliableIndex
                ? "Aucune mise à jour dans l'index local (non confirmé)"
                : "Tous vos paquets sont à jour"
            }
            description={
              hasUnreliableIndex
                ? `L'index local de ${managerName ?? "ce gestionnaire"} est ancien ou n'a pas pu être rafraîchi : impossible de confirmer qu'aucune mise à jour n'attend.`
                : `Aucune mise à jour en attente n'a été remontée par ${managerName ?? "le gestionnaire de paquets"}.`
            }
          />
        ) : (
          <div className="space-y-2.5">
            {(report.skippedCount ?? 0) > 0 ? (
              <div className="flex items-start gap-2 rounded-xl border border-amber-500/35 bg-amber-500/10 px-4 py-3 text-xs text-amber-200">
                <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
                <p>
                  {report.skippedCount} paquet(s) n&apos;ont pas pu être listés car leur
                  identifiant a été tronqué dans la sortie de {managerName ?? "winget"}.
                </p>
              </div>
            ) : null}

            {report.manager === "winget" ? (
              <label className="flex items-start gap-2.5 rounded-xl border border-zinc-800/80 bg-surface-900/70 px-4 py-3 text-xs text-zinc-300 cursor-pointer">
                <input
                  type="checkbox"
                  checked={acceptAgreements}
                  onChange={(e) => setAcceptAgreements(e.target.checked)}
                  className="mt-0.5 h-3.5 w-3.5 rounded border-zinc-700 bg-surface-950 text-indigo-500 focus:ring-indigo-500"
                />
                <span>
                  Accepter les conditions de licence des éditeurs (
                  <code className="font-mono text-[11px] text-zinc-400">
                    --accept-package-agreements
                  </code>
                  ) lors des mises à jour winget.
                </span>
              </label>
            ) : null}

            {report.updates.map((pkg) => {
              const matchedItem = pkg.matchedItemId
                ? (itemsById.get(pkg.matchedItemId) ?? null)
                : null;
              const isUpgrading = upgradingId === pkg.packageId;

              return (
                <Card key={pkg.packageId} className="p-4">
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="flex items-center gap-3 min-w-0 flex-1">
                      {matchedItem ? <ItemIcon item={matchedItem} size="sm" /> : null}
                      <div className="min-w-0">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="truncate text-sm font-semibold text-white">
                            {pkg.name}
                          </span>
                          <Badge tone="neutral">{pkg.source}</Badge>
                        </div>
                        <div className="mt-1 flex flex-wrap items-center gap-2 text-xs">
                          <code className="font-mono text-zinc-500">{pkg.packageId}</code>
                          <span className="inline-flex items-center gap-1.5 font-mono">
                            <span className="text-zinc-400">{pkg.currentVersion}</span>
                            <ArrowRight className="h-3 w-3 text-indigo-400" />
                            <span className="font-semibold text-emerald-300">
                              {pkg.availableVersion}
                            </span>
                          </span>
                        </div>
                      </div>
                    </div>

                    <div className="flex items-center gap-2 shrink-0">
                      {matchedItem ? (
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => onSelectItem(matchedItem)}
                        >
                          <ExternalLink className="h-3.5 w-3.5" />
                          <span>Fiche</span>
                        </Button>
                      ) : null}
                      <Button
                        variant="primary"
                        size="sm"
                        disabled={upgradingId !== null}
                        onClick={() => void handleUpgrade(pkg)}
                      >
                        <RefreshCw className={`h-3.5 w-3.5 ${isUpgrading ? "animate-spin" : ""}`} />
                        <span>{isUpgrading ? "Mise à jour…" : "Mettre à jour"}</span>
                      </Button>
                      {isUpgrading ? (
                        <Button
                          variant="danger"
                          size="sm"
                          onClick={() => void handleCancelUpgrade()}
                        >
                          <X className="h-3.5 w-3.5" />
                          <span>Annuler</span>
                        </Button>
                      ) : null}
                    </div>
                  </div>
                </Card>
              );
            })}
          </div>
        )}
      </section>

      {/* Obsolete > 2 years section */}
      <section className="space-y-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <AlertTriangle className="h-4 w-4 text-amber-400" />
            <h3 className="text-sm font-semibold text-white">
              Logiciels obsolètes (non mis à jour depuis &gt; 2 ans)
            </h3>
          </div>
          <span className="text-xs text-zinc-500">{obsoleteItems.length} élément(s)</span>
        </div>

        {obsoleteItems.length === 0 ? (
          <Card className="p-4 text-xs text-zinc-400">
            Aucun logiciel installé ou mis à jour il y a plus de 2 ans détecté.
          </Card>
        ) : (
          <div className="grid gap-2.5 sm:grid-cols-2">
            {obsoleteItems.slice(0, 12).map(({ item, ageDays }) => (
              <button
                key={item.id}
                type="button"
                onClick={() => onSelectItem(item)}
                className="flex items-center justify-between gap-3 rounded-xl border border-zinc-800/80 bg-surface-900/70 p-3.5 text-left transition-colors hover:border-amber-500/40 hover:bg-surface-850 cursor-pointer"
              >
                <div className="flex items-center gap-2.5 min-w-0">
                  <ItemIcon item={item} size="sm" />
                  <div className="min-w-0">
                    <div className="truncate text-sm font-medium text-zinc-100">{item.name}</div>
                    <div className="truncate text-xs text-zinc-500">
                      {item.versionDate ? "Version du" : "Installé le"} {itemVersionDate(item)} ({Math.floor(ageDays / 365)} an(s))
                    </div>
                  </div>
                </div>
                <div className="flex items-center gap-2 shrink-0">
                  <Badge tone="amber">&gt; 2 ans</Badge>
                  <span className="text-xs font-medium text-zinc-300 tabular-nums">
                    {formatItemSize(item)}
                  </span>
                </div>
              </button>
            ))}
          </div>
        )}
      </section>
        </>
      )}
    </div>
  );
}
