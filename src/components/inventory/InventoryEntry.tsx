import { memo } from "react";
import { Check, Copy, FolderOpen, Trash2, Zap } from "lucide-react";
import type { InstalledItem } from "../../types/inventory";
import { isItemObsolete } from "../../utils/inventoryFilter";
import { daysSinceIsoDate } from "../../utils/storageAnalytics";
import { formatItemSize, formatSizeSourceLabel, formatSourceLabel } from "../../utils/format";
import { Card } from "../ui/Card";
import { Badge } from "../ui/Badge";
import { ItemIcon } from "./ItemIcon";
import { handleNavEntryKeyDown } from "../../utils/shortcuts";
import { ItemTagBadges } from "./ItemTagBadges";

/** Actions d'une ligne. L'objet doit être stable d'un rendu à l'autre (lignes en `memo`). */
export interface InventoryItemActions {
  onSelect: (item: InstalledItem) => void;
  onOpenFolder: (item: InstalledItem) => void;
  onCopyPath: (item: InstalledItem) => void;
  onUninstall: (item: InstalledItem) => void;
  onToggleChecked?: (item: InstalledItem) => void;
}

const NAV_FOCUS_CLASS =
  "focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-indigo-500";

interface InventoryEntryProps {
  item: InstalledItem;
  selected: boolean;
  copied: boolean;
  batchEnabled?: boolean;
  checked?: boolean;
  canUninstall?: boolean;
  actions: InventoryItemActions;
}

interface QuickActionsProps {
  item: InstalledItem;
  copied: boolean;
  buttonClass: string;
  actions: InventoryItemActions;
}

function QuickActions({ item, copied, buttonClass, actions }: QuickActionsProps) {
  const baseClass = `rounded-md ${buttonClass} text-zinc-400 transition-colors cursor-pointer`;
  return (
    <>
      {item.installLocation ? (
        <>
          <button
            type="button"
            title="Ouvrir le dossier d'installation"
            aria-label={`Ouvrir le dossier de ${item.name}`}
            onClick={() => actions.onOpenFolder(item)}
            className={`${baseClass} hover:bg-surface-700 hover:text-white`}
          >
            <FolderOpen className="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            title="Copier le chemin d'installation"
            aria-label={`Copier le chemin de ${item.name}`}
            onClick={() => actions.onCopyPath(item)}
            className={`${baseClass} hover:bg-surface-700 hover:text-white`}
          >
            {copied ? (
              <Check className="h-3.5 w-3.5 text-emerald-400" />
            ) : (
              <Copy className="h-3.5 w-3.5" />
            )}
          </button>
        </>
      ) : null}
      {item.uninstallString ? (
        <button
          type="button"
          title="Désinstaller (avec confirmation)"
          aria-label={`Désinstaller ${item.name}`}
          onClick={() => actions.onUninstall(item)}
          className={`${baseClass} hover:bg-rose-500/20 hover:text-rose-300`}
        >
          <Trash2 className="h-3.5 w-3.5" />
        </button>
      ) : null}
    </>
  );
}

interface InventoryTableRowProps extends InventoryEntryProps {
  index: number;
  rowRef?: (element: HTMLElement | null) => void;
}

