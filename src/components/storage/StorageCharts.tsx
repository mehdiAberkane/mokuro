import { useState } from "react";
import { Gamepad2, Package } from "lucide-react";
import type { ItemKind } from "../../types/inventory";
import type { DriveAnalyticsEntry } from "../../utils/storageAnalytics";
import { formatBytes } from "../../utils/format";
import { Badge } from "../ui/Badge";

interface CategoryDonutChartProps {
  programsBytes: number;
  gamesBytes: number;
  programsCount: number;
  gamesCount: number;
  activeKind: "all" | ItemKind;
  onSelectKind: (kind: "all" | ItemKind) => void;
}

export function CategoryDonutChart({
  programsBytes,
  gamesBytes,
  programsCount,
  gamesCount,
  activeKind,
  onSelectKind,
}: CategoryDonutChartProps) {
  const [hovered, setHovered] = useState<ItemKind | null>(null);

  const totalBytes = programsBytes + gamesBytes;
  const radius = 58;
  const strokeWidth = 18;
  const circumference = 2 * Math.PI * radius;

  const programsRatio = totalBytes > 0 ? programsBytes / totalBytes : 0;
  const gamesRatio = totalBytes > 0 ? gamesBytes / totalBytes : 0;
  const programsDash = programsRatio * circumference;
  const gamesDash = gamesRatio * circumference;

  const programsPct = totalBytes > 0 ? Math.round(programsRatio * 100) : 0;
  const gamesPct = totalBytes > 0 ? 100 - programsPct : 0;

  const focusedKind = hovered ?? (activeKind !== "all" ? activeKind : null);

  const centerLabel =
    focusedKind === "program"
      ? "Logiciels"
      : focusedKind === "game"
        ? "Jeux vidéo"
        : "Total analysé";
  const centerValue =
    focusedKind === "program"
      ? formatBytes(programsBytes)
      : focusedKind === "game"
        ? formatBytes(gamesBytes)
        : formatBytes(totalBytes);
  const centerSub =
    focusedKind === "program"
      ? `${programsPct}% · ${programsCount} élém.`
      : focusedKind === "game"
        ? `${gamesPct}% · ${gamesCount} élém.`
        : `${programsCount + gamesCount} élément(s)`;

  const toggleKind = (kind: ItemKind) => {
    onSelectKind(activeKind === kind ? "all" : kind);
  };

  return (
    <div className="flex flex-col items-center gap-6 sm:flex-row">
      {/* Interactive SVG Donut */}
      <div className="relative h-44 w-44 shrink-0">
        <svg viewBox="0 0 160 160" className="h-full w-full -rotate-90" role="img" aria-label="Répartition Logiciels vs Jeux vidéo">
          <circle
            cx="80"
            cy="80"
            r={radius}
            fill="none"
            stroke="currentColor"
            strokeWidth={strokeWidth}
            className="text-zinc-800/80"
          />

          {programsDash > 0 ? (
            <circle
              cx="80"
              cy="80"
              r={radius}
              fill="none"
              stroke="currentColor"
              strokeWidth={hovered === "program" || activeKind === "program" ? strokeWidth + 3 : strokeWidth}
              strokeDasharray={`${programsDash} ${circumference}`}
              strokeDashoffset={0}
              strokeLinecap="butt"
              className="cursor-pointer text-indigo-500 transition-all duration-200"
              opacity={activeKind === "game" ? 0.35 : 1}
              onMouseEnter={() => setHovered("program")}
              onMouseLeave={() => setHovered(null)}
              onClick={() => toggleKind("program")}
            />
          ) : null}

          {gamesDash > 0 ? (
            <circle
              cx="80"
              cy="80"
              r={radius}
              fill="none"
              stroke="currentColor"
              strokeWidth={hovered === "game" || activeKind === "game" ? strokeWidth + 3 : strokeWidth}
              strokeDasharray={`${gamesDash} ${circumference}`}
              strokeDashoffset={-programsDash}
              strokeLinecap="butt"
              className="cursor-pointer text-emerald-500 transition-all duration-200"
              opacity={activeKind === "program" ? 0.35 : 1}
              onMouseEnter={() => setHovered("game")}
              onMouseLeave={() => setHovered(null)}
              onClick={() => toggleKind("game")}
            />
          ) : null}
        </svg>

        <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center px-4 text-center">
          <span className="text-[11px] font-medium text-zinc-400">{centerLabel}</span>
          <span className="mt-0.5 text-base font-bold text-white tabular-nums">{centerValue}</span>
          <span className="mt-0.5 text-[11px] text-zinc-500 tabular-nums">{centerSub}</span>
        </div>
      </div>

      {/* Interactive Legend Buttons */}
      <div className="flex-1 w-full space-y-2.5">
        <button
          type="button"
          onClick={() => toggleKind("program")}
          onMouseEnter={() => setHovered("program")}
          onMouseLeave={() => setHovered(null)}
          aria-pressed={activeKind === "program"}
          className={`flex w-full items-center justify-between gap-3 rounded-xl border px-3.5 py-2.5 text-left transition-colors cursor-pointer ${
            activeKind === "program"
              ? "border-indigo-500/60 bg-indigo-500/15"
              : "border-zinc-800/80 bg-surface-950/60 hover:border-indigo-500/40"
          }`}
        >
          <div className="flex items-center gap-2.5">
            <span className="flex h-8 w-8 items-center justify-center rounded-lg bg-indigo-500/15 text-indigo-400">
              <Package className="h-4 w-4" />
            </span>
            <div>
              <div className="text-sm font-medium text-zinc-100">Logiciels</div>
              <div className="text-xs text-zinc-500">{programsCount} installé(s)</div>
            </div>
          </div>
          <div className="text-right tabular-nums">
            <div className="text-sm font-semibold text-zinc-100">{formatBytes(programsBytes)}</div>
            <div className="text-xs text-indigo-300">{programsPct}%</div>
          </div>
        </button>

        <button
          type="button"
          onClick={() => toggleKind("game")}
          onMouseEnter={() => setHovered("game")}
          onMouseLeave={() => setHovered(null)}
          aria-pressed={activeKind === "game"}
          className={`flex w-full items-center justify-between gap-3 rounded-xl border px-3.5 py-2.5 text-left transition-colors cursor-pointer ${
            activeKind === "game"
              ? "border-emerald-500/60 bg-emerald-500/15"
              : "border-zinc-800/80 bg-surface-950/60 hover:border-emerald-500/40"
          }`}
        >
          <div className="flex items-center gap-2.5">
            <span className="flex h-8 w-8 items-center justify-center rounded-lg bg-emerald-500/15 text-emerald-400">
              <Gamepad2 className="h-4 w-4" />
            </span>
            <div>
              <div className="text-sm font-medium text-zinc-100">Jeux vidéo</div>
              <div className="text-xs text-zinc-500">{gamesCount} installé(s)</div>
            </div>
          </div>
          <div className="text-right tabular-nums">
            <div className="text-sm font-semibold text-zinc-100">{formatBytes(gamesBytes)}</div>
            <div className="text-xs text-emerald-300">{gamesPct}%</div>
          </div>
        </button>
      </div>
    </div>
  );
}

