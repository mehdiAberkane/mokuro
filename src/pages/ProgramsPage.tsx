import { Package } from "lucide-react";
import type { InstalledItem } from "../types/inventory";
import { EmptyState } from "../components/ui/EmptyState";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { formatBytes, formatSizeSourceLabel, formatSourceLabel } from "../utils/format";

interface ProgramsPageProps {
  items: InstalledItem[];
  searchQuery: string;
}

export function ProgramsPage({ items, searchQuery }: ProgramsPageProps) {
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
          icon={Package}
          title={
            searchQuery
              ? `Aucun logiciel correspondant à « ${searchQuery} »`
              : "Aucun logiciel détecté pour le moment"
          }
          description="Cliquez sur « Rafraîchir » dans la barre supérieure pour analyser les programmes installés sur votre PC."
        />
      </div>
    );
  }

  return (
    <div className="mx-auto max-w-6xl space-y-4">
      <div className="flex items-center justify-between text-xs text-zinc-400">
        <span>
          <strong className="text-zinc-200">{filtered.length}</strong> logiciel(s) affiché(s)
        </span>
      </div>

      <Card className="overflow-hidden">
        <div className="overflow-x-auto">
          <table className="w-full text-left text-sm">
            <thead className="border-b border-zinc-800/80 bg-surface-950/60 text-xs uppercase tracking-wider text-zinc-500">
              <tr>
                <th className="px-4 py-3 font-medium">Nom</th>
                <th className="px-4 py-3 font-medium">Version</th>
                <th className="px-4 py-3 font-medium">Taille</th>
                <th className="px-4 py-3 font-medium">Emplacement</th>
                <th className="px-4 py-3 font-medium">Source</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-zinc-800/60">
              {filtered.map((item) => (
                <tr key={item.id} className="transition-colors hover:bg-surface-850/80">
                  <td className="px-4 py-3">
                    <div className="font-medium text-zinc-100">{item.name}</div>
                    {item.publisher ? (
                      <div className="text-xs text-zinc-500">{item.publisher}</div>
                    ) : null}
                  </td>
                  <td className="px-4 py-3 font-mono text-xs text-zinc-400">
                    {item.version ?? "—"}
                  </td>
                  <td
                    className="px-4 py-3 tabular-nums text-zinc-300"
                    title={formatSizeSourceLabel(item.sizeSource)}
                  >
                    <div>{formatBytes(item.sizeBytes)}</div>
                    <div className="text-[11px] text-zinc-500">
                      {formatSizeSourceLabel(item.sizeSource)}
                    </div>
                  </td>
                  <td
                    className="max-w-xs truncate px-4 py-3 font-mono text-xs text-zinc-400"
                    title={item.installLocation ?? undefined}
                  >
                    {item.installLocation ?? "—"}
                  </td>
                  <td className="px-4 py-3">
                    <Badge tone="neutral">{formatSourceLabel(item.source)}</Badge>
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
