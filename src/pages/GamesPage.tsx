import { Gamepad2 } from "lucide-react";
import type { InstalledItem } from "../types/inventory";
import { EmptyState } from "../components/ui/EmptyState";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { formatBytes, formatSourceLabel } from "../utils/format";

interface GamesPageProps {
  items: InstalledItem[];
  searchQuery: string;
}

export function GamesPage({ items, searchQuery }: GamesPageProps) {
  const q = searchQuery.trim().toLowerCase();
  const filtered = items.filter((item) => {
    if (!q) return true;
    return (
      item.name.toLowerCase().includes(q) ||
      (item.publisher?.toLowerCase().includes(q) ?? false) ||
      (item.installLocation?.toLowerCase().includes(q) ?? false)
    );
  });

  if (filtered.length === 0) {
    return (
      <div className="mx-auto max-w-6xl space-y-6">
        <EmptyState
          icon={Gamepad2}
          title={
            searchQuery
              ? `Aucun jeu correspondant à « ${searchQuery} »`
              : "Aucun jeu détecté pour le moment"
          }
          description="Le scanner dédié aux bibliothèques Steam (MOK-3) viendra compléter et enrichir cette vue avec tous vos jeux et leur taille réelle sur disque."
        />
      </div>
    );
  }

  return (
    <div className="mx-auto max-w-6xl space-y-4">
      <div className="flex items-center justify-between text-xs text-zinc-400">
        <span>
          <strong className="text-zinc-200">{filtered.length}</strong> jeu(x) affiché(s)
        </span>
      </div>

      <Card className="overflow-hidden">
        <div className="overflow-x-auto">
          <table className="w-full text-left text-sm">
            <thead className="border-b border-zinc-800/80 bg-surface-950/60 text-xs uppercase tracking-wider text-zinc-500">
              <tr>
                <th className="px-4 py-3 font-medium">Jeu</th>
                <th className="px-4 py-3 font-medium">Taille</th>
                <th className="px-4 py-3 font-medium">Dernière session</th>
                <th className="px-4 py-3 font-medium">Emplacement</th>
                <th className="px-4 py-3 font-medium">Source</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-zinc-800/60">
              {filtered.map((item) => (
                <tr key={item.id} className="transition-colors hover:bg-surface-850/80">
                  <td className="px-4 py-3">
                    <div className="font-medium text-zinc-100">{item.name}</div>
                    <div className="text-xs text-zinc-500">
                      {[
                        item.publisher,
                        item.steamAppId ? `AppID ${item.steamAppId}` : null,
                      ]
                        .filter(Boolean)
                        .join(" • ") || "—"}
                    </div>
                  </td>
                  <td className="px-4 py-3 tabular-nums text-zinc-300">
                    {formatBytes(item.sizeBytes)}
                  </td>
                  <td className="px-4 py-3 font-mono text-xs text-zinc-400">
                    {item.lastUsedAt ?? "—"}
                  </td>
                  <td
                    className="max-w-xs truncate px-4 py-3 font-mono text-xs text-zinc-400"
                    title={item.installLocation ?? undefined}
                  >
                    {item.installLocation ?? "—"}
                  </td>
                  <td className="px-4 py-3">
                    <Badge tone="emerald">{formatSourceLabel(item.source)}</Badge>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </Card>
    </div>
  );
}