export const InventoryTableRow = memo(function InventoryTableRow({
  item,
  selected,
  copied,
  batchEnabled = false,
  checked = false,
  canUninstall = false,
  actions,
  index,
  rowRef,
}: InventoryTableRowProps) {
  const isGame = item.kind === "game";
  return (
    <tr
      ref={rowRef}
      data-index={index}
      data-nav-index={index}
      aria-rowindex={index + 2}
      tabIndex={0}
      onClick={() => actions.onSelect(item)}
      onKeyDown={(event) => handleNavEntryKeyDown(event, index, 1, () => actions.onSelect(item))}
      className={`cursor-pointer transition-colors ${NAV_FOCUS_CLASS} ${
        selected || checked
          ? "bg-indigo-500/15"
          : "hover:bg-surface-850/90"
      }`}
    >
      {batchEnabled ? (
        <td
          className="px-3 py-3 text-center"
          onClick={(e) => e.stopPropagation()}
        >
          <input
            type="checkbox"
            checked={checked}
            disabled={!canUninstall}
            aria-label={`Sélectionner ${item.name} pour désinstallation`}
            title={
              canUninstall
                ? `Sélectionner ${item.name}`
                : "Aucun désinstalleur détecté pour cet élément"
            }
            onChange={() => actions.onToggleChecked?.(item)}
            className="h-4 w-4 rounded border-zinc-700 bg-surface-900 text-indigo-500 accent-indigo-500 disabled:opacity-30 cursor-pointer disabled:cursor-not-allowed"
          />
        </td>
      ) : null}
      <td className="px-3 py-3">
        <div className="flex items-center gap-3 min-w-0">
          <ItemIcon item={item} size="md" />
          <div className="min-w-0">
            <div className="flex min-w-0 items-center gap-2">
              <span className="truncate font-medium text-zinc-100" title={item.name}>
                {item.name}
              </span>
              {item.isNewSinceLastScan ? (
                <Badge tone="sky" className="shrink-0">
                  Nouveau
                </Badge>
              ) : null}
              <ItemTagBadges itemId={item.id} />
            </div>
            <div className="flex min-w-0 items-center gap-2 text-xs text-zinc-500">
              <span className="truncate">{item.publisher ?? item.installLocation ?? "—"}</span>
              {item.startupImpact === "active" ? (
                <span
                  className="inline-flex shrink-0 items-center gap-1 text-amber-300"
                  title="Actif au démarrage"
                >
                  <Zap className="h-3 w-3" />
                  Démarrage
                </span>
              ) : null}
            </div>
          </div>
        </div>
      </td>
      <td
        className="truncate px-3 py-3 font-mono text-xs text-zinc-400"
        title={item.version ?? undefined}
      >
        {item.version ?? "—"}
      </td>
      <td
        className="px-3 py-3 tabular-nums text-zinc-200"
        title={formatSizeSourceLabel(item.sizeSource)}
      >
        <div className="font-medium">{formatItemSize(item)}</div>
        <div className="truncate text-[11px] text-zinc-500">
          {formatSizeSourceLabel(item.sizeSource)}
        </div>
      </td>
      <td className="px-3 py-3">
        {item.drive ? (
          <Badge tone="sky">{item.drive}</Badge>
        ) : (
          <span className="text-xs text-zinc-600">—</span>
        )}
      </td>
      <td className="px-3 py-3 font-mono text-xs">
        {item.installDate ? (
          <span
            className={
              isItemObsolete(item) ? "text-amber-300" : "text-zinc-400"
            }
            title={
              isItemObsolete(item)
                ? "Non mis à jour depuis plus de 2 ans"
                : undefined
            }
          >
            {item.installDate}
          </span>
        ) : (
          <span className="text-zinc-600">—</span>
        )}
      </td>
      <td className="px-3 py-3 font-mono text-xs">
        {(() => {
          if (!item.lastUsedAt) {
            return <span className="text-zinc-600">—</span>;
          }
          const days = daysSinceIsoDate(item.lastUsedAt, Date.now());
          if (days !== null && days >= 90) {
            return (
              <span
                className="text-amber-300"
                title={`Inactif depuis ${days} jours`}
              >
                {item.lastUsedAt}
              </span>
            );
          }
          return (
            <span
              className="text-emerald-300"
              title={days !== null ? `Utilisé il y a ${days} j` : undefined}
            >
              {item.lastUsedAt}
            </span>
          );
        })()}
      </td>
      <td className="px-3 py-3">
        <Badge tone={isGame ? "emerald" : "neutral"} className="max-w-full whitespace-nowrap">
          {formatSourceLabel(item.source)}
        </Badge>
      </td>
      <td
        className="px-3 py-3 text-right"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="inline-flex items-center justify-end gap-1">
          <QuickActions item={item} copied={copied} buttonClass="p-1.5" actions={actions} />
        </div>
      </td>
    </tr>
  );
});

