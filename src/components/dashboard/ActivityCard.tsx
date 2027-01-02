import { useEffect, useState } from "react";
import { Activity, Cpu, Layers, MemoryStick } from "lucide-react";
import type { SystemActivitySnapshot } from "../../types/inventory";
import { readSystemActivity } from "../../services/inventoryService";
import { formatBytes } from "../../utils/format";
import { Card } from "../ui/Card";
import { Badge } from "../ui/Badge";

const REFRESH_INTERVAL_MS = 4000;
const MAX_HISTORY_POINTS = 60;

interface HistoryPoint {
  ramPercent: number | null;
  cpuPercent: number | null;
}

function gaugeTone(percent: number | null): { bar: string; text: string } {
  if (percent === null) {
    return { bar: "bg-zinc-600", text: "text-zinc-400" };
  }
  if (percent >= 85) {
    return { bar: "bg-rose-500", text: "text-rose-300" };
  }
  if (percent >= 65) {
    return { bar: "bg-amber-400", text: "text-amber-300" };
  }
  return { bar: "bg-indigo-500", text: "text-indigo-300" };
}

function buildPolylinePoints(
  values: Array<number | null>,
  width: number,
  height: number,
): string {
  const count = values.length;
  if (count === 0) return "";
  const stepX = count > 1 ? width / (count - 1) : 0;
  const pts: string[] = [];
  for (let i = 0; i < count; i += 1) {
    const val = values[i];
    if (val === null) continue;
    const x = count === 1 ? width : i * stepX;
    const clamped = Math.max(0, Math.min(100, val));
    const y = height - (clamped / 100) * height;
    pts.push(`${x.toFixed(1)},${y.toFixed(1)}`);
  }
  return pts.join(" ");
}

function formatPercent(value: number | null): string {
  if (value === null) return "Indisponible";
  return `${Math.round(value)} %`;
}

