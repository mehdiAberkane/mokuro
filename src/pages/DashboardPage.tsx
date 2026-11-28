import { Clock, Gamepad2, HardDrive, Layers, Package, Sparkles } from "lucide-react";
import type { PageId } from "../types/navigation";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";

interface DashboardPageProps {
  searchQuery: string;
  onNavigate: (page: PageId) => void;
}

const KPI_CARDS = [
  {
    label: "Logiciels détectés",
    value: "—",
    hint: "Registre Windows 32 & 64 bits",
    icon: Package,
    accent: "text-indigo-400 bg-indigo-500/15",
  },
  {
    label: "Jeux installés",
    value: "—",
    hint: "Steam & launchers PC",
    icon: Gamepad2,
    accent: "text-emerald-400 bg-emerald-500/15",
  },
  {
    label: "Espace analysé",
    value: "—",
    hint: "Taille réelle calculée sur disque",
    icon: HardDrive,
    accent: "text-sky-400 bg-sky-500/15",
  },
  {
    label: "Dernier scan",
    value: "En attente",
    hint: "En attente du module de scan",
    icon: Clock,
    accent: "text-amber-400 bg-amber-500/15",
  },
];

export function DashboardPage({ searchQuery, onNavigate }: DashboardPageProps) {
  return (
    <div className="mx-auto max-w-6xl space-y-6">
      {searchQuery ? (
        <div className="flex items-center justify-between rounded-xl border border-indigo-500/30 bg-indigo-500/10 px-4 py-3 text-sm text-indigo-200">
          <span>
            Filtre global actif : <strong className="font-semibold">« {searchQuery} »</strong>
          </span>
          <Badge tone="indigo">Résultats disponibles après activation des scanners</Badge>
        </div>
      ) : null}

      {/* KPI Row */}
      <section className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4" aria-label="Indicateurs clés">
        {KPI_CARDS.map(({ label, value, hint, icon: Icon, accent }) => (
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

      {/* Welcome & quick sections */}
      <div className="grid gap-6 lg:grid-cols-3">
        <Card className="p-6 lg:col-span-2">
          <div className="flex items-center justify-between gap-3">
            <div className="flex items-center gap-2.5">
              <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-indigo-500/15 text-indigo-400">
                <Sparkles className="h-4 w-4" />
              </div>
              <h2 className="text-base font-semibold text-white">
                Socle de l&apos;interface Mokuro prêt
              </h2>
            </div>
            <Badge tone="indigo">Phase MVP</Badge>
          </div>
          <p className="mt-3 text-sm leading-relaxed text-zinc-400">
            L&apos;architecture visuelle, la navigation principale et la recherche globale sont en
            place. Les prochaines étapes vont connecter les moteurs Rust natifs pour recenser
            automatiquement vos programmes Windows, vos bibliothèques Steam et l&apos;espace disque
            réel occupé.
          </p>
          <div className="mt-5 flex flex-wrap gap-2.5">
            <Button variant="secondary" size="sm" onClick={() => onNavigate("programs")}>
              <Package className="h-4 w-4 text-indigo-400" />
              Voir les logiciels
            </Button>
            <Button variant="secondary" size="sm" onClick={() => onNavigate("games")}>
              <Gamepad2 className="h-4 w-4 text-emerald-400" />
              Voir les jeux vidéo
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
            <h2 className="text-base font-semibold text-white">Sources prévues</h2>
          </div>
          <ul className="mt-4 space-y-3 text-sm">
            <li className="flex items-center justify-between">
              <span className="text-zinc-300">Registre Windows</span>
              <Badge tone="amber">MOK-2</Badge>
            </li>
            <li className="flex items-center justify-between">
              <span className="text-zinc-300">Bibliothèque Steam</span>
              <Badge tone="amber">MOK-3</Badge>
            </li>
            <li className="flex items-center justify-between">
              <span className="text-zinc-300">Tailles disque réelles</span>
              <Badge tone="amber">MOK-4</Badge>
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
