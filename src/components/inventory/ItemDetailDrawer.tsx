import { useEffect, useState } from "react";
import {
  Calendar,
  Check,
  Clock,
  Copy,
  FolderOpen,
  Gamepad2,
  HardDrive,
  Info,
  Package,
  Tag,
  Terminal,
  X,
} from "lucide-react";
import type { InstalledItem } from "../../types/inventory";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import {
  formatBytes,
  formatSizeSourceLabel,
  formatSourceLabel,
} from "../../utils/format";

interface ItemDetailDrawerProps {
  item: InstalledItem | null;
  onClose: () => void;
}

export function ItemDetailDrawer({ item, onClose }: ItemDetailDrawerProps) {
  const [copiedField, setCopiedField] = useState<string | null>(null);

  useEffect(() => {
    if (!item) return;
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        onClose();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [item, onClose]);

  if (!item) return null;

  const isGame = item.kind === "game";

  const copyValue = async (field: string, value: string) => {
    try {
      await navigator.clipboard.writeText(value);
      setCopiedField(field);
      window.setTimeout(() => {
        setCopiedField((prev) => (prev === field ? null : prev));
      }, 1800);
    } catch {
      // Clipboard indisponible
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex justify-end bg-black/55 backdrop-blur-xs"
      onClick={onClose}
      role="dialog"
      aria-modal="true"
      aria-label={`Détails de ${item.name}`}
    >
      <aside
        className="flex h-full w-full max-w-lg flex-col border-l border-zinc-800 bg-surface-900 shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div className="flex items-start justify-between gap-4 border-b border-zinc-800/80 p-6">
          <div className="flex items-start gap-3.5 min-w-0">
            <div
              className={`flex h-12 w-12 shrink-0 items-center justify-center rounded-xl border ${
                isGame
                  ? "border-emerald-500/30 bg-emerald-500/15 text-emerald-400"
                  : "border-indigo-500/30 bg-indigo-500/15 text-indigo-400"
              }`}
            >
              {isGame ? <Gamepad2 className="h-6 w-6" /> : <Package className="h-6 w-6" />}
            </div>
            <div className="min-w-0">
              <h2 className="truncate text-lg font-semibold text-white" title={item.name}>
                {item.name}
              </h2>
              <p className="mt-0.5 truncate text-sm text-zinc-400">
                {item.publisher ?? "Éditeur inconnu"}
              </p>
              <div className="mt-2.5 flex flex-wrap gap-1.5">
                <Badge tone={isGame ? "emerald" : "indigo"}>
                  {isGame ? "Jeu vidéo" : "Logiciel"}
                </Badge>
                <Badge tone="neutral">{formatSourceLabel(item.source)}</Badge>
                {item.version ? <Badge tone="sky">v{item.version}</Badge> : null}
              </div>
            </div>
          </div>

          <button
            type="button"
            onClick={onClose}
            aria-label="Fermer la fiche détaillée"
            className="rounded-lg p-1.5 text-zinc-400 transition-colors hover:bg-surface-800 hover:text-white cursor-pointer"
          >
            <X className="h-5 w-5" />
          </button>
        </div>

        {/* Body */}
        <div className="flex-1 space-y-5 overflow-y-auto p-6">
          {/* Storage & Size */}
          <section className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-4 space-y-3">
            <div className="flex items-center justify-between">
              <span className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-zinc-400">
                <HardDrive className="h-3.5 w-3.5 text-sky-400" />
                Stockage &amp; emplacement
              </span>
              {item.drive ? <Badge tone="sky">Disque {item.drive}</Badge> : null}
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div className="rounded-lg border border-zinc-800/70 bg-surface-900/70 p-3">
                <p className="text-xs text-zinc-500">Taille sur disque</p>
                <p className="mt-1 text-base font-semibold text-white tabular-nums">
                  {formatBytes(item.sizeBytes)}
                </p>
              </div>
              <div className="rounded-lg border border-zinc-800/70 bg-surface-900/70 p-3">
                <p className="text-xs text-zinc-500">Précision</p>
                <p className="mt-1 text-sm font-medium text-zinc-200">
                  {formatSizeSourceLabel(item.sizeSource)}
                </p>
              </div>
            </div>

            <div className="space-y-1.5">
              <div className="flex items-center justify-between">
                <span className="flex items-center gap-1.5 text-xs text-zinc-500">
                  <FolderOpen className="h-3.5 w-3.5" />
                  Dossier d&apos;installation
                </span>
                {item.installLocation ? (
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => void copyValue("location", item.installLocation!)}
                    className="h-6 px-2 text-xs"
                  >
                    {copiedField === "location" ? (
                      <>
                        <Check className="h-3 w-3 text-emerald-400" />
                        <span className="text-emerald-300">Copié</span>
                      </>
                    ) : (
                      <>
                        <Copy className="h-3 w-3" />
                        <span>Copier</span>
                      </>
                    )}
                  </Button>
                ) : null}
              </div>
              <p className="break-all rounded-lg border border-zinc-800/70 bg-surface-900/80 px-3 py-2 font-mono text-xs text-zinc-300">
                {item.installLocation ?? "Emplacement non renseigné"}
              </p>
            </div>
          </section>

          {/* Dates & Activity */}
          <section className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-4 space-y-3">
            <span className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-zinc-400">
              <Clock className="h-3.5 w-3.5 text-amber-400" />
              Dates &amp; utilisation
            </span>

            <div className="grid grid-cols-2 gap-3">
              <div className="rounded-lg border border-zinc-800/70 bg-surface-900/70 p-3">
                <p className="flex items-center gap-1.5 text-xs text-zinc-500">
                  <Calendar className="h-3.5 w-3.5" />
                  Installé / mis à jour
                </p>
                <p className="mt-1 font-mono text-sm text-zinc-200">
                  {item.installDate ?? "Non renseignée"}
                </p>
              </div>
              <div className="rounded-lg border border-zinc-800/70 bg-surface-900/70 p-3">
                <p className="flex items-center gap-1.5 text-xs text-zinc-500">
                  <Clock className="h-3.5 w-3.5" />
                  Dernière utilisation
                </p>
                <p className="mt-1 font-mono text-sm text-zinc-200">
                  {item.lastUsedAt ?? "Non détectée"}
                </p>
              </div>
            </div>
          </section>

          {/* Technical metadata */}
          <section className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-4 space-y-3">
            <span className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-zinc-400">
              <Info className="h-3.5 w-3.5 text-indigo-400" />
              Métadonnées techniques
            </span>

            <dl className="space-y-2.5 text-xs">
              <div className="flex items-center justify-between gap-3">
                <dt className="text-zinc-500">Identifiant Mokuro</dt>
                <dd className="truncate font-mono text-zinc-300" title={item.id}>
                  {item.id}
                </dd>
              </div>

              {item.steamAppId ? (
                <div className="flex items-center justify-between gap-3">
                  <dt className="flex items-center gap-1.5 text-zinc-500">
                    <Tag className="h-3.5 w-3.5" />
                    Steam AppID
                  </dt>
                  <dd className="font-mono text-emerald-300">{item.steamAppId}</dd>
                </div>
              ) : null}

              {item.uninstallString ? (
                <div className="space-y-1.5 pt-1">
                  <div className="flex items-center justify-between">
                    <dt className="flex items-center gap-1.5 text-zinc-500">
                      <Terminal className="h-3.5 w-3.5" />
                      Commande de désinstallation
                    </dt>
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => void copyValue("uninstall", item.uninstallString!)}
                      className="h-6 px-2 text-xs"
                    >
                      {copiedField === "uninstall" ? (
                        <>
                          <Check className="h-3 w-3 text-emerald-400" />
                          <span className="text-emerald-300">Copié</span>
                        </>
                      ) : (
                        <>
                          <Copy className="h-3 w-3" />
                          <span>Copier</span>
                        </>
                      )}
                    </Button>
                  </div>
                  <dd className="break-all rounded-lg border border-zinc-800/70 bg-surface-900/80 px-3 py-2 font-mono text-[11px] text-zinc-400">
                    {item.uninstallString}
                  </dd>
                </div>
              ) : null}
            </dl>
          </section>
        </div>

        {/* Footer */}
        <div className="flex items-center justify-between border-t border-zinc-800/80 px-6 py-4">
          <span className="text-xs text-zinc-500">Échap pour fermer</span>
          <Button variant="secondary" size="sm" onClick={onClose}>
            Fermer
          </Button>
        </div>
      </aside>
    </div>
  );
}
