import { useMemo } from "react";
import { Gamepad2, HardDrive, Package } from "lucide-react";
import type { InstalledItem } from "../types/inventory";
import { computeInventoryStats } from "../utils/inventoryFilter";
import { formatBytes } from "../utils/format";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { EmptyState } from "../components/ui/EmptyState";
import { ItemIcon } from "../components/inventory/ItemIcon";

interface StoragePageProps {
  items: InstalledItem[];
  onSelectItem: (item: InstalledItem) => void;
}

export function StoragePage({ items, onSelectItem }: StoragePageProps) {
  const stats = useMemo(() => computeInventoryStats(items), [items]);

  if (items.length === 0) {
    return (
      <div className="mx-auto max-w-6xl">
        <EmptyState
          icon={HardDrive}
          title="Analyse du stockage par disque"
          description="Lancez un scan pour visualiser la répartition par lecteur (C:, D:, …), le poids des logiciels face aux jeux et le top des programmes les plus volumineux."
        />
      </div>
    );
  }

  const programsPct =
    stats.totalBytes > 0 ? Math.round((stats.programsBytes / stats.totalBytes) * 100) : 0;
  const gamesPct = stats.totalBytes > 0 ? 100 - programsPct : 0;

  return (
    <div className="mx-auto max-w-6xl space-y-6">
      <Card className="p-6 space-y-4">
        <div className="flex items-center justify-between">
          <h2 className="text-base font-semibold text-white">Logiciels vs Jeux vidéo</h2>
          <span className="text-sm font-semibold text-zinc-200 tabular-nums">
            Total : {formatBytes(stats.totalBytes)}
          </span>
        </div>

        <div className="flex h-3.5 w-full overflow-hidden rounded-full bg-zinc-800">
          <div
            className="bg-indigo-500 transition-all duration-300"
            style={{ width: `${programsPct}%` }}
            title={`Logiciels : ${programsPct}%`}
          />
          <div
            className="bg-emerald-500 transition-all duration-300"
            style={{ width: `${gamesPct}%` }}
            title={`Jeux vidéo : ${gamesPct}%`}
          />
        </div>

        <div className="flex flex-wrap items-center gap-6 text-xs text-zinc-300">
          <div className="flex items-center gap-2">
            <span className="h-2.5 w-2.5 rounded-full bg-indigo-500" />
            <Package className="h-3.5 w-3.5 text-indigo-400" />
            <span>
              Logiciels : <strong>{formatBytes(stats.programsBytes)}</strong> ({programsPct}%)
            </span>
          </div>
          <div className="flex items-center gap-2">
            <span className="h-2.5 w-2.5 rounded-full bg-emerald-500" />
            <Gamepad2 className="h-3.5 w-3.5 text-emerald-400" />
            <span>
              Jeux vidéo : <strong>{formatBytes(stats.gamesBytes)}</strong> ({gamesPct}%)
            </span>
          </div>
        </div>
      </Card>

      <div className="grid gap-6 lg:grid-cols-2">
        <Card className="p-6 space-y-4">
          <h2 className="text-base font-semibold text-white">Espace occupé par lecteur</h2>
          <div className="space-y-4">
            {stats.driveBreakdown.map((drive) => (
              <div key={drive.drive} className="space-y-1.5">
                <div className="flex items-center justify-between text-xs">
                  <div className="flex items-center gap-2">
                    <Badge tone="sky">{drive.drive}</Badge>
                    <span className="text-zinc-400">{drive.count} programme(s)</span>
                  </div>
                  <span className="font-semibold text-zinc-100 tabular-nums">
                    {formatBytes(drive.totalBytes)} ({drive.percent}%)
                  </span>
                </div>
                <div className="h-2.5 w-full overflow-hidden rounded-full bg-zinc-800">
                  <div
                    className="h-full rounded-full bg-gradient-to-r from-sky-500 to-indigo-400"
                    style={{ width: `${Math.max(2, drive.percent)}%` }}
                  />
                </div>
              </div>
            ))}
          </div>
        </Card>

        <Card className="p-6 space-y-4">
          <h2 className="text-base font-semibold text-white">Top des plus volumineux</h2>
          <div className="divide-y divide-zinc-800/60">
            {stats.topHeaviest.map((item) => (
              <button
                key={item.id}
                type="button"
                onClick={() => onSelectItem(item)}
                className="flex w-full items-center justify-between gap-3 py-2.5 text-left transition-colors hover:bg-surface-850/70 rounded-lg px-2 -mx-2 cursor-pointer"
              >
                <div className="flex items-center gap-2.5 min-w-0">
                  <ItemIcon item={item} size="sm" />
                  <div className="min-w-0">
                    <div className="truncate text-sm font-medium text-zinc-100">{item.name}</div>
                    <div className="truncate text-xs text-zinc-500">
                      {item.installLocation ?? item.publisher ?? "—"}
                    </div>
                  </div>
                </div>
                <span className="shrink-0 text-sm font-semibold text-zinc-200 tabular-nums">
                  {formatBytes(item.sizeBytes)}
                </span>
              </button>
            ))}
          </div>
        </Card>
      </div>
    </div>
  );
}
