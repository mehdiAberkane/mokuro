import { useMemo, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  Globe,
  Plus,
  Power,
  RefreshCw,
  ShieldCheck,
  Trash2,
  X,
} from "lucide-react";
import type { BrowserCleanExecutionReport, BrowserCleanReport, BrowserSummary } from "../../types/inventory";
import { closeBrowser, executeBrowserClean, scanBrowserClean } from "../../services/inventoryService";
import { useSessionState } from "../../hooks/useSessionState";
import { formatBytes } from "../../utils/format";
import { anonymizePathText } from "../../utils/privacy";
import { appendActivityEntry } from "../../utils/activityJournal";
import { Card } from "../ui/Card";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { EmptyState } from "../ui/EmptyState";

interface BrowserCleanSectionProps {
  privacyMode: boolean;
}

const COOKIE_EXCEPTIONS_KEY = "mokuro:browser-cookie-exceptions:v1";
const SUGGESTED_DOMAINS = ["google.com", "github.com", "microsoft.com", "apple.com"];

function loadCookieExceptions(): string[] {
  try {
    const raw = window.localStorage.getItem(COOKIE_EXCEPTIONS_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((v): v is string => typeof v === "string" && v.trim().length > 0);
  } catch {
    return [];
  }
}

function saveCookieExceptions(domains: string[]): void {
  try {
    window.localStorage.setItem(COOKIE_EXCEPTIONS_KEY, JSON.stringify(domains));
  } catch {
    // Ignoré
  }
}

export function BrowserCleanSection({ privacyMode }: BrowserCleanSectionProps) {
  const [report, setReport] = useSessionState<BrowserCleanReport | null>(
    "browserClean.report",
    null,
  );
  const [scanning, setScanning] = useState(false);
  const [cleaning, setCleaning] = useState(false);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [confirming, setConfirming] = useState(false);
  const [exceptions, setExceptions] = useState<string[]>(() => loadCookieExceptions());
  const [domainInput, setDomainInput] = useState("");
  const [lastExecution, setLastExecution] = useState<BrowserCleanExecutionReport | null>(null);
  const [confirmCloseId, setConfirmCloseId] = useState<string | null>(null);
  const [closingBrowserId, setClosingBrowserId] = useState<string | null>(null);
  const [closeNotice, setCloseNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const handleCloseBrowser = async (browser: BrowserSummary) => {
    setClosingBrowserId(browser.id);
    setConfirmCloseId(null);
    setError(null);
    setCloseNotice(null);
    try {
      const res = await closeBrowser(browser.id);
      const refreshed = await scanBrowserClean();
      setReport(refreshed);
      if (res.closed) {
        setCloseNotice(
          `${res.browserName} a été fermé et l'analyse des navigateurs a été actualisée.`,
        );
      } else {
        setError(
          `${res.browserName} semble toujours actif en arrière-plan. Fermez-le manuellement puis réanalysez.`,
        );
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(privacyMode ? anonymizePathText(msg) : msg);
    } finally {
      setClosingBrowserId(null);
    }
  };

  const handleScan = async () => {
    setScanning(true);
    setError(null);
    setConfirming(false);
    try {
      const next = await scanBrowserClean();
      setReport(next);
      const defaults = new Set<string>();
      for (const b of next.browsers) {
        for (const cat of b.categories) {
          if (cat.defaultSelected && cat.sizeBytes > 0) {
            defaults.add(cat.id);
          }
        }
      }
      setSelectedIds(defaults);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(privacyMode ? anonymizePathText(msg) : msg);
    } finally {
      setScanning(false);
    }
  };

  const selectedCategories = useMemo(() => {
    if (!report) return [];
    return report.browsers.flatMap((b) =>
      b.categories.filter((c) => selectedIds.has(c.id)).map((c) => ({ browser: b, category: c })),
    );
  }, [report, selectedIds]);

  const selectedBytes = useMemo(
    () => selectedCategories.reduce((sum, entry) => sum + entry.category.sizeBytes, 0),
    [selectedCategories],
  );

  const selectedRunningBrowsers = useMemo(() => {
    const names = new Set<string>();
    for (const entry of selectedCategories) {
      if (entry.browser.isRunning) names.add(entry.browser.name);
    }
    return Array.from(names);
  }, [selectedCategories]);

  const toggleCategory = (id: string) => {
    setConfirming(false);
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const addExceptionDomain = (raw: string) => {
    const cleaned = raw
      .trim()
      .replace(/^https?:\/\//i, "")
      .replace(/^\*\./, "")
      .replace(/^\./, "")
      .split("/")[0]
      .toLowerCase();
    if (cleaned.length < 3 || !cleaned.includes(".")) return;
    if (exceptions.includes(cleaned)) {
      setDomainInput("");
      return;
    }
    const next = [...exceptions, cleaned];
    setExceptions(next);
    saveCookieExceptions(next);
    setDomainInput("");
  };

  const removeExceptionDomain = (domain: string) => {
    const next = exceptions.filter((d) => d !== domain);
    setExceptions(next);
    saveCookieExceptions(next);
  };

  const handleExecute = async () => {
    if (selectedCategories.length === 0) return;
    setCleaning(true);
    setError(null);
    try {
      const ids = selectedCategories.map((e) => e.category.id);
      const exec = await executeBrowserClean(ids, exceptions);
      setLastExecution(exec);
      setConfirming(false);
      appendActivityEntry({
        category: "clean_browser",
        title: `Nettoyage navigateurs (${ids.length} catégorie(s))`,
        subtitle: exec.results.map((r) => r.label).join(", "),
        detail: `${exec.totalRemovedCount} fichier(s) supprimé(s)${exec.totalSkippedCount > 0 ? `, ${exec.totalSkippedCount} ignoré(s)` : ""}`,
        status: "done",
        freedBytes: exec.totalFreedBytes,
      });
      const refreshed = await scanBrowserClean();
      setReport(refreshed);
      setSelectedIds(new Set());
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(privacyMode ? anonymizePathText(msg) : msg);
      appendActivityEntry({
        category: "clean_browser",
        title: `Nettoyage navigateurs (${selectedCategories.length} catégorie(s))`,
        status: "failed",
        error: msg,
      });
    } finally {
      setCleaning(false);
    }
  };

  return (
    <div className="space-y-6">
      <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="space-y-1">
            <h2 className="flex items-center gap-2 text-base font-semibold text-white">
              <Globe className="h-4 w-4 text-sky-400" />
              Nettoyage des navigateurs
            </h2>
            <p className="text-xs text-zinc-400">
              Seuls les caches reconstructibles sont pré-cochés. Vos mots de passe, favoris et
              extensions ne sont jamais touchés.
            </p>
          </div>
          <Button
            variant="primary"
            size="sm"
            disabled={scanning || cleaning}
            onClick={() => void handleScan()}
          >
            <RefreshCw className={`h-3.5 w-3.5 ${scanning ? "animate-spin" : ""}`} />
            {scanning ? "Analyse…" : report ? "Réanalyser" : "Analyser les navigateurs"}
          </Button>
        </div>

        {/* Exceptions de domaines pour les cookies */}
        <div className="rounded-xl border border-zinc-800/80 bg-surface-950/50 p-3.5 space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="flex items-center gap-1.5 text-xs font-medium text-zinc-200">
              <ShieldCheck className="h-3.5 w-3.5 text-emerald-400" />
              Exceptions de cookies (garder ma session sur…)
            </span>
            <div className="flex flex-wrap gap-1">
              {SUGGESTED_DOMAINS.filter((d) => !exceptions.includes(d)).map((domain) => (
                <button
                  key={domain}
                  type="button"
                  onClick={() => addExceptionDomain(domain)}
                  className="rounded-md border border-zinc-800 bg-surface-900 px-2 py-0.5 text-[11px] text-zinc-400 hover:border-indigo-500/50 hover:text-zinc-100 cursor-pointer"
                >
                  + {domain}
                </button>
              ))}
            </div>
          </div>

          <form
            className="flex flex-wrap items-center gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              addExceptionDomain(domainInput);
            }}
          >
            <input
              type="text"
              value={domainInput}
              onChange={(e) => setDomainInput(e.target.value)}
              placeholder="ex. github.com"
              aria-label="Domaine à protéger pour les cookies"
              className="h-8 flex-1 min-w-[200px] rounded-lg border border-zinc-800 bg-surface-900 px-3 text-xs text-zinc-100 placeholder:text-zinc-500"
            />
            <Button type="submit" variant="secondary" size="sm">
              <Plus className="h-3.5 w-3.5" />
              Ajouter
            </Button>
          </form>

          {exceptions.length > 0 ? (
            <div className="flex flex-wrap gap-1.5">
              {exceptions.map((domain) => (
                <span
                  key={domain}
                  className="inline-flex items-center gap-1.5 rounded-full border border-emerald-500/30 bg-emerald-500/10 px-2.5 py-0.5 text-[11px] text-emerald-200"
                >
                  {domain}
                  <button
                    type="button"
                    aria-label={`Retirer ${domain}`}
                    onClick={() => removeExceptionDomain(domain)}
                    className="text-emerald-300/70 hover:text-white cursor-pointer"
                  >
                    <X className="h-3 w-3" />
                  </button>
                </span>
              ))}
            </div>
          ) : (
            <p className="text-[11px] text-zinc-500">
              Aucun domaine protégé. Si vous nettoyez les cookies, tout profil contenant un domaine
              listé ici sera automatiquement préservé.
            </p>
          )}
        </div>

        {report ? (
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-800/80 bg-surface-950/60 px-4 py-3 text-xs">
            <div className="space-y-0.5">
              <p className="text-zinc-300">
                {report.browsers.length} navigateur(s) détecté(s) — total :{" "}
                <strong className="text-zinc-100 tabular-nums">
                  {formatBytes(report.totalBytes)}
                </strong>
              </p>
              <p className="text-zinc-400">
                Sélectionné :{" "}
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
                  {selectedRunningBrowsers.length > 0
                    ? ` (${selectedRunningBrowsers.join(", ")} est ouvert)`
                    : ""}
                </span>
                <Button
                  variant="danger"
                  size="sm"
                  disabled={cleaning}
                  onClick={() => void handleExecute()}
                >
                  {cleaning ? (
                    <RefreshCw className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Trash2 className="h-3.5 w-3.5" />
                  )}
                  Confirmer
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

        {lastExecution ? (
          <div className="rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-4 py-3 text-xs text-emerald-100 space-y-1">
            <p className="flex items-center gap-2 font-medium text-sm">
              <CheckCircle2 className="h-4 w-4 text-emerald-400" />
              Nettoyage navigateurs terminé : {formatBytes(lastExecution.totalFreedBytes)} libérés (
              {lastExecution.totalRemovedCount} fichier(s) supprimé(s)
              {lastExecution.totalSkippedCount > 0
                ? `, ${lastExecution.totalSkippedCount} ignoré(s)`
                : ""}
              ).
            </p>
            {lastExecution.results
              .filter((r) => r.note)
              .map((r) => (
                <p key={r.id} className="text-emerald-200/90">
                  {r.label} : {r.note}
                </p>
              ))}
          </div>
        ) : null}

        {closeNotice ? (
          <div className="rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-4 py-3 text-xs text-emerald-100 flex items-center gap-2">
            <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-400" />
            <span>{closeNotice}</span>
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
          icon={Globe}
          title="Prêt à analyser vos navigateurs"
          description="Cliquez sur « Analyser les navigateurs » pour détecter Chrome, Edge, Brave, Opera, Firefox ou Safari et inspecter leurs caches, historique et cookies."
        />
      ) : report.browsers.length === 0 ? (
        <EmptyState
          icon={Globe}
          title="Aucun navigateur pris en charge détecté"
          description="Aucun profil Chrome, Edge, Brave, Opera, Firefox ou Safari n'a été trouvé dans ce compte utilisateur."
        />
      ) : (
        <div className="space-y-4">
          {report.browsers.map((browser) => (
            <Card key={browser.id} className="p-5 space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex flex-wrap items-center gap-2">
                  <h3 className="text-sm font-semibold text-white">{browser.name}</h3>
                  {browser.profileCount > 0 ? (
                    <Badge tone="neutral">{browser.profileCount} profil(s)</Badge>
                  ) : null}
                  {browser.isRunning ? (
                    <Badge tone="amber" className="gap-1">
                      <AlertTriangle className="h-3 w-3" />
                      {browser.runningInBackground ? "En arrière-plan" : "Navigateur ouvert"}
                    </Badge>
                  ) : null}
                  {browser.accessLimited ? <Badge tone="amber">Accès limité</Badge> : null}
                </div>
                <span className="text-sm font-semibold tabular-nums text-zinc-200">
                  {browser.categories.length > 0 ? formatBytes(browser.totalBytes) : "Taille inconnue"}
                </span>
              </div>

              {browser.isRunning ? (
                <div className="space-y-2 rounded-xl border border-amber-500/30 bg-amber-500/10 px-3.5 py-2.5 text-xs text-amber-100">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <p>
                      {browser.runningInBackground
                        ? `${browser.name} tourne en arrière-plan (Startup Boost ou extensions). Fermez-le pour libérer les fichiers verrouillés.`
                        : `Fermez ${browser.name} avant de lancer le nettoyage pour éviter les bases SQLite ou fichiers de cache verrouillés.`}
                    </p>
                    {confirmCloseId !== browser.id ? (
                      <Button
                        variant="secondary"
                        size="sm"
                        disabled={cleaning || closingBrowserId !== null}
                        onClick={() => setConfirmCloseId(browser.id)}
                      >
                        <Power className="h-3.5 w-3.5" />
                        <span>
                          {closingBrowserId === browser.id
                            ? "Fermeture…"
                            : `Fermer ${browser.name}`}
                        </span>
                      </Button>
                    ) : null}
                  </div>
                  {confirmCloseId === browser.id ? (
                    <div className="flex flex-wrap items-center justify-between gap-2 border-t border-amber-500/25 pt-2">
                      <span>
                        {browser.runningInBackground
                          ? `Arrêter les processus en arrière-plan de ${browser.name} ?`
                          : `Fermer ${browser.name} ? Les onglets non enregistrés peuvent être perdus.`}
                      </span>
                      <div className="flex items-center gap-2">
                        <Button
                          variant="danger"
                          size="sm"
                          disabled={closingBrowserId !== null}
                          onClick={() => void handleCloseBrowser(browser)}
                        >
                          Confirmer la fermeture
                        </Button>
                        <Button
                          variant="ghost"
                          size="sm"
                          disabled={closingBrowserId !== null}
                          onClick={() => setConfirmCloseId(null)}
                        >
                          Annuler
                        </Button>
                      </div>
                    </div>
                  ) : null}
                </div>
              ) : null}
              {browser.accessNote ? (
                <p className="text-xs text-amber-200/90">{browser.accessNote}</p>
              ) : null}

              {browser.categories.length > 0 ? (
                <div className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/80 bg-surface-950/40">
                  {browser.categories.map((cat) => {
                    const checked = selectedIds.has(cat.id);
                    const disabled = cat.sizeBytes === 0 && cat.fileCount === 0;
                    return (
                      <label
                        key={cat.id}
                        className={`flex cursor-pointer items-start gap-3 p-3.5 transition-colors ${
                          checked ? "bg-indigo-500/10" : "hover:bg-surface-900/50"
                        }`}
                      >
                        <input
                          type="checkbox"
                          checked={checked}
                          disabled={disabled || cleaning}
                          aria-label={`Sélectionner ${browser.name} — ${cat.label}`}
                          onChange={() => toggleCategory(cat.id)}
                          className="mt-1 h-4 w-4 shrink-0 rounded border-zinc-700 bg-surface-900 accent-indigo-500 cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed"
                        />
                        <div className="min-w-0 flex-1 space-y-0.5">
                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <span className="text-sm font-medium text-zinc-100">{cat.label}</span>
                            <span className="text-xs font-semibold tabular-nums text-zinc-200">
                              {formatBytes(cat.sizeBytes)}
                            </span>
                          </div>
                          <p className="text-xs text-zinc-400">{cat.description}</p>
                          {cat.note ? (
                            <p className="text-[11px] text-zinc-500">{cat.note}</p>
                          ) : null}
                        </div>
                      </label>
                    );
                  })}
                </div>
              ) : null}
            </Card>
          ))}
        </div>
      )}
    </div>
  );
}
