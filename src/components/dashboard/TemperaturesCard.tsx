import { useEffect, useState } from "react";
import { Cpu, HardDrive, Monitor, Thermometer } from "lucide-react";
import type { SensorKind, TemperaturesReport, ThermalLevel } from "../../types/inventory";
import { readTemperatures } from "../../services/inventoryService";
import { Card } from "../ui/Card";
import { Badge } from "../ui/Badge";

const REFRESH_INTERVAL_MS = 4000;

const KIND_LABELS: Record<SensorKind, string> = {
  cpu: "Processeur",
  gpu: "Carte graphique",
  disk: "Disque",
  battery: "Batterie",
  motherboard: "Carte mère",
  other: "Capteur",
};

const LEVEL_META: Record<
  ThermalLevel,
  { label: string; tone: "emerald" | "amber" | "rose"; valueClass: string }
> = {
  normal: { label: "Normal", tone: "emerald", valueClass: "text-emerald-300" },
  warm: { label: "Chaud", tone: "amber", valueClass: "text-amber-300" },
  critical: { label: "Critique", tone: "rose", valueClass: "text-rose-300" },
};

function sensorIcon(kind: SensorKind) {
  switch (kind) {
    case "cpu":
      return Cpu;
    case "gpu":
      return Monitor;
    case "disk":
      return HardDrive;
    default:
      return Thermometer;
  }
}

export function TemperaturesCard() {
  const [report, setReport] = useState<TemperaturesReport | null>(null);
  const [unavailable, setUnavailable] = useState(false);

  useEffect(() => {
    let active = true;
    let inFlight = false;

    const poll = async () => {
      if (inFlight) return;
      inFlight = true;
      try {
        const next = await readTemperatures();
        if (active) {
          setReport(next);
          setUnavailable(false);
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

  const sensors = report?.sensors ?? [];
  const details = report?.details ?? [];

  return (
    <Card className="p-5 space-y-3" aria-label="Températures des composants">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Thermometer className="h-4 w-4 text-sky-400" />
          <h3 className="text-sm font-semibold text-white">Températures</h3>
        </div>
        <span className="text-xs text-zinc-500">
          {sensors.length > 0
            ? `${details.length || sensors.length} capteur(s) · actualisation 4 s`
            : unavailable
              ? "Capteurs non disponibles"
              : report
                ? "Aucun capteur exposé"
                : "Lecture…"}
        </span>
      </div>

      {sensors.length > 0 ? (
        <div className="grid gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
          {sensors.map((sensor) => {
            const meta = LEVEL_META[sensor.level];
            const Icon = sensorIcon(sensor.kind);
            const grouped = details.filter((detail) => detail.kind === sensor.kind).length;
            return (
              <div
                key={sensor.id}
                className="flex items-center justify-between gap-2 rounded-xl border border-zinc-800/80 bg-surface-950/60 px-3.5 py-2.5"
              >
                <div className="flex items-center gap-2.5 min-w-0">
                  <Icon className="h-4 w-4 shrink-0 text-zinc-400" />
                  <div className="min-w-0">
                    <p className="truncate text-xs font-medium text-zinc-100" title={sensor.label}>
                      {sensor.label}
                    </p>
                    <p className="text-[11px] text-zinc-500">
                      {grouped > 1
                        ? `Le plus chaud de ${grouped} capteurs`
                        : grouped === 1
                          ? "1 capteur"
                          : KIND_LABELS[sensor.kind]}
                    </p>
                  </div>
                </div>
                <div className="flex items-center gap-1.5 shrink-0">
                  <span className={`text-sm font-semibold tabular-nums ${meta.valueClass}`}>
                    {Math.round(sensor.celsius)} °C
                  </span>
                  <Badge tone={meta.tone}>{meta.label}</Badge>
                </div>
              </div>
            );
          })}
        </div>
      ) : (
        <p className="text-xs text-zinc-400">
          {unavailable
            ? "Capteurs thermiques non disponibles hors application de bureau."
            : report?.note ?? "Lecture des capteurs thermiques en cours…"}
        </p>
      )}

      {details.length > 0 ? (
        <details className="text-xs text-zinc-400">
          <summary className="cursor-pointer text-zinc-300">Voir tous les capteurs</summary>
          <ul className="mt-2 grid gap-x-6 gap-y-1 sm:grid-cols-2 lg:grid-cols-4">
            {details.map((sensor) => (
              <li key={sensor.id} className="flex justify-between gap-2">
                <span className="truncate" title={sensor.label}>
                  {sensor.label}
                </span>
                <span className="shrink-0 tabular-nums">{Math.round(sensor.celsius)} °C</span>
              </li>
            ))}
          </ul>
        </details>
      ) : null}

      {sensors.length > 0 && report?.note ? (
        <p className="text-[11px] text-zinc-500">{report.note}</p>
      ) : null}
    </Card>
  );
}