interface InventoryGridCardProps extends InventoryEntryProps {
  index: number;
  columns: number;
}

export const InventoryGridCard = memo(function InventoryGridCard({
  item,
  selected,
  copied,
  batchEnabled = false,
  checked = false,
  canUninstall = false,
  actions,
  index,
  columns,
}: InventoryGridCardProps) {
  const isGame = item.kind === "game";
  return (
    <Card
      interactive
      data-nav-index={index}
      tabIndex={0}
      onClick={() => actions.onSelect(item)}
      onKeyDown={(event) =>
        handleNavEntryKeyDown(event, index, columns, () => actions.onSelect(item))
      }
      className={`cursor-pointer p-4 space-y-3 ${NAV_FOCUS_CLASS} ${
        selected || checked ? "border-indigo-500/60 bg-indigo-500/10" : ""
      }`}
    >
      <div className="flex items-start justify-between gap-2">
        <div className="flex items-center gap-2.5 min-w-0">
          {batchEnabled ? (
            <div onClick={(e) => e.stopPropagation()} className="shrink-0">
              <input
                type="checkbox"
                checked={checked}
                disabled={!canUninstall}
                aria-label={`Sélectionner ${item.name} pour désinstallation`}
                onChange={() => actions.onToggleChecked?.(item)}
                className="h-4 w-4 rounded border-zinc-700 bg-surface-900 text-indigo-500 accent-indigo-500 disabled:opacity-30 cursor-pointer disabled:cursor-not-allowed"
              />
            </div>
          ) : null}
          <ItemIcon item={item} size="md" />
          <div className="min-w-0">
            <h3 className="truncate text-sm font-semibold text-zinc-100" title={item.name}>
              {item.name}
            </h3>
            <p className="truncate text-xs text-zinc-500">
              {item.publisher ?? "Éditeur inconnu"}
            </p>
            <div className="mt-1 flex min-w-0 gap-1 empty:hidden">
              <ItemTagBadges itemId={item.id} />
            </div>
          </div>
        </div>
        <div className="flex items-center gap-1.5 shrink-0">
          {item.isNewSinceLastScan ? (
            <Badge tone="sky" className="shrink-0">
              Nouveau
            </Badge>
          ) : null}
          {item.startupImpact === "active" ? (
            <Badge tone="amber" className="gap-1">
              <Zap className="h-3 w-3" />
              Démarrage
            </Badge>
          ) : null}
          <Badge tone={isGame ? "emerald" : "neutral"}>
            {formatSourceLabel(item.source)}
          </Badge>
        </div>
      </div>

      <div className="flex items-center justify-between border-t border-zinc-800/70 pt-2.5 text-xs">
        <div>
          <span className="font-semibold text-zinc-100 tabular-nums">
            {formatItemSize(item)}
          </span>
          <span className="ml-1.5 text-zinc-500">
            ({formatSizeSourceLabel(item.sizeSource)})
          </span>
        </div>
        <div className="flex items-center gap-1.5">
          {item.drive ? <Badge tone="sky">{item.drive}</Badge> : null}
          {item.version ? (
            <span className="font-mono text-zinc-500">v{item.version}</span>
          ) : null}
        </div>
      </div>

      <div className="flex items-center justify-between gap-2">
        <p
          className="truncate font-mono text-[11px] text-zinc-500 min-w-0"
          title={item.installLocation ?? undefined}
        >
          {item.installLocation ?? "Emplacement non renseigné"}
        </p>
        <div
          className="inline-flex items-center gap-1 shrink-0"
          onClick={(e) => e.stopPropagation()}
        >
          <QuickActions item={item} copied={copied} buttonClass="p-1" actions={actions} />
        </div>
      </div>
    </Card>
  );
});