interface DriveStackedBarChartProps {
  drives: DriveAnalyticsEntry[];
  selectedDrive: "all" | string;
  onSelectDrive: (drive: "all" | string) => void;
}

export function DriveStackedBarChart({
  drives,
  selectedDrive,
  onSelectDrive,
}: DriveStackedBarChartProps) {
  const maxDriveBytes = Math.max(1, ...drives.map((d) => d.totalBytes));

  return (
    <div className="space-y-3">
      {drives.map((entry) => {
        const isSelected = selectedDrive === entry.drive;
        const barWidthPct = Math.max(4, Math.round((entry.totalBytes / maxDriveBytes) * 100));
        const programsSharePct =
          entry.totalBytes > 0 ? Math.round((entry.programsBytes / entry.totalBytes) * 100) : 0;
        const gamesSharePct = entry.totalBytes > 0 ? 100 - programsSharePct : 0;

        return (
          <button
            key={entry.drive}
            type="button"
            onClick={() => onSelectDrive(isSelected ? "all" : entry.drive)}
            aria-pressed={isSelected}
            className={`block w-full rounded-xl border p-3 text-left transition-colors cursor-pointer ${
              isSelected
                ? "border-sky-500/60 bg-sky-500/10"
                : "border-zinc-800/70 bg-surface-950/50 hover:border-zinc-700"
            }`}
          >
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
              <div className="flex items-center gap-2">
                <Badge tone={isSelected ? "indigo" : "sky"}>{entry.drive}</Badge>
                <span className="text-zinc-400">
                  {entry.totalCount} élém. ({entry.programsCount} log. · {entry.gamesCount} jeu(x))
                </span>
              </div>
              <span className="font-semibold text-zinc-100 tabular-nums">
                {formatBytes(entry.totalBytes)}{" "}
                <span className="font-normal text-zinc-500">({entry.percent}%)</span>
              </span>
            </div>

            <div className="mt-2 h-3 w-full overflow-hidden rounded-full bg-zinc-800/90">
              <div
                className="flex h-full overflow-hidden rounded-full transition-all duration-300"
                style={{ width: `${barWidthPct}%` }}
              >
                {programsSharePct > 0 ? (
                  <div
                    className="h-full bg-indigo-500"
                    style={{ width: `${programsSharePct}%` }}
                    title={`Logiciels : ${formatBytes(entry.programsBytes)}`}
                  />
                ) : null}
                {gamesSharePct > 0 ? (
                  <div
                    className="h-full bg-emerald-500"
                    style={{ width: `${gamesSharePct}%` }}
                    title={`Jeux vidéo : ${formatBytes(entry.gamesBytes)}`}
                  />
                ) : null}
              </div>
            </div>
          </button>
        );
      })}
    </div>
  );
}
