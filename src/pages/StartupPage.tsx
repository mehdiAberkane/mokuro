import { useCallback, useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  ExternalLink,
  History,
  Info,
  Lock,
  Power,
  RefreshCw,
  RotateCcw,
  Search,
  Shield,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import type {
  ManagedStartupEntry,
  StartupEntryKind,
  StartupManagerReport,
} from "../types/inventory";
import {
  listStartupEntries,
  openMacosLoginItemsSettings,
  toggleStartupEntry,
} from "../services/inventoryService";
import { anonymizePathText } from "../utils/privacy";
import { appendActivityEntry } from "../utils/activityJournal";
import {
  anonymizeStartupJournalEntry,
  appendStartupJournalEntry,
  clearStartupJournal,
  loadStartupJournal,
  type StartupJournalEntry,
} from "../utils/startupJournal";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { EmptyState } from "../components/ui/EmptyState";

interface StartupPageProps {
  privacyMode: boolean;
}

type StatusFilter = "all" | "active" | "disabled" | "protected";

const SOURCE_LABELS: Record<StartupEntryKind, string> = {
  registry_run_hkcu: "Registre (utilisateur)",
  registry_run_hklm: "Registre (système)",
  registry_run32_hklm: "Registre 32 bits (système)",
  startup_folder_user: "Dossier Démarrage (utilisateur)",
  startup_folder_common: "Dossier Démarrage (tous)",
  scheduled_task: "Tâche planifiée",
  launch_agent_user: "LaunchAgent (utilisateur)",
  launch_agent_system: "LaunchAgent (système)",
  launch_daemon: "LaunchDaemon (système)",
};

function formatJournalTime(iso: string): string {
  try {
    const d = new Date(iso);
    return d.toLocaleString("fr-FR", {
      day: "2-digit",
      month: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return iso;
  }
}

export function StartupPage({ privacyMode }: StartupPageProps) {
  const [report, setReport] = useState<StartupManagerReport | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [banner, setBanner] = useState<{ tone: "ok" | "err"; text: string } | null>(null);
  const [busyIds, setBusyIds] = useState<Record<string, boolean>>({});
  const [statusFilter, setStatusFilter] = useState<StatusFilter>("all");
  const [query, setQuery] = useState("");
  const [journal, setJournal] = useState<StartupJournalEntry[]>(() => loadStartupJournal());

  const loadEntries = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const next = await listStartupEntries();
      setReport(next);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadEntries();
  }, [loadEntries]);

  const handleToggle = useCallback(
    async (entry: ManagedStartupEntry, targetEnabled: boolean) => {
      if (busyIds[entry.id]) return;
      setBusyIds((prev) => ({ ...prev, [entry.id]: true }));
      setBanner(null);
      try {
        const res = await toggleStartupEntry(entry.id, targetEnabled);
        setReport((prev) =>
          prev
            ? {
                ...prev,
                entries: prev.entries.map((item) =>
                  item.id === entry.id ? { ...item, enabled: res.enabled } : item,
                ),
              }
            : prev,
        );
        const updatedJournal = appendStartupJournalEntry({
          entryName: entry.name,
          source: entry.source,
          previousEnabled: entry.enabled,
          newEnabled: res.enabled,
          command: entry.command,
        });
        setJournal(updatedJournal);
        setBanner({ tone: "ok", text: res.message });
        appendActivityEntry({
          category: "startup",
          title: `${res.enabled ? "Activé" : "Désactivé"} au démarrage : ${entry.name}`,
          subtitle: entry.source,
          detail: entry.command,
          status: "done",
          restoreRef:
            !res.enabled && updatedJournal[0]
              ? { kind: "startup", targetId: updatedJournal[0].id }
              : null,
        });
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        setBanner({
          tone: "err",
          text: msg,
        });
        appendActivityEntry({
          category: "startup",
          title: `Démarrage : ${entry.name}`,
          subtitle: entry.source,
          status: "failed",
          error: msg,
        });
      } finally {
        setBusyIds((prev) => {
          const next = { ...prev };
          delete next[entry.id];
          return next;
        });
      }
    },
    [busyIds],
  );

  const handleOpenMacSettings = useCallback(async () => {
    setBanner(null);
    try {
      await openMacosLoginItemsSettings();
    } catch (err) {
      setBanner({
        tone: "err",
        text: err instanceof Error ? err.message : String(err),
      });
    }
  }, []);

  const handleClearJournal = useCallback(() => {
    clearStartupJournal();
    setJournal([]);
  }, []);

  const stats = useMemo(() => {
    const entries = report?.entries ?? [];
    let active = 0;
    let disabled = 0;
    let protectedCount = 0;
    for (const e of entries) {
      if (e.enabled) active += 1;
      else disabled += 1;
      if (e.protected) protectedCount += 1;
    }
    return { total: entries.length, active, disabled, protectedCount };
  }, [report]);

  const filteredEntries = useMemo(() => {
    const entries = report?.entries ?? [];
    const q = query.trim().toLowerCase();
    return entries.filter((entry) => {
      if (statusFilter === "active" && !entry.enabled) return false;
      if (statusFilter === "disabled" && entry.enabled) return false;
      if (statusFilter === "protected" && !entry.protected) return false;
      if (q) {
        const hay = `${entry.name} ${entry.command} ${SOURCE_LABELS[entry.source]}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [report, statusFilter, query]);

  const visibleJournal = useMemo(
    () => (privacyMode ? journal.map(anonymizeStartupJournalEntry) : journal),
    [journal, privacyMode],
  );

  const findLiveEntryForJournal = useCallback(
    (j: StartupJournalEntry): ManagedStartupEntry | undefined =>
      report?.entries.find(
        (e) =>
          e.name.toLowerCase() === j.entryName.toLowerCase() &&
          e.source === j.source &&
          e.canToggle,
      ),
    [report],
  );

  return (
    <div className="mx-auto max-w-7xl space-y-6">
      {/* En-tête & actions principales */}
      <Card className="p-5">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="space-y-1">
            <div className="flex items-center gap-2">
              <Power className="h-5 w-5 text-indigo-400" />
              <h2 className="text-base font-semibold text-white">
                Gestionnaire de démarrage (100 % réversible)
              </h2>
            </div>
            <p className="text-sm text-zinc-400">
              Désactivez ou réactivez les programmes lancés à l&apos;ouverture de session sans
              jamais supprimer leur clé ou leur fichier. Les antivirus et composants système
              essentiels sont protégés.
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {report?.supportsLoginItemsShortcut ? (
              <Button
                variant="secondary"
                size="sm"
                onClick={() => void handleOpenMacSettings()}
              >
                <ExternalLink className="h-3.5 w-3.5" />
                Réglages Système → Ouverture
              </Button>
            ) : null}
            <Button
              variant="secondary"
              size="sm"
              disabled={loading}
              onClick={() => void loadEntries()}
            >
              <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
              Actualiser
            </Button>
          </div>
        </div>

        {report && report.notes.length > 0 ? (
          <div className="mt-4 space-y-1.5 rounded-xl border border-zinc-800/80 bg-surface-950/60 p-3 text-xs text-zinc-400">
            {report.notes.map((note, idx) => (
              <div key={idx} className="flex items-start gap-2">
                <Info className="mt-0.5 h-3.5 w-3.5 shrink-0 text-sky-400" />
                <span>{note}</span>
              </div>
            ))}
          </div>
        ) : null}
      </Card>

      {/* Statistiques rapides */}
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
        <Card className="p-4">
          <div className="text-xs text-zinc-500">Total détecté</div>
          <div className="mt-1 text-2xl font-semibold text-white tabular-nums">{stats.total}</div>
        </Card>
        <Card className="p-4">
          <div className="text-xs text-zinc-500">Actifs au démarrage</div>
          <div className="mt-1 text-2xl font-semibold text-emerald-400 tabular-nums">
            {stats.active}
          </div>
        </Card>
        <Card className="p-4">
          <div className="text-xs text-zinc-500">Désactivés</div>
          <div className="mt-1 text-2xl font-semibold text-zinc-300 tabular-nums">
            {stats.disabled}
          </div>
        </Card>
        <Card className="p-4">
          <div className="text-xs text-zinc-500">Protégés (système / sécurité)</div>
          <div className="mt-1 text-2xl font-semibold text-amber-300 tabular-nums">
            {stats.protectedCount}
          </div>
        </Card>
      </div>

      {/* Bannière de retour */}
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
          <span>{privacyMode ? anonymizePathText(banner.text) : banner.text}</span>
        </div>
      ) : null}

      {error ? (
        <Card className="border-rose-500/35 bg-rose-500/10 p-4 text-sm text-rose-200">
          {privacyMode ? anonymizePathText(error) : error}
        </Card>
      ) : null}

      {/* Filtres & liste */}
      <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="inline-flex rounded-lg border border-zinc-800 bg-surface-950/90 p-0.5">
            {(
              [
                { id: "all", label: `Tous (${stats.total})` },
                { id: "active", label: `Actifs (${stats.active})` },
                { id: "disabled", label: `Désactivés (${stats.disabled})` },
                { id: "protected", label: `Protégés (${stats.protectedCount})` },
              ] as const
            ).map((tab) => (
              <button
                key={tab.id}
                type="button"
                onClick={() => setStatusFilter(tab.id)}
                className={`rounded-md px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer ${
                  statusFilter === tab.id
                    ? "bg-indigo-600 text-white"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
              >
                {tab.label}
              </button>
            ))}
          </div>

          <div className="relative w-full sm:w-72">
            <Search className="pointer-events-none absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-zinc-500" />
            <input
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Filtrer par nom ou commande…"
              aria-label="Filtrer les éléments au démarrage"
              className="h-9 w-full rounded-lg border border-zinc-800 bg-surface-950/90 pl-8 pr-3 text-xs text-zinc-200 placeholder:text-zinc-500 focus:border-indigo-500/70 focus:outline-none"
            />
          </div>
        </div>

        {loading && !report ? (
          <div className="py-12 text-center text-sm text-zinc-400">
            Lecture des éléments de démarrage…
          </div>
        ) : filteredEntries.length === 0 ? (
          <EmptyState
            icon={Power}
            title="Aucun élément de démarrage correspondant"
            description="Aucun programme ne correspond aux filtres sélectionnés."
          />
        ) : (
          <div className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/70 bg-surface-950/40">
            {filteredEntries.map((entry) => {
              const isBusy = Boolean(busyIds[entry.id]);
              const shownCommand = privacyMode
                ? anonymizePathText(entry.command)
                : entry.command;

              return (
                <div
                  key={entry.id}
                  className="flex flex-wrap items-center justify-between gap-4 p-4"
                >
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="truncate text-sm font-medium text-zinc-100">
                        {entry.name}
                      </span>
                      <Badge tone={entry.enabled ? "emerald" : "neutral"}>
                        {entry.enabled ? "Actif" : "Désactivé"}
                      </Badge>
                      <Badge tone="neutral">{SOURCE_LABELS[entry.source]}</Badge>
                      {entry.onDemand ? <Badge tone="neutral">À la demande</Badge> : null}
                      {entry.protected ? (
                        <Badge tone="amber">
                          <ShieldCheck className="mr-1 inline h-3 w-3" />
                          Protégé
                        </Badge>
                      ) : entry.requiresAdmin && entry.canToggle ? (
                        <Badge tone="indigo">
                          <Shield className="mr-1 inline h-3 w-3" />
                          Admin / UAC
                        </Badge>
                      ) : null}
                    </div>
                    <p
                      className="truncate font-mono text-xs text-zinc-500"
                      title={shownCommand}
                    >
                      {shownCommand}
                    </p>
                    {entry.protected && entry.protectedReason ? (
                      <p className="text-xs text-amber-300/90">{entry.protectedReason}</p>
                    ) : null}
                    {!entry.protected && !entry.canToggle && entry.readonlyReason ? (
                      <p className="text-xs text-zinc-400">{entry.readonlyReason}</p>
                    ) : null}
                  </div>

                  <div className="shrink-0">
                    {entry.canToggle ? (
                      <Button
                        variant={entry.enabled ? "secondary" : "primary"}
                        size="sm"
                        disabled={isBusy}
                        onClick={() => void handleToggle(entry, !entry.enabled)}
                      >
                        {isBusy ? (
                          <RefreshCw className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <Power className="h-3.5 w-3.5" />
                        )}
                        {entry.enabled ? "Désactiver" : "Réactiver"}
                      </Button>
                    ) : (
                      <span className="inline-flex items-center gap-1.5 rounded-lg border border-zinc-800 bg-surface-900/70 px-2.5 py-1.5 text-xs text-zinc-500">
                        <Lock className="h-3.5 w-3.5" />
                        {entry.protected ? "Protégé" : "Lecture seule"}
                      </span>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </Card>

      {/* Journal local des changements */}
      <Card className="p-5 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <History className="h-4 w-4 text-indigo-400" />
            <h3 className="text-sm font-semibold text-white">
              Journal des modifications ({visibleJournal.length})
            </h3>
          </div>
          {visibleJournal.length > 0 ? (
            <Button variant="ghost" size="sm" onClick={handleClearJournal}>
              <Trash2 className="h-3.5 w-3.5" />
              Vider le journal
            </Button>
          ) : null}
        </div>

        {visibleJournal.length === 0 ? (
          <p className="text-xs text-zinc-500">
            Aucune modification effectuée depuis Mokuro pour le moment. Chaque désactivation ou
            réactivation est enregistrée ici pour vous permettre de revenir en arrière en un clic.
          </p>
        ) : (
          <div className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/70 bg-surface-950/40">
            {visibleJournal.slice(0, 20).map((item) => {
              const live = findLiveEntryForJournal(item);
              const canRevert = Boolean(live && live.enabled === item.newEnabled);
              const isBusy = live ? Boolean(busyIds[live.id]) : false;

              return (
                <div
                  key={item.id}
                  className="flex flex-wrap items-center justify-between gap-3 px-4 py-3 text-xs"
                >
                  <div className="min-w-0 flex-1 space-y-0.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="font-medium text-zinc-200">{item.entryName}</span>
                      <Badge tone={item.newEnabled ? "emerald" : "neutral"}>
                        {item.newEnabled ? "Réactivé" : "Désactivé"}
                      </Badge>
                      <span className="text-zinc-500">{formatJournalTime(item.timestamp)}</span>
                    </div>
                    <div className="truncate font-mono text-[11px] text-zinc-500">
                      {item.command}
                    </div>
                  </div>
                  {canRevert && live ? (
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={isBusy}
                      onClick={() => void handleToggle(live, item.previousEnabled)}
                    >
                      <RotateCcw className="h-3.5 w-3.5" />
                      Rétablir
                    </Button>
                  ) : null}
                </div>
              );
            })}
          </div>
        )}
      </Card>
    </div>
  );
}
