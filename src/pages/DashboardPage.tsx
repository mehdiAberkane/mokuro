import { Clock, Gamepad2, HardDrive, Layers, Package, Sparkles } from "lucide-react";
import type { PageId } from "../types/navigation";
import type { InstalledItem, ScanState, SizeScanProgress } from "../types/inventory";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { formatBytes, formatRelativeTime } from "../utils/format";

interface DashboardPageProps {
  items: InstalledItem[];
  scannedAtMs: number | null;
  scanDurationMs: number | null;
  scanState: ScanState;
  sizeProgress: SizeScanProgress;
  searchQuery: string;
  onNavigate: (page: PageId) => void;
}

export function DashboardPage({
  items,
  scannedAtMs,
  scanDurationMs,
  scanState,
  sizeProgress,
  searchQuery,
  onNavigate,
}: DashboardPageProps) {
  const programsCount = items.filter((item) => item.kind === "program").length;
  const gamesCount = items.filter((item) => item.kind === "game").length;
  const totalBytes = items.reduce((acc, item) => acc + (item.sizeBytes ?? 0), 0);
  const exactSizedCount = items.filter(
    (item) => item.sizeSource === "disk_exact" || item.sizeSource === "steam_manifest",
  ).length;

  const kpiCards = [
    {
      label: "Logiciels détectés",
      value: scanState === "ready" || items.length > 0 ? String(programsCount) : "—",
      hint: "Registre Windows 32 & 64 bits",
      icon: Package,
      accent: "text-indigo-400 bg-indigo-500/15",
    },
    {
      label: "Jeux détectés",
      value: scanState === "ready" || items.length > 0 ? String(gamesCount) : "—",
      hint: "Steam & launchers PC",
      icon: Gamepad2,
      accent: "text-emerald-400 bg-emerald-500/15",
    },
    {
      label: "Espace recensé",
      value: scanState === "ready" || items.length > 0 ? formatBytes(totalBytes) : "—",
      hint: sizeProgress.active
        ? `Calcul disque : ${sizeProgress.completed}/${sizeProgress.total}`
        : `${exactSizedCount} taille(s) exacte(s) en cache`,
      icon: HardDrive,
      accent: "text-sky-400 bg-sky-500/15",
    },
    {
      label: "Dernier scan",
      value:
        scanState === "scanning"
          ? "En cours…"
          : scannedAtMs
            ? formatRelativeTime(scannedAtMs)
            : "En attente",
      hint: scanDurationMs !== null ? `Analysé en ${scanDurationMs} ms` : "Scan automatique au lancement",
      icon: Clock,
      accent: "text-amber-400 bg-amber-500/15",
    },
  ];

  return (
    <div className="mx-auto max-w-6xl space-y-6">
      {searchQuery ? (
        <div className="flex items-center justify-between rounded-xl border border-indigo-500/30 bg-indigo-500/10 px-4 py-3 text-sm text-indigo-200">
          <span>
            Filtre global actif : <strong className="font-semibold">« {searchQuery} »</strong>
          </span>
          <Badge tone="indigo">
            {
              items.filter(
                (i) =>
                  i.name.toLowerCase().includes(searchQuery.toLowerCase()) ||
                  (i.publisher?.toLowerCase().includes(searchQuery.toLowerCase()) ?? false),
              ).length
            }{" "}
            correspondance(s)
          </Badge>
        </div>
      ) : null}

      <section className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4" aria-label="Indicateurs clés">
        {kpiCards.map(({ label, value, hint, icon: Icon, accent }) => (
          <Card key={label} className="p-5">
            <div className="flex items-start justify-between gap-3">
              <div>
                <p className="text-xs font-medium text-zinc-400">{label}</p>
                <p className="mt-2 text-2xl font-semibold tracking-tight text-white tabular-nums">
                  {value}
                </p>
              </div>
              <div className={`flex h-10 w-10 items-center justify-center rounded-lg ${accent}`}>
                <Icon className="h-5 w-5" />
              </div>
            </div>
            <p className="mt-3 text-xs text-zinc-500">{hint}</p>
          </Card>
        ))}
      </section>

      <div className="grid gap-6 lg:grid-cols-3">
        <Card className="p-6 lg:col-span-2">
          <div className="flex items-center justify-between gap-3">
            <div className="flex items-center gap-2.5">
              <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-indigo-500/15 text-indigo-400">
                <Sparkles className="h-4 w-4" />
              </div>
              <h2 className="text-base font-semibold text-white">
                Calcul disque asynchrone &amp; cache local actifs
              </h2>
            </div>
            <Badge tone="emerald">MOK-4 actif</Badge>
          </div>
          <p className="mt-3 text-sm leading-relaxed text-zinc-400">
            Mokuro charge instantanément le dernier inventaire depuis le cache local, puis rafraîchit
            le Registre Windows, les bibliothèques Steam et calcule en arrière-plan la taille réelle
            sur disque (sans bloquer l&apos;interface ni déclencher les fichiers OneDrive).
          </p>
          <div className="mt-5 flex flex-wrap gap-2.5">
            <Button variant="secondary" size="sm" onClick={() => onNavigate("programs")}>
              <Package className="h-4 w-4 text-indigo-400" />
              Voir les logiciels ({programsCount})
            </Button>
            <Button variant="secondary" size="sm" onClick={() => onNavigate("games")}>
              <Gamepad2 className="h-4 w-4 text-emerald-400" />
              Voir les jeux ({gamesCount})
            </Button>
            <Button variant="secondary" size="sm" onClick={() => onNavigate("storage")}>
              <HardDrive className="h-4 w-4 text-sky-400" />
              Analyse du stockage
            </Button>
          </div>
        </Card>

        <Card className="p-6">
          <div className="flex items-center gap-2.5">
            <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-zinc-800 text-zinc-300">
              <Layers className="h-4 w-4" />
            </div>
            <h2 className="text-base font-semibold text-white">Sources &amp; modules</h2>
          </div>
          <ul className="mt-4 space-y-3 text-sm">
            <li className="flex items-center justify-between">
              <span className="text-zinc-300">Registre Windows</span>
              <Badge tone="emerald">Actif</Badge>
            </li>
            <li className="flex items-center justify-between">
              <span className="text-zinc-300">Bibliothèque Steam</span>
              <Badge tone="emerald">Actif</Badge>
            </li>
            <li className="flex items-center justify-between">
              <span className="text-zinc-300">Tailles disque réelles</span>
              <Badge tone="emerald">Actif</Badge>
            </li>
            <li className="flex items-center justify-between">
              <span className="text-zinc-300">Filtres &amp; fiches détail</span>
              <Badge tone="amber">MOK-5</Badge>
            </li>
          </ul>
        </Card>
      </div>
    </div>
  );
}