export function ActivityCard() {
  const [snapshot, setSnapshot] = useState<SystemActivitySnapshot | null>(null);
  const [history, setHistory] = useState<HistoryPoint[]>([]);
  const [unavailable, setUnavailable] = useState(false);

  useEffect(() => {
    let active = true;
    let inFlight = false;

    const poll = async () => {
      if (inFlight) return;
      inFlight = true;
      try {
        const next = await readSystemActivity();
        if (active) {
          setSnapshot(next);
          setUnavailable(false);
          setHistory((prev) => {
            const point: HistoryPoint = {
              ramPercent: next.ramPercent,
              cpuPercent: next.cpuPercent,
            };
            const merged = [...prev, point];
            return merged.length > MAX_HISTORY_POINTS
              ? merged.slice(merged.length - MAX_HISTORY_POINTS)
              : merged;
          });
        }
      } catch {
        if (active) {
          setUnavailable(true);
        }
      } finally {
        inFlight = false;
      }
    };

    const pollIfVisible = () => {
      if (document.visibilityState === "hidden") return;
      void poll();
    };

    pollIfVisible();
    const timer = window.setInterval(pollIfVisible, REFRESH_INTERVAL_MS);
    const onVisibility = () => {
      if (document.visibilityState === "visible") {
        void poll();
      }
    };
    document.addEventListener("visibilitychange", onVisibility);

    return () => {
      active = false;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);

  const ramPercent = snapshot?.ramPercent ?? null;
  const cpuPercent = snapshot?.cpuPercent ?? null;
  const ramStyle = gaugeTone(ramPercent);
  const cpuStyle = gaugeTone(cpuPercent);

  const ramLine = buildPolylinePoints(
    history.map((p) => p.ramPercent),
    300,
    56,
  );
  const cpuLine = buildPolylinePoints(
    history.map((p) => p.cpuPercent),
    300,
    56,
  );

  const swapPct =
    snapshot && snapshot.swapUsedBytes !== null && snapshot.swapTotalBytes
      ? Math.round((snapshot.swapUsedBytes / snapshot.swapTotalBytes) * 100)
      : null;

  return (
    <Card className="p-5 space-y-4" aria-label="Activité du PC en direct">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Activity className="h-4 w-4 text-indigo-400" />
          <h3 className="text-sm font-semibold text-white">Activité du PC</h3>
        </div>
        <span className="text-xs text-zinc-500">
          {unavailable
            ? "Mesures indisponibles"
            : snapshot
              ? "En direct · actualisation 4 s"
              : "Lecture…"}
        </span>
      </div>

      {unavailable && !snapshot ? (
        <p className="text-xs text-zinc-400">
          Mesures d&apos;activité système indisponibles hors application de bureau.
        </p>
      ) : (
        <>
          {/* Jauges RAM, CPU, Swap */}
          <div className="grid gap-3 md:grid-cols-3">
            {/* RAM */}
            <div className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-3.5 space-y-2">
              <div className="flex items-center justify-between gap-2">
                <span className="inline-flex items-center gap-1.5 text-xs font-medium text-zinc-300">
                  <MemoryStick className="h-3.5 w-3.5 text-indigo-400" />
                  Mémoire vive (RAM)
                </span>
                <span className={`text-sm font-semibold tabular-nums ${ramStyle.text}`}>
                  {snapshot ? formatPercent(ramPercent) : "…"}
                </span>
              </div>
              <div className="h-2 w-full overflow-hidden rounded-full bg-zinc-800/90">
                <div
                  className={`h-full rounded-full transition-all duration-300 ${ramStyle.bar}`}
                  style={{ width: `${ramPercent !== null ? Math.max(2, Math.round(ramPercent)) : 0}%` }}
                />
              </div>
              <p className="text-[11px] text-zinc-500 tabular-nums">
                {snapshot && snapshot.ramUsedBytes !== null && snapshot.ramTotalBytes !== null
                  ? `${formatBytes(snapshot.ramUsedBytes)} utilisés sur ${formatBytes(snapshot.ramTotalBytes)}`
                  : snapshot
                    ? "Indisponible"
                    : "Lecture…"}
              </p>
            </div>

            {/* CPU */}
            <div className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-3.5 space-y-2">
              <div className="flex items-center justify-between gap-2">
                <span className="inline-flex items-center gap-1.5 text-xs font-medium text-zinc-300">
                  <Cpu className="h-3.5 w-3.5 text-sky-400" />
                  Processeur (CPU)
                </span>
                <span className={`text-sm font-semibold tabular-nums ${cpuStyle.text}`}>
                  {!snapshot
                    ? "…"
                    : !snapshot.cpuReady
                      ? "Calcul…"
                      : formatPercent(cpuPercent)}
                </span>
              </div>
              <div className="h-2 w-full overflow-hidden rounded-full bg-zinc-800/90">
                <div
                  className="h-full rounded-full bg-sky-400 transition-all duration-300"
                  style={{ width: `${cpuPercent !== null ? Math.max(2, Math.round(cpuPercent)) : 0}%` }}
                />
              </div>
              <p className="text-[11px] text-zinc-500">
                {!snapshot
                  ? "Lecture…"
                  : !snapshot.cpuReady
                    ? "Première mesure : charge exacte au prochain cycle"
                    : cpuPercent !== null
                      ? "Charge globale instantanée"
                      : "Indisponible"}
              </p>
            </div>

            {/* Swap */}
            <div className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-3.5 space-y-2">
              <div className="flex items-center justify-between gap-2">
                <span className="inline-flex items-center gap-1.5 text-xs font-medium text-zinc-300">
                  <Layers className="h-3.5 w-3.5 text-emerald-400" />
                  Mémoire d&apos;échange (swap)
                </span>
                <span className="text-sm font-semibold tabular-nums text-zinc-200">
                  {snapshot
                    ? swapPct !== null
                      ? `${swapPct} %`
                      : "Indisponible"
                    : "…"}
                </span>
              </div>
              <div className="h-2 w-full overflow-hidden rounded-full bg-zinc-800/90">
                <div
                  className="h-full rounded-full bg-emerald-400 transition-all duration-300"
                  style={{ width: `${swapPct !== null ? Math.max(swapPct > 0 ? 2 : 0, swapPct) : 0}%` }}
                />
              </div>
              <p className="text-[11px] text-zinc-500 tabular-nums">
                {snapshot && snapshot.swapUsedBytes !== null && snapshot.swapTotalBytes !== null
                  ? `${formatBytes(snapshot.swapUsedBytes)} sur ${formatBytes(snapshot.swapTotalBytes)}`
                  : snapshot
                    ? "Indisponible"
                    : "Lecture…"}
              </p>
            </div>
          </div>

          {/* Courbe des dernières minutes (en mémoire uniquement) */}
          <div className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-3.5 space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-zinc-400">
              <span>Évolution récente ({history.length} mesures en mémoire)</span>
              <div className="flex items-center gap-3">
                <span className="inline-flex items-center gap-1.5">
                  <span className="h-2 w-2 rounded-full bg-indigo-400" />
                  RAM
                </span>
                <span className="inline-flex items-center gap-1.5">
                  <span className="h-2 w-2 rounded-full bg-sky-400" />
                  CPU
                </span>
              </div>
            </div>
            <svg
              viewBox="0 0 300 60"
              preserveAspectRatio="none"
              className="h-16 w-full overflow-visible"
              role="img"
              aria-label="Courbe RAM et processeur des dernières minutes"
            >
              <line x1="0" y1="15" x2="300" y2="15" stroke="currentColor" className="text-zinc-800" strokeDasharray="3 3" />
              <line x1="0" y1="30" x2="300" y2="30" stroke="currentColor" className="text-zinc-800" strokeDasharray="3 3" />
              <line x1="0" y1="45" x2="300" y2="45" stroke="currentColor" className="text-zinc-800" strokeDasharray="3 3" />
              {ramLine ? (
                <polyline
                  fill="none"
                  stroke="#818cf8"
                  strokeWidth="2"
                  strokeLinejoin="round"
                  strokeLinecap="round"
                  points={ramLine}
                />
              ) : null}
              {cpuLine ? (
                <polyline
                  fill="none"
                  stroke="#38bdf8"
                  strokeWidth="2"
                  strokeLinejoin="round"
                  strokeLinecap="round"
                  points={cpuLine}
                />
              ) : null}
            </svg>
          </div>

          {/* Top 5 applications RAM & CPU (lecture seule) */}
          {snapshot ? (
            <div className="grid gap-3 md:grid-cols-2">
              <div className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-3.5 space-y-2">
                <div className="flex items-center justify-between text-xs">
                  <span className="font-medium text-zinc-200">Top 5 — Mémoire (RAM)</span>
                  <span className="text-[11px] text-zinc-500">Lecture seule</span>
                </div>
                {snapshot.topRam.length === 0 ? (
                  <p className="text-xs text-zinc-500">Indisponible</p>
                ) : (
                  <ul className="divide-y divide-zinc-800/60 text-xs">
                    {snapshot.topRam.map((app) => (
                      <li
                        key={app.name}
                        className="flex items-center justify-between gap-2 py-1.5"
                      >
                        <div className="flex items-center gap-1.5 min-w-0">
                          <span className="truncate text-zinc-200" title={app.name}>
                            {app.name}
                          </span>
                          {app.processCount > 1 ? (
                            <Badge tone="neutral">{app.processCount}</Badge>
                          ) : null}
                        </div>
                        <span className="shrink-0 font-medium text-indigo-300 tabular-nums">
                          {formatBytes(app.memoryBytes)}
                        </span>
                      </li>
                    ))}
                  </ul>
                )}
              </div>

              <div className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-3.5 space-y-2">
                <div className="flex items-center justify-between text-xs">
                  <span className="font-medium text-zinc-200">Top 5 — Processeur (CPU)</span>
                  <span className="text-[11px] text-zinc-500">Lecture seule</span>
                </div>
                {!snapshot.cpuReady ? (
                  <p className="text-xs text-zinc-500">
                    Calcul en cours (disponible au cycle suivant)…
                  </p>
                ) : snapshot.topCpu.length === 0 ? (
                  <p className="text-xs text-zinc-500">Activité processeur négligeable</p>
                ) : (
                  <ul className="divide-y divide-zinc-800/60 text-xs">
                    {snapshot.topCpu.map((app) => (
                      <li
                        key={app.name}
                        className="flex items-center justify-between gap-2 py-1.5"
                      >
                        <div className="flex items-center gap-1.5 min-w-0">
                          <span className="truncate text-zinc-200" title={app.name}>
                            {app.name}
                          </span>
                          {app.processCount > 1 ? (
                            <Badge tone="neutral">{app.processCount}</Badge>
                          ) : null}
                        </div>
                        <span className="shrink-0 font-medium text-sky-300 tabular-nums">
                          {app.cpuPercent !== null ? `${app.cpuPercent.toFixed(1)} %` : "—"}
                        </span>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </div>
          ) : null}
        </>
      )}
    </Card>
  );
}
