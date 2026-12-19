import { useMemo } from "react";
import type { HistorySummary } from "../../types/inventory";
import { formatBytes } from "../../utils/format";

export type HistoryChartMode = "drive" | "category";

interface Series {
  key: string;
  label: string;
  color: string;
  values: number[];
}

const PALETTE = ["#818cf8", "#34d399", "#fbbf24", "#38bdf8", "#fb7185", "#a78bfa"];
const WIDTH = 640;
const HEIGHT = 220;
const PAD = { top: 12, right: 16, bottom: 28, left: 64 };

const CATEGORIES: Array<{ key: string; label: string; pick: (s: HistorySummary) => number }> = [
  { key: "games", label: "Jeux", pick: (s) => s.gamesBytes },
  { key: "programs", label: "Programmes", pick: (s) => s.programsBytes },
  { key: "store", label: "Microsoft Store", pick: (s) => s.storeBytes },
];

function buildSeries(summaries: readonly HistorySummary[], mode: HistoryChartMode): Series[] {
  if (mode === "category") {
    return CATEGORIES.map(({ key, label, pick }, index) => ({
      key,
      label,
      color: PALETTE[index],
      values: summaries.map(pick),
    }));
  }
  const drives = [...new Set(summaries.flatMap((s) => Object.keys(s.bytesByDrive)))].sort();
  return drives.map((drive, index) => ({
    key: drive,
    label: drive === "?" ? "Lecteur inconnu" : drive,
    color: PALETTE[index % PALETTE.length],
    values: summaries.map((s) => s.bytesByDrive[drive] ?? 0),
  }));
}

const formatDay = (ms: number) =>
  new Date(ms).toLocaleDateString("fr-FR", { day: "2-digit", month: "2-digit" });

/** Courbes de l'espace occupé, une par lecteur ou par catégorie. */
export function HistoryChart({
  summaries,
  mode,
}: {
  summaries: readonly HistorySummary[];
  mode: HistoryChartMode;
}) {
  const series = useMemo(() => buildSeries(summaries, mode), [summaries, mode]);
  const max = Math.max(1, ...series.flatMap((s) => s.values));
  const innerW = WIDTH - PAD.left - PAD.right;
  const innerH = HEIGHT - PAD.top - PAD.bottom;
  const x = (i: number) =>
    PAD.left + (summaries.length > 1 ? (i / (summaries.length - 1)) * innerW : innerW / 2);
  const y = (v: number) => PAD.top + innerH - (v / max) * innerH;
  const ticks = [0, 0.5, 1].map((f) => f * max);
  const labelEvery = Math.max(1, Math.ceil(summaries.length / 6));

  return (
    <figure className="space-y-3">
      <svg
        viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
        className="w-full"
        role="img"
        aria-label={`Espace occupé par ${mode === "drive" ? "lecteur" : "catégorie"} au fil des scans`}
      >
        {ticks.map((tick) => (
          <g key={tick}>
            <line x1={PAD.left} x2={WIDTH - PAD.right} y1={y(tick)} y2={y(tick)} stroke="#27272a" />
            <text x={PAD.left - 8} y={y(tick) + 4} textAnchor="end" fontSize="11" fill="#71717a">
              {formatBytes(tick)}
            </text>
          </g>
        ))}
        {summaries.map((summary, i) =>
          i % labelEvery === 0 || i === summaries.length - 1 ? (
            <text
              key={summary.scannedAtMs}
              x={x(i)}
              y={HEIGHT - 8}
              textAnchor="middle"
              fontSize="11"
              fill="#71717a"
            >
              {formatDay(summary.scannedAtMs)}
            </text>
          ) : null,
        )}
        {series.map((s) => (
          <g key={s.key}>
            <polyline
              fill="none"
              stroke={s.color}
              strokeWidth="2"
              points={s.values.map((v, i) => `${x(i)},${y(v)}`).join(" ")}
            />
            {s.values.map((v, i) => (
              <circle key={summaries[i].scannedAtMs} cx={x(i)} cy={y(v)} r="3" fill={s.color}>
                <title>{`${s.label} · ${formatDay(summaries[i].scannedAtMs)} : ${formatBytes(v)}`}</title>
              </circle>
            ))}
          </g>
        ))}
      </svg>
      <figcaption className="flex flex-wrap gap-x-4 gap-y-1 text-xs text-zinc-400">
        {series.map((s) => (
          <span key={s.key} className="inline-flex items-center gap-1.5">
            <span className="h-2 w-2 rounded-full" style={{ backgroundColor: s.color }} />
            {s.label} : {formatBytes(s.values[s.values.length - 1] ?? 0)}
          </span>
        ))}
      </figcaption>
    </figure>
  );
}
