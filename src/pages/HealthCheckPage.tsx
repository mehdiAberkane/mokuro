import { useMemo, useRef, useState, type ReactNode } from "react";
import {
  AlertTriangle,
  ArrowRight,
  ArrowUpCircle,
  Eraser,
  HeartPulse,
  Power,
  RefreshCw,
  ShieldAlert,
  Square,
  Trash2,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import type { PageId } from "../types/navigation";
import type {
  BrowserCleanReport,
  InstalledItem,
  OrphanScanReport,
  PackageUpdatesReport,
  StartupManagerReport,
  SystemCleanReport,
} from "../types/inventory";
import {
  cancelItemSignature,
  cancelOrphanScan,
  checkPackageUpdates,
  closeBrowser,
  executeBrowserClean,
  executeSystemClean,
  listStartupEntries,
  scanBrowserClean,
  scanOrphanLeftovers,
  scanSystemClean,
  trashOrphanLeftover,
  verifyItemSignature,
} from "../services/inventoryService";
import { useSessionState } from "../hooks/useSessionState";
import { formatBytes } from "../utils/format";
import {
  activeStartupEntries,
  buildCleanupItems,
  removeOrphans,
  signatureProblem,
  sumBytes,
  unreadableBrowsers,
  type CleanupItem,
} from "../utils/healthCheck";
import { isItemObsolete, itemVersionDate } from "../utils/inventoryFilter";
import { anonymizePathText } from "../utils/privacy";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { Card } from "../components/ui/Card";
import { EmptyState } from "../components/ui/EmptyState";

interface HealthCheckPageProps {
  items: InstalledItem[];
  privacyMode: boolean;
  onNavigate: (page: PageId) => void;
  onSelectItem: (item: InstalledItem) => void;
}

type StepId = "system" | "browsers" | "orphans" | "updates" | "startup";
type StepState = "running" | "done" | { error: string };

const STEPS: Array<{ id: StepId; label: string }> = [
  { id: "system", label: "Caches du système" },
  { id: "browsers", label: "Caches des navigateurs" },
  { id: "orphans", label: "Résidus de programmes désinstallés" },
  { id: "updates", label: "Mises à jour" },
  { id: "startup", label: "Démarrage" },
];

const PREVIEW_COUNT = 8;
const SIGNATURE_WORKERS = 3;
const NOTHING_EXCLUDED: ReadonlySet<string> = new Set();

interface CleanupResult {
  freedBytes: number;
  trashedBytes: number;
  trashedCount: number;
  skippedCount: number;
  errors: string[];
}

interface SignatureCheck {
  running: boolean;
  checked: number;
  total: number;
  problems: Array<{ id: string; label: string }>;
}

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function Section({
  icon: Icon,
  title,
  summary,
  action,
  children,
}: {
  icon: LucideIcon;
  title: string;
  summary: ReactNode;
  action?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <Card className="p-5 space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-1">
          <h3 className="flex items-center gap-2 text-sm font-semibold text-white">
            <Icon className="h-4 w-4 text-indigo-400" />
            {title}
          </h3>
          <div className="text-xs text-zinc-400">{summary}</div>
        </div>
        {action}
      </div>
      {children}
    </Card>
  );
}

function PreviewList({ rows }: { rows: Array<{ id: string; content: ReactNode }> }) {
  if (rows.length === 0) return null;
  return (
    <ul className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/80 bg-surface-950/40 text-xs">
      {rows.slice(0, PREVIEW_COUNT).map((row) => (
        <li key={row.id} className="flex items-center justify-between gap-3 px-3.5 py-2.5">
          {row.content}
        </li>
      ))}
      {rows.length > PREVIEW_COUNT ? (
        <li className="px-3.5 py-2.5 text-zinc-500">
          et {(rows.length - PREVIEW_COUNT).toLocaleString("fr-FR")} autre(s)
        </li>
      ) : null}
    </ul>
  );
}

export function HealthCheckPage({
  items,
  privacyMode,
  onNavigate,
  onSelectItem,
}: HealthCheckPageProps) {
  // Mêmes clés que les pages dédiées : leurs résultats et ceux du bilan ne divergent jamais.
  const [system, setSystem] = useSessionState<SystemCleanReport | null>("systemClean.report", null);
  const [browsers, setBrowsers] = useSessionState<BrowserCleanReport | null>(
    "browserClean.report",
    null,
  );
  const [orphans, setOrphans] = useSessionState<OrphanScanReport | null>("leftovers.report", null);
  const [updates, setUpdates] = useSessionState<PackageUpdatesReport | null>("updates.report", null);
  const [orphansScanning, setOrphansScanning] = useSessionState("leftovers.scanning", false);
  const [updatesChecking, setUpdatesChecking] = useSessionState("updates.checking", false);
  const [upgradingId] = useSessionState<string | null>("updates.upgradingId", null);

  const [startup, setStartup] = useSessionState<StartupManagerReport | null>("health.startup", null);
  const [steps, setSteps] = useSessionState<Partial<Record<StepId, StepState>>>("health.steps", {});
  const [scanning, setScanning] = useSessionState("health.scanning", false);
  const [cleaning, setCleaning] = useSessionState("health.cleaning", false);
  const [excluded, setExcluded] = useSessionState("health.excluded", NOTHING_EXCLUDED);
  const [result, setResult] = useSessionState<CleanupResult | null>("health.result", null);
  const [signatures, setSignatures] = useSessionState<SignatureCheck | null>(
    "health.signatures",
    null,
  );
  const [confirming, setConfirming] = useState(false);
  const [confirmCloseBrowserId, setConfirmCloseBrowserId] = useState<string | null>(null);
  const [closingBrowserId, setClosingBrowserId] = useState<string | null>(null);
  const [browserCloseError, setBrowserCloseError] = useState<string | null>(null);
  const signatureRun = useRef<{ stopped: boolean; active: Set<string> } | null>(null);

  const handleCloseBrowserFromHealth = async (browserId: string) => {
    setClosingBrowserId(browserId);
    setConfirmCloseBrowserId(null);
    setBrowserCloseError(null);
    try {
      const res = await closeBrowser(browserId);
      await runStep("browsers", async () => setBrowsers(await scanBrowserClean()));
      if (!res.closed) {
        setBrowserCloseError(
          `${res.browserName} semble toujours actif. Fermez-le manuellement puis relancez le bilan.`,
        );
      }
    } catch (err) {
      setBrowserCloseError(safe(errorText(err)));
    } finally {
      setClosingBrowserId(null);
    }
  };

  const safe = (text: string) => (privacyMode ? anonymizePathText(text) : text);
  const stepError = (id: StepId) => {
    const state = steps[id];
    return typeof state === "object" ? safe(state.error) : null;
  };

  const runStep = async (id: StepId, task: () => Promise<void>) => {
    setSteps((prev) => ({ ...prev, [id]: "running" }));
    try {
      await task();
      setSteps((prev) => ({ ...prev, [id]: "done" }));
    } catch (err) {
      setSteps((prev) => ({ ...prev, [id]: { error: errorText(err) } }));
    }
  };

  const scanCaches = () => [
    runStep("system", async () => setSystem(await scanSystemClean())),
    runStep("browsers", async () => setBrowsers(await scanBrowserClean())),
  ];

  const runCheck = async () => {
    setScanning(true);
    setConfirming(false);
    setResult(null);
    setExcluded(NOTHING_EXCLUDED);
    setOrphansScanning(true);
    setUpdatesChecking(true);
    await Promise.all([
      ...scanCaches(),
      runStep("orphans", async () => {
        try {
          const report = await scanOrphanLeftovers();
          if (report.cancelled) throw new Error("Recherche interrompue.");
          setOrphans(report);
        } finally {
          setOrphansScanning(false);
        }
      }),
      runStep("updates", async () => {
        try {
          const report = await checkPackageUpdates();
          setUpdates(report);
          if (report.error) throw new Error(report.error);
        } finally {
          setUpdatesChecking(false);
        }
      }),
      runStep("startup", async () => setStartup(await listStartupEntries())),
    ]);
    setScanning(false);
  };

  const hasRun = Object.keys(steps).length > 0;
  // Une étape en échec ne montre pas les résultats, périmés, d'un passage précédent.
  const cleanup = useMemo(
    () =>
      buildCleanupItems(
        steps.system === "done" ? system : null,
        steps.browsers === "done" ? browsers : null,
        steps.orphans === "done" ? orphans : null,
      ),
    [steps, system, browsers, orphans],
  );
  const available = cleanup.filter((item) => item.blocked === null);
  const selected = available.filter((item) => !excluded.has(item.key));
  const caches = selected.filter((item) => item.kind !== "orphan");
  const leftovers = selected.filter((item) => item.kind === "orphan");

  const toggle = (key: string) => {
    setConfirming(false);
    setExcluded((prev) => {
      const next = new Set(prev);
      if (!next.delete(key)) next.add(key);
      return next;
    });
  };

  const runCleanup = async () => {
    setCleaning(true);
    setConfirming(false);
    const outcome: CleanupResult = {
      freedBytes: 0,
      trashedBytes: 0,
      trashedCount: 0,
      skippedCount: 0,
      errors: [],
    };
    const ids = (kind: CleanupItem["kind"]) =>
      selected.filter((item) => item.kind === kind).map((item) => item.targetId);

    const systemIds = ids("system");
    if (systemIds.length > 0) {
      try {
        const report = await executeSystemClean(systemIds);
        outcome.freedBytes += report.totalFreedBytes;
        outcome.skippedCount += report.totalSkippedCount;
        for (const entry of report.results) {
          if (entry.error) outcome.errors.push(`${entry.label} : ${entry.error}`);
        }
      } catch (err) {
        outcome.errors.push(errorText(err));
      }
    }
    const browserIds = ids("browser");
    if (browserIds.length > 0) {
      try {
        const report = await executeBrowserClean(browserIds, []);
        outcome.freedBytes += report.totalFreedBytes;
        outcome.skippedCount += report.totalSkippedCount;
      } catch (err) {
        outcome.errors.push(errorText(err));
      }
    }
    const trashed = new Set<string>();
    for (const item of leftovers) {
      try {
        await trashOrphanLeftover(item.targetId);
        trashed.add(item.targetId);
        outcome.trashedBytes += item.sizeBytes;
      } catch (err) {
        outcome.errors.push(`${item.label} : ${errorText(err)}`);
      }
    }
    outcome.trashedCount = trashed.size;
    setOrphans((prev) => prev && removeOrphans(prev, trashed));
    setResult(outcome);
    await Promise.all(scanCaches());
    setCleaning(false);
  };

  const programs = useMemo(() => items.filter((item) => item.kind === "program"), [items]);
  const obsolete = useMemo(() => programs.filter((item) => isItemObsolete(item)), [programs]);
  const itemsById = useMemo(() => new Map(items.map((item) => [item.id, item])), [items]);

  const checkSignatures = async () => {
    const run = { stopped: false, active: new Set<string>() };
    signatureRun.current = run;
    const queue = programs.map((item) => item.id);
    setSignatures({ running: true, checked: 0, total: queue.length, problems: [] });
    const worker = async () => {
      for (let id = queue.shift(); id !== undefined && !run.stopped; id = queue.shift()) {
        run.active.add(id);
        const label = await verifyItemSignature(id).then(signatureProblem, () => null);
        run.active.delete(id);
        if (run.stopped) return;
        const problem = label ? [{ id, label }] : [];
        setSignatures(
          (prev) =>
            prev && {
              ...prev,
              checked: prev.checked + 1,
              problems: [...prev.problems, ...problem],
            },
        );
      }
    };
    await Promise.all(Array.from({ length: SIGNATURE_WORKERS }, worker));
    setSignatures((prev) => prev && { ...prev, running: false });
  };

  const stopSignatures = () => {
    const run = signatureRun.current;
    if (!run) return;
    run.stopped = true;
    for (const id of run.active) cancelItemSignature(id).catch(() => {});
  };

  const itemRow = (item: InstalledItem, note: string) => (
    <>
      <button
        type="button"
        onClick={() => onSelectItem(item)}
        className="min-w-0 truncate text-left font-medium text-zinc-100 hover:text-indigo-300 cursor-pointer"
      >
        {item.name}
      </button>
      <span className="shrink-0 text-zinc-500">{note}</span>
    </>
  );

  const goTo = (page: PageId, label: string) => (
    <Button variant="secondary" size="sm" onClick={() => onNavigate(page)}>
      {label}
      <ArrowRight className="h-3.5 w-3.5" />
    </Button>
  );

  const unreadable = unreadableBrowsers(browsers);
  const startupEntries = activeStartupEntries(startup?.entries ?? []);
  const cleanupErrors = (["system", "browsers", "orphans"] as const).filter((id) => stepError(id));
  const busy = scanning || cleaning;
  const blockedByOtherPage = !scanning && (orphansScanning || updatesChecking || upgradingId !== null);

  return (
    <div className="mx-auto max-w-7xl space-y-6">
      <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="max-w-3xl space-y-1">
            <h2 className="flex items-center gap-2 text-base font-semibold text-white">
              <HeartPulse className="h-4 w-4 text-indigo-400" />
              Bilan de santé
            </h2>
            <p className="text-xs text-zinc-400">
              Vérifie en une fois l&apos;espace récupérable, les mises à jour, le démarrage et les
              logiciels anciens. Le bilan ne modifie rien : vous choisissez ensuite quoi nettoyer.
            </p>
          </div>
          <div className="flex items-center gap-2">
            {scanning && steps.orphans === "running" ? (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => void cancelOrphanScan().catch(() => {})}
              >
                <Square className="h-3.5 w-3.5" />
                Passer les résidus
              </Button>
            ) : null}
            <Button
              variant="primary"
              size="sm"
              disabled={busy || blockedByOtherPage}
              onClick={() => void runCheck()}
            >
              <RefreshCw className={`h-3.5 w-3.5 ${scanning ? "animate-spin" : ""}`} />
              {scanning ? "Bilan en cours…" : hasRun ? "Refaire le bilan" : "Lancer le bilan"}
            </Button>
          </div>
        </div>
        {blockedByOtherPage ? (
          <p className="text-xs text-amber-200">
            Une recherche ou une mise à jour est déjà en cours dans une autre page.
          </p>
        ) : null}
        {scanning ? (
          <ul role="status" className="flex flex-wrap gap-2 text-xs">
            {STEPS.map((step) => {
              const state = steps[step.id];
              return (
                <li key={step.id}>
                  <Badge
                    tone={state === "done" ? "emerald" : typeof state === "object" ? "amber" : "neutral"}
                  >
                    {state === "running" ? <RefreshCw className="h-3 w-3 animate-spin" /> : null}
                    {step.label}
                  </Badge>
                </li>
              );
            })}
          </ul>
        ) : null}
      </Card>

      {!hasRun ? (
        <EmptyState
          icon={HeartPulse}
          title="Prêt pour le bilan"
          description="Cliquez sur « Lancer le bilan ». Aucun fichier n'est supprimé sans votre confirmation."
        />
      ) : (
        <>
          <Section
            icon={Eraser}
            title="Espace récupérable"
            summary={
              <>
                <strong className="text-sm text-white tabular-nums">
                  {formatBytes(sumBytes(available))}
                </strong>{" "}
                de caches et de résidus sans risque connu. Décochez ce que vous voulez garder.
              </>
            }
            action={goTo("system-clean", "Tout le nettoyage")}
          >
            {browserCloseError ? (
              <p className="text-xs text-rose-200">{browserCloseError}</p>
            ) : null}
            {cleanupErrors.map((id) => (
              <p key={id} className="text-xs text-amber-200">
                {STEPS.find((step) => step.id === id)?.label} : {stepError(id)}
              </p>
            ))}
            {steps.browsers === "done" && unreadable.length > 0 ? (
              <p className="text-xs text-amber-200">
                Données illisibles pour {unreadable.join(", ")} : leur cache n&apos;est pas compté en
                entier. Le détail est dans « Tout le nettoyage », onglet Navigateurs.
              </p>
            ) : null}
            {cleanup.length > 0 ? (
              <ul className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/80 bg-surface-950/40">
                {cleanup.map((item) => (
                  <li key={item.key} className="flex items-start gap-3 p-3.5 text-xs">
                    <input
                      type="checkbox"
                      aria-label={`Nettoyer ${item.label}`}
                      checked={item.blocked === null && !excluded.has(item.key)}
                      disabled={busy || item.blocked !== null}
                      onChange={() => toggle(item.key)}
                      className="mt-0.5 accent-indigo-500"
                    />
                    <div className="min-w-0 flex-1 space-y-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="font-medium text-zinc-100">{item.label}</span>
                        <Badge tone={item.kind === "orphan" ? "sky" : "neutral"}>
                          {item.kind === "orphan" ? "Vers la Corbeille" : "Effacé, se recrée seul"}
                        </Badge>
                      </div>
                      <p className="text-zinc-400">{safe(item.detail)}</p>
                      {item.path ? (
                        <p className="truncate font-mono text-[11px] text-zinc-500">
                          {safe(item.path)}
                        </p>
                      ) : null}
                      {item.samples.length > 0 ? (
                        <details className="text-[11px] text-zinc-400">
                          <summary className="cursor-pointer text-indigo-300">
                            Plus gros éléments
                          </summary>
                          <ul className="mt-1 space-y-0.5">
                            {item.samples.map((sample) => (
                              <li key={sample.name} className="flex justify-between gap-3">
                                <span className="truncate font-mono">{safe(sample.name)}</span>
                                <span className="tabular-nums">{formatBytes(sample.sizeBytes)}</span>
                              </li>
                            ))}
                          </ul>
                        </details>
                      ) : null}
                      {item.blocked ? (
                        <div className="space-y-2 pt-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <p className="text-amber-200">{item.blocked}</p>
                            {item.browserId &&
                            item.browserName &&
                            confirmCloseBrowserId !== item.browserId ? (
                              <Button
                                variant="secondary"
                                size="sm"
                                disabled={busy || closingBrowserId !== null}
                                onClick={() => setConfirmCloseBrowserId(item.browserId ?? null)}
                              >
                                <Power className="h-3.5 w-3.5" />
                                <span>
                                  {closingBrowserId === item.browserId
                                    ? "Fermeture…"
                                    : `Fermer ${item.browserName}`}
                                </span>
                              </Button>
                            ) : null}
                          </div>
                          {item.browserId &&
                          item.browserName &&
                          confirmCloseBrowserId === item.browserId ? (
                            <div className="flex flex-wrap items-center gap-2 rounded-lg border border-amber-500/35 bg-amber-500/10 px-3 py-2 text-amber-100">
                              <span>
                                {item.runningInBackground
                                  ? `Arrêter les processus en arrière-plan de ${item.browserName} et réanalyser ?`
                                  : `Fermer ${item.browserName} et réanalyser ?`}
                              </span>
                              <Button
                                variant="danger"
                                size="sm"
                                disabled={closingBrowserId !== null}
                                onClick={() => void handleCloseBrowserFromHealth(item.browserId!)}
                              >
                                Confirmer la fermeture
                              </Button>
                              <Button
                                variant="ghost"
                                size="sm"
                                disabled={closingBrowserId !== null}
                                onClick={() => setConfirmCloseBrowserId(null)}
                              >
                                Annuler
                              </Button>
                            </div>
                          ) : null}
                        </div>
                      ) : null}
                    </div>
                    <span className="shrink-0 font-semibold tabular-nums text-zinc-100">
                      {formatBytes(item.sizeBytes)}
                    </span>
                  </li>
                ))}
              </ul>
            ) : !busy && cleanupErrors.length === 0 ? (
              <p className="text-xs text-zinc-400">Rien à nettoyer.</p>
            ) : null}

            {available.length > 0 ? (
              confirming ? (
                <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-500/35 bg-amber-500/10 px-4 py-3 text-xs text-amber-100">
                  <p className="flex items-center gap-2">
                    <AlertTriangle className="h-4 w-4 shrink-0 text-amber-400" />
                    <span>
                      {caches.length > 0
                        ? `${formatBytes(sumBytes(caches))} de caches seront effacés définitivement. `
                        : ""}
                      {leftovers.length > 0
                        ? `${leftovers.length} résidu(s) (${formatBytes(sumBytes(leftovers))}) iront dans la Corbeille.`
                        : ""}
                    </span>
                  </p>
                  <div className="flex items-center gap-2">
                    <Button variant="danger" size="sm" onClick={() => void runCleanup()}>
                      Confirmer le nettoyage
                    </Button>
                    <Button variant="ghost" size="sm" onClick={() => setConfirming(false)}>
                      Annuler
                    </Button>
                  </div>
                </div>
              ) : (
                <div className="flex justify-end">
                  <Button
                    variant="danger"
                    size="sm"
                    disabled={busy || selected.length === 0}
                    onClick={() => setConfirming(true)}
                  >
                    {cleaning ? (
                      <RefreshCw className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Trash2 className="h-3.5 w-3.5" />
                    )}
                    {cleaning
                      ? "Nettoyage en cours…"
                      : `Nettoyer la sélection (${formatBytes(sumBytes(selected))})`}
                  </Button>
                </div>
              )
            ) : null}

            {result ? (
              <div
                role="status"
                className="rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-4 py-3 text-xs text-emerald-100 space-y-1"
              >
                <p>
                  {formatBytes(result.freedBytes)} libérés.
                  {result.trashedCount > 0
                    ? ` ${result.trashedCount} résidu(s) dans la Corbeille : ${formatBytes(result.trashedBytes)} de plus quand vous la viderez.`
                    : ""}
                  {result.skippedCount > 0
                    ? ` ${result.skippedCount.toLocaleString("fr-FR")} fichier(s) laissé(s) en place, car utilisés ou protégés.`
                    : ""}
                </p>
                {result.errors.map((message, index) => (
                  <p key={index} className="text-amber-200">
                    {safe(message)}
                  </p>
                ))}
              </div>
            ) : null}
          </Section>

          <Section
            icon={ArrowUpCircle}
            title="Mises à jour disponibles"
            summary={
              steps.updates === "running"
                ? "Vérification…"
                : (stepError("updates") ??
                  (updates && !updates.managerAvailable
                    ? "Aucun gestionnaire de paquets trouvé : mises à jour non vérifiées."
                    : `${updates?.updates.length ?? 0} logiciel(s) à mettre à jour.`))
            }
            action={goTo("updates", "Voir et mettre à jour")}
          >
            {steps.updates === "done" ? (
              <PreviewList
                rows={(updates?.updates ?? []).map((update) => ({
                  id: update.packageId,
                  content: (
                    <>
                      <span className="truncate font-medium text-zinc-100">{update.name}</span>
                      <span className="shrink-0 font-mono text-zinc-400">
                        {update.currentVersion} → {update.availableVersion}
                      </span>
                    </>
                  ),
                }))}
              />
            ) : null}
          </Section>

          <Section
            icon={Power}
            title="Lancés au démarrage"
            summary={
              steps.startup === "running"
                ? "Lecture…"
                : (stepError("startup") ??
                  `${startupEntries.length} élément(s) se lancent avec votre session ou l'ordinateur.`)
            }
            action={goTo("startup", "Gérer le démarrage")}
          >
            {steps.startup === "done" ? (
              <PreviewList
                rows={startupEntries.map((entry) => ({
                  id: entry.id,
                  content: (
                    <>
                      <span className="truncate font-medium text-zinc-100">{safe(entry.name)}</span>
                      <span className="shrink-0 text-zinc-500">
                        {entry.scope === "user" ? "Utilisateur" : "Système"}
                      </span>
                    </>
                  ),
                }))}
              />
            ) : null}
          </Section>

          <Section
            icon={ShieldAlert}
            title="À surveiller"
            summary={`${obsolete.length} logiciel(s) sans mise à jour connue depuis plus de 2 ans. Ce n'est pas forcément un problème, mais une version plus récente corrige souvent des failles.`}
            action={goTo("updates", "Voir les logiciels anciens")}
          >
            <PreviewList
              rows={obsolete.map((item) => ({
                id: item.id,
                content: itemRow(item, itemVersionDate(item) ?? ""),
              }))}
            />
            <div className="flex flex-wrap items-center justify-between gap-3 border-t border-zinc-800/70 pt-4 text-xs text-zinc-400">
              <p role="status">
                {!signatures
                  ? "La vérification des signatures lit chaque logiciel et peut prendre plusieurs minutes. Elle se lance à part."
                  : `${signatures.checked.toLocaleString("fr-FR")} logiciel(s) vérifié(s) sur ${signatures.total.toLocaleString("fr-FR")}, ${signatures.problems.length} à regarder.`}
              </p>
              {signatures?.running ? (
                <Button variant="danger" size="sm" onClick={stopSignatures}>
                  <Square className="h-3.5 w-3.5" />
                  Arrêter
                </Button>
              ) : (
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={programs.length === 0}
                  onClick={() => void checkSignatures()}
                >
                  Vérifier les signatures
                </Button>
              )}
            </div>
            <PreviewList
              rows={(signatures?.problems ?? []).flatMap(({ id, label }) => {
                const item = itemsById.get(id);
                return item ? [{ id, content: itemRow(item, label) }] : [];
              })}
            />
          </Section>
        </>
      )}
    </div>
  );
}
