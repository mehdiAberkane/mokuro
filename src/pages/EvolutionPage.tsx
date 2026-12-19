import { useEffect, useMemo, useState } from "react";
import { ArrowRight, History, Minus, Plus, RefreshCw, TrendingUp } from "lucide-react";
import type { HistorySnapshot, HistorySummary } from "../types/inventory";
import { getScanHistorySnapshot, listScanHistory } from "../services/inventoryService";
import { defaultFromScan, diffSnapshots, type HistoryDiff } from "../utils/scanHistory";
import { formatBytes } from "../utils/format";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { EmptyState } from "../components/ui/EmptyState";
import { HistoryChart, type HistoryChartMode } from "../components/history/HistoryChart";

interface EvolutionPageProps {
  /** Date du dernier scan affiché : la page se recharge quand elle change. */
  scannedAtMs: number | null;
}

const MAX_ROWS = 15;

const formatScanDate = (ms: number) =>
  new Date(ms).toLocaleString("fr-FR", { dateStyle: "short", timeStyle: "short" });

const formatDelta = (bytes: number) => `${bytes >= 0 ? "+" : "−"}${formatBytes(Math.abs(bytes))}`;

export function EvolutionPage({ scannedAtMs }: EvolutionPageProps) {
  const [summaries, setSummaries] = useState<HistorySummary[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [fromMs, setFromMs] = useState<number | null>(null);
  const [toMs, setToMs] = useState<number | null>(null);
  const [diff, setDiff] = useState<HistoryDiff | null>(null);
  const [chartMode, setChartMode] = useState<HistoryChartMode>("drive");

  useEffect(() => {
    let active = true;
    listScanHistory()
      .then((list) => {
        if (!active) return;
        setSummaries(list);
        const latest = list[list.length - 1]?.scannedAtMs ?? null;
        setToMs(latest);
        setFromMs(latest === null ? null : defaultFromScan(list, latest));
      })
      .catch((err: unknown) => {
        if (active) setError(err instanceof Error ? err.message : String(err));
      });
    return () => {
      active = false;
    };
  }, [scannedAtMs]);

  useEffect(() => {
    if (fromMs === null || toMs === null) {
      setDiff(null);
      return;
    }
    let active = true;
    Promise.all([getScanHistorySnapshot(fromMs), getScanHistorySnapshot(toMs)])
      .then(([from, to]: [HistorySnapshot | null, HistorySnapshot | null]) => {
        if (active) setDiff(from && to ? diffSnapshots(from, to) : null);
      })
      .catch((err: unknown) => {
        if (active) setError(err instanceof Error ? err.message : String(err));
      });
    return () => {
      active = false;
    };
  }, [fromMs, toMs]);

  const options = useMemo(() => [...(summaries ?? [])].reverse(), [summaries]);

  if (error) {
    return (
      <div className="mx-auto max-w-7xl rounded-xl border border-rose-500/30 bg-rose-500/10 px-4 py-3 text-sm text-rose-200">
        Impossible de lire l&apos;historique des scans : {error}
      </div>
    );
  }
  if (summaries === null) {
    return (
      <div className="mx-auto flex max-w-7xl items-center gap-2 text-sm text-zinc-400">
        <RefreshCw className="h-4 w-4 animate-spin" /> Lecture de l&apos;historique…
      </div>
    );
  }
  if (summaries.length < 2) {
    return (
      <div className="mx-auto max-w-7xl">
        <EmptyState
          icon={History}
          title="L'historique commence"
          description="Mokuro enregistre un instantané à chaque scan terminé. Revenez après le prochain scan pour voir ce qui a changé."
        />
      </div>
    );
  }

  const selectClass =
    "h-8 rounded-lg border border-zinc-800 bg-surface-950/90 px-2.5 text-xs text-zinc-200 focus:border-indigo-500/70 focus:outline-none cursor-pointer";

  return (
    <div className="mx-auto max-w-7xl space-y-6">
      <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <TrendingUp className="h-4 w-4 text-indigo-400" />
            <h2 className="text-base font-semibold text-white">Espace occupé au fil des scans</h2>
          </div>
          <div className="inline-flex rounded-lg border border-zinc-800 bg-surface-950/90 p-0.5">
            {(
              [
                ["drive", "Par lecteur"],
                ["category", "Par catégorie"],
              ] as const
            ).map(([mode, label]) => (
              <button
                key={mode}
                type="button"
                onClick={() => setChartMode(mode)}
                className={`rounded-md px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer ${
                  chartMode === mode ? "bg-indigo-600 text-white" : "text-zinc-400 hover:text-zinc-200"
                }`}
              >
                {label}
              </button>
            ))}
          </div>
        </div>
        <HistoryChart summaries={summaries} mode={chartMode} />
      </Card>

      <Card className="p-4">
        <div className="flex flex-wrap items-center gap-2 text-xs text-zinc-400">
          <span>Comparer le scan du</span>
          <select
            aria-label="Scan de départ"
            value={fromMs ?? ""}
            onChange={(e) => setFromMs(Number(e.target.value))}
            className={selectClass}
          >
            {options
              .filter((s) => toMs === null || s.scannedAtMs < toMs)
              .map((s) => (
                <option key={s.scannedAtMs} value={s.scannedAtMs}>
                  {formatScanDate(s.scannedAtMs)}
                </option>
              ))}
          </select>
          <ArrowRight className="h-3.5 w-3.5" />
          <span>au scan du</span>
          <select
            aria-label="Scan d'arrivée"
            value={toMs ?? ""}
            onChange={(e) => {
              const next = Number(e.target.value);
              setToMs(next);
              if (fromMs !== null && fromMs >= next) setFromMs(defaultFromScan(summaries, next));
            }}
            className={selectClass}
          >
            {options
              .filter((s) => s.scannedAtMs > (summaries[0]?.scannedAtMs ?? 0))
              .map((s) => (
                <option key={s.scannedAtMs} value={s.scannedAtMs}>
                  {formatScanDate(s.scannedAtMs)}
                </option>
              ))}
          </select>
        </div>
      </Card>

      {diff ? <DiffDetails diff={diff} /> : null}
    </div>
  );
}

function DiffDetails({ diff }: { diff: HistoryDiff }) {
  const growth = diff.totalDeltaBytes;
  return (
    <>
      <section className="grid gap-4 sm:grid-cols-4" aria-label="Synthèse de l'évolution">
        <Kpi label="Espace occupé" value={formatDelta(growth)} tone={growth > 0 ? "text-amber-300" : "text-emerald-300"} />
        <Kpi label="Apparus" value={String(diff.added.length)} tone="text-sky-300" />
        <Kpi label="Disparus" value={String(diff.removed.length)} tone="text-zinc-200" />
        <Kpi label="Mis à jour" value={String(diff.updated.length)} tone="text-indigo-300" />
      </section>

      <div className="grid gap-6 lg:grid-cols-2">
        <ListCard title="Ont le plus grossi" empty="Aucun élément n'a grossi sur cette période.">
          {diff.grown.slice(0, MAX_ROWS).map((change) => (
            <Row key={change.item.id} name={change.item.name}>
              <span className="text-xs text-zinc-500">
                {formatBytes(change.fromBytes)} → {formatBytes(change.toBytes)}
              </span>
              <span className="font-semibold text-amber-300">{formatDelta(change.deltaBytes)}</span>
            </Row>
          ))}
        </ListCard>

        <ListCard title="Mis à jour" empty="Aucune nouvelle version sur cette période.">
          {diff.updated.slice(0, MAX_ROWS).map((change) => (
            <Row key={change.item.id} name={change.item.name}>
              <span className="font-mono text-xs text-zinc-400">
                {change.fromVersion} → {change.toVersion}
              </span>
            </Row>
          ))}
        </ListCard>

        <ListCard title="Apparus" empty="Rien de nouveau sur cette période.">
          {diff.added.slice(0, MAX_ROWS).map((item) => (
            <Row key={item.id} name={item.name}>
              <Badge tone="sky">
                <Plus className="h-3 w-3" />
                {formatBytes(item.sizeBytes)}
              </Badge>
            </Row>
          ))}
        </ListCard>

        <ListCard title="Disparus" empty="Rien n'a été retiré sur cette période.">
          {diff.removed.slice(0, MAX_ROWS).map((item) => (
            <Row key={item.id} name={item.name}>
              <Badge tone="neutral">
                <Minus className="h-3 w-3" />
                {formatBytes(item.sizeBytes)}
              </Badge>
            </Row>
          ))}
        </ListCard>
      </div>
    </>
  );
}

function Kpi({ label, value, tone }: { label: string; value: string; tone: string }) {
  return (
    <Card className="p-5">
      <p className="text-xs font-medium text-zinc-400">{label}</p>
      <p className={`mt-2 text-2xl font-semibold tabular-nums ${tone}`}>{value}</p>
    </Card>
  );
}

function ListCard({
  title,
  empty,
  children,
}: {
  title: string;
  empty: string;
  children: React.ReactNode[];
}) {
  return (
    <Card className="p-5 space-y-3">
      <h3 className="text-sm font-semibold text-white">
        {title} {children.length > 0 ? <span className="text-zinc-500">({children.length})</span> : null}
      </h3>
      {children.length === 0 ? (
        <p className="text-sm text-zinc-500">{empty}</p>
      ) : (
        <ul className="divide-y divide-zinc-800/70">{children}</ul>
      )}
    </Card>
  );
}

function Row({ name, children }: { name: string; children: React.ReactNode }) {
  return (
    <li className="flex items-center justify-between gap-3 py-2 text-sm">
      <span className="truncate text-zinc-100">{name}</span>
      <span className="flex shrink-0 items-center gap-2 tabular-nums">{children}</span>
    </li>
  );
}
