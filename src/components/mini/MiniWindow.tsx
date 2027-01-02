import { useEffect, useState } from "react";
import { AppWindow } from "lucide-react";
import {
  getMiniSummary,
  listenMiniSummary,
  showMainWindow,
  type MiniSummary,
} from "../../services/miniWindowService";
import { formatBytes, formatRelativeTime } from "../../utils/format";
import { isMacPlatform } from "../../utils/platform";

/** L'espace libre change sans scan : relu régulièrement. */
export const MINI_REFRESH_MS = 60_000;
const DISK_ALERT_PERCENT = 90;

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex items-baseline justify-between gap-2 text-xs">
      <dt className="text-zinc-400">{label}</dt>
      <dd className="font-medium tabular-nums text-zinc-100">{value}</dd>
    </div>
  );
}

function DiskGauge({ disk }: { disk: NonNullable<MiniSummary["disk"]> }) {
  const used = Math.round(((disk.totalBytes - disk.freeBytes) / disk.totalBytes) * 100);
  const percent = Math.min(100, Math.max(0, used));
  const isAlert = disk.alert ?? percent >= DISK_ALERT_PERCENT;
  return (
    <div>
      <p className="flex items-baseline gap-1.5">
        <span className="text-xl font-semibold tabular-nums text-white">
          {formatBytes(disk.freeBytes)}
        </span>
        <span className="text-xs text-zinc-400">libres sur {formatBytes(disk.totalBytes)}</span>
      </p>
      <div
        role="meter"
        aria-label="Espace disque utilisé"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent}
        className="mt-1.5 h-1.5 overflow-hidden rounded-full bg-zinc-800"
      >
        <div
          className={`h-full rounded-full ${isAlert ? "bg-rose-500" : "bg-indigo-500"}`}
          style={{ width: `${percent}%` }}
        />
      </div>
    </div>
  );
}

export function MiniWindow() {
  const [summary, setSummary] = useState<MiniSummary | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    const refresh = () => {
      getMiniSummary()
        .then((next) => {
          if (!active) return;
          setSummary(next);
          setFailed(false);
        })
        .catch(() => {
          if (active) setFailed(true);
        });
    };

    refresh();
    const timer = window.setInterval(refresh, MINI_REFRESH_MS);
    listenMiniSummary(refresh)
      .then((fn) => {
        if (active) unlisten = fn;
        else fn();
      })
      .catch(() => {
        // Hors contexte Tauri : la relecture périodique suffit.
      });
    return () => {
      active = false;
      window.clearInterval(timer);
      unlisten?.();
    };
  }, []);

  const scan = summary?.scan ?? null;
  const mac = isMacPlatform();

  return (
    <div data-tauri-drag-region="deep" className="flex h-screen flex-col bg-surface-900">
      {/* Sur macOS, pl-20 laisse la place aux feux tricolores natifs à gauche. */}
      <header
        className={`flex h-8 shrink-0 items-center ${
          mac ? "justify-end px-2 pl-20" : "justify-between px-3"
        }`}
      >
        {!mac ? (
          <span className="text-[11px] font-medium uppercase tracking-wider text-zinc-500">
            Widget
          </span>
        ) : null}
        <button
          type="button"
          onClick={() => void showMainWindow().catch(() => {})}
          aria-label="Ouvrir Mokuro"
          title="Ouvrir Mokuro"
          className="flex cursor-pointer items-center gap-1.5 rounded-md px-1.5 py-1 text-xs font-medium text-zinc-400 hover:bg-surface-800 hover:text-zinc-100"
        >
          Mokuro
          <AppWindow className="h-3.5 w-3.5" aria-hidden="true" />
        </button>
      </header>

      <div className="flex min-h-0 flex-1 flex-col gap-2.5 px-4 pb-3 pt-1">
        {summary?.disk ? (
          <DiskGauge disk={summary.disk} />
        ) : summary ? (
          <p className="text-xs text-zinc-400">Espace disque indisponible</p>
        ) : null}

        {scan ? (
          <dl className="space-y-1">
            <Stat label="Applications" value={String(scan.programCount)} />
            <Stat label="Jeux" value={String(scan.gameCount)} />
            <Stat label="Taille totale" value={formatBytes(scan.totalBytes)} />
            <Stat
              label="Mises à jour"
              value={scan.updatesAvailable === null ? "Non vérifiées" : String(scan.updatesAvailable)}
            />
          </dl>
        ) : null}

        <p className="mt-auto truncate text-[11px] text-zinc-500">
          {failed
            ? "Lecture impossible"
            : scan
              ? `Dernier scan : ${formatRelativeTime(scan.scannedAtMs).toLowerCase()}`
              : summary
                ? "Lancez un scan complet dans Mokuro"
                : "Chargement…"}
        </p>
      </div>
    </div>
  );
}
