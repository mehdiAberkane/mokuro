import { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  Calendar,
  Check,
  ClipboardList,
  Clock,
  Copy,
  ExternalLink,
  FolderOpen,
  HardDrive,
  Info,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  ShieldQuestion,
  Tag,
  Terminal,
  Trash2,
  X,
  Zap,
} from "lucide-react";
import type {
  AuthenticodeInfo,
  InstalledItem,
  ItemFootprint,
  ItemSizeUpdate,
  UninstallMethod,
  UninstallPlan,
} from "../../types/inventory";
import { ItemNotesSection } from "./ItemNotesSection";
import { ArchiveSavesButton, GameSavesSection } from "./GameSavesSection";
import {
  executeItemUninstall,
  getItemFootprint,
  inspectItemUninstall,
  measureItemSizeFull,
  openItemLocation,
  cancelItemSignature,
  verifyItemSignature,
} from "../../services/inventoryService";
import { isItemObsolete, itemVersionDate } from "../../utils/inventoryFilter";
import { forgetItemDetail, loadItemDetail, storeItemDetail } from "../../utils/itemDetailCache";
import { isMacPlatform } from "../../utils/platform";
import { isWeakMacSignature } from "../../utils/macSignature";
import { anonymizePathText } from "../../utils/privacy";
import { formatItemSummary } from "../../utils/itemClipboard";
import { appendUninstallJournalEntry } from "../../utils/uninstallJournal";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { ItemIcon } from "./ItemIcon";
import { MacSignatureBadge, MacSignatureDetails } from "./MacSignature";
import {
  formatBytes,
  formatItemSize,
  formatSizeSourceLabel,
  formatSourceLabel,
} from "../../utils/format";

interface ItemDetailDrawerProps {
  item: InstalledItem | null;
  /** Identifiant du scan affiché : empreinte et signature sont gardées tant qu'il ne change pas. */
  scanId?: number | null;
  privacyMode?: boolean;
  autoInspectUninstall?: boolean;
  onRefreshInventory?: () => void;
  isScanning?: boolean;
  onUninstallStarted?: (item: InstalledItem) => void;
  onUninstallCompleted?: (item: InstalledItem) => void;
  onUninstallFailed?: (item: InstalledItem) => void;
  onItemSizeUpdated?: (update: ItemSizeUpdate) => void;
  onClose: () => void;
}

/** Méthodes menées par le système lui-même, sans désinstalleur d'éditeur à présenter. */
const DIRECT_UNINSTALL: Partial<
  Record<UninstallMethod, { method: string; target: string; publisher?: string; success: string }>
> = {
  appx: {
    method: "Microsoft Store (Windows PackageManager)",
    target: "Paquet Windows (PackageFullName)",
    publisher: "Windows AppX (API native Microsoft)",
    success: "Application Microsoft Store désinstallée. La liste s'actualise automatiquement.",
  },
  trash: {
    method: "Mise à la Corbeille (restaurable depuis le Finder)",
    target: "Application",
    success:
      "Application mise à la Corbeille. Ses données restent dans la Bibliothèque : voyez la page Résidus.",
  },
  brew: {
    method: "Homebrew (brew uninstall --cask)",
    target: "Paquet Homebrew",
    success: "Application désinstallée par Homebrew. La liste s'actualise automatiquement.",
  },
};

const STARTUP_SOURCE_LABELS: Record<string, string> = {
  registry_run_hkcu: "Registre Run (Utilisateur)",
  registry_run_hklm: "Registre Run (Machine)",
  startup_folder: "Dossier Démarrage",
  launch_agent_user: "Agent (Utilisateur)",
  launch_agent: "Agent (tous les comptes)",
  launch_daemon: "Démon système",
};

/** Un agent à la demande ou commun à l'éditeur ne rend pas l'application « active au démarrage ». */
function startupStateLabel(item: InstalledItem): string {
  if (item.startupImpact === "active") return "Actif";
  if (item.startupImpact === "disabled") return "Désactivé";
  return "Pas à l'ouverture de session";
}

export function ItemDetailDrawer({
  item,
  scanId = null,
  privacyMode = false,
  autoInspectUninstall = false,
  onRefreshInventory,
  isScanning = false,
  onUninstallStarted,
  onUninstallCompleted,
  onUninstallFailed,
  onItemSizeUpdated,
  onClose,
}: ItemDetailDrawerProps) {
  const [copiedField, setCopiedField] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [actionSuccess, setActionSuccess] = useState<string | null>(null);
  // Le plan est rangé avec l'élément inspecté : une réponse arrivée après un changement
  // d'élément n'est jamais affichée ni exécutée sur un autre élément (MOK-27).
  const [inspected, setInspected] = useState<{ itemId: string; plan: UninstallPlan } | null>(null);
  const uninstallPlan = inspected && inspected.itemId === item?.id ? inspected.plan : null;
  const [actionBusy, setActionBusy] = useState(false);
  const [footprint, setFootprint] = useState<ItemFootprint | null>(null);
  const [footprintLoading, setFootprintLoading] = useState(false);
  const [signature, setSignature] = useState<AuthenticodeInfo | null>(null);
  const [signatureLoading, setSignatureLoading] = useState(false);
  const [onlineCheckBusy, setOnlineCheckBusy] = useState(false);

  // Vérification en ligne demandée explicitement : Windows peut télécharger les listes de révocation,
  // macOS demander à Apple si l'application est notarisée.
  const checkSignatureOnline = async (targetItemId: string) => {
    setOnlineCheckBusy(true);
    try {
      const fresh = await verifyItemSignature(targetItemId, true);
      setSignature((current) => (current?.itemId === targetItemId ? fresh : current));
      storeItemDetail("signature", scanId, targetItemId, fresh);
    } catch {
      // Hors contexte Tauri ou indisponible
    } finally {
      setOnlineCheckBusy(false);
    }
  };
  // Mesure complète en cours / dernière erreur, rattachées à l'élément concerné : changer
  // d'élément pendant la mesure ne mélange pas les résultats (la mise à jour se fait par id).
  const [fullMeasureItemId, setFullMeasureItemId] = useState<string | null>(null);
  const [fullMeasureError, setFullMeasureError] = useState<{
    itemId: string;
    message: string;
  } | null>(null);

  const runFullMeasure = useCallback(
    async (targetItemId: string) => {
      setFullMeasureItemId(targetItemId);
      setFullMeasureError(null);
      try {
        const update = await measureItemSizeFull(targetItemId);
        onItemSizeUpdated?.(update);
      } catch (err) {
        setFullMeasureError({
          itemId: targetItemId,
          message: err instanceof Error ? err.message : String(err),
        });
      } finally {
        setFullMeasureItemId((current) => (current === targetItemId ? null : current));
      }
    },
    [onItemSizeUpdated],
  );

  const itemId = item?.id ?? null;
  const hasUninstallString = Boolean(item?.uninstallString);

  const runInspectUninstall = useCallback(async (targetItemId: string) => {
    setActionBusy(true);
    setActionError(null);
    setActionSuccess(null);
    try {
      const plan = await inspectItemUninstall(targetItemId);
      setInspected({ itemId: targetItemId, plan });
    } catch (err) {
      setInspected(null);
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setActionBusy(false);
    }
  }, []);

  useEffect(() => {
    setActionError(null);
    setActionSuccess(null);
    setInspected(null);
    setActionBusy(false);

    if (itemId && autoInspectUninstall && hasUninstallString) {
      void runInspectUninstall(itemId);
    }
  }, [itemId, autoInspectUninstall, hasUninstallString, runInspectUninstall]);

  useEffect(() => {
    let active = true;
    let signaturePending = false;
    setFootprint(null);
    setSignature(null);

    if (itemId) {
      setFootprintLoading(true);
      loadItemDetail("footprint", scanId, itemId, getItemFootprint)
        .then((fp) => {
          if (active) setFootprint(fp);
        })
        .catch(() => {
          // Hors contexte Tauri ou indisponible
        })
        .finally(() => {
          if (active) setFootprintLoading(false);
        });

      setSignatureLoading(true);
      signaturePending = true;
      loadItemDetail("signature", scanId, itemId, verifyItemSignature)
        .then((sig) => {
          if (active) setSignature(sig);
        })
        .catch(() => {
          // Hors contexte Tauri ou indisponible
        })
        .finally(() => {
          signaturePending = false;
          if (active) setSignatureLoading(false);
        });
    } else {
      setFootprintLoading(false);
      setSignatureLoading(false);
    }

    return () => {
      active = false;
      // Une grosse application Mac prend jusqu'à plusieurs minutes : inutile de continuer.
      if (signaturePending && itemId && isMacPlatform()) {
        forgetItemDetail("signature", itemId);
        void cancelItemSignature(itemId).catch(() => {});
      }
    };
  }, [itemId, scanId]);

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
  const startupEntries = item.startupEntries ?? [];
  const showMacStartupLimit = isMacPlatform() && !isGame && item.source !== "homebrew_formula";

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

  const handleOpenFolder = async () => {
    setActionBusy(true);
    setActionError(null);
    setActionSuccess(null);
    try {
      await openItemLocation(item.id);
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setActionBusy(false);
    }
  };

  const handleInspectUninstall = async () => {
    await runInspectUninstall(item.id);
  };

  const handleConfirmUninstall = async () => {
    if (!uninstallPlan) return;
    const isDirect = Boolean(DIRECT_UNINSTALL[uninstallPlan.method]);
    const commandLabel = [uninstallPlan.executable, ...uninstallPlan.args].join(" ").trim();
    setActionBusy(true);
    setActionError(null);
    // Déclaré AVANT l'appel IPC : les méthodes directes (AppX, Corbeille, Homebrew) émettent
    // `inventory:uninstall-finished` avant que `executeItemUninstall` ne rende la main (MOK-88).
    onUninstallStarted?.(item);
    try {
      await executeItemUninstall(item.id, uninstallPlan.token);
      setInspected(null);
      if (isDirect) {
        onUninstallCompleted?.(item);
      }
      appendUninstallJournalEntry({
        itemId: item.id,
        itemName: item.name,
        publisher: item.publisher,
        source: item.source,
        command: commandLabel,
        status: "done",
        estimatedFreedBytes: item.sizeBytes ?? 0,
        error: null,
        origin: "single",
      });
      setActionSuccess(
        DIRECT_UNINSTALL[uninstallPlan.method]?.success ??
          "Désinstalleur lancé. La liste s'actualisera automatiquement à la fin de l'opération (ou cliquez sur « Actualiser »).",
      );
    } catch (err) {
      const errorMsg = err instanceof Error ? err.message : String(err);
      onUninstallFailed?.(item);
      appendUninstallJournalEntry({
        itemId: item.id,
        itemName: item.name,
        publisher: item.publisher,
        source: item.source,
        command: commandLabel,
        status: "failed",
        estimatedFreedBytes: 0,
        error: errorMsg,
        origin: "single",
      });
      setActionError(errorMsg);
    } finally {
      setActionBusy(false);
    }
  };

  const uninstallUnavailableReason = (): string => {
    switch (item.source) {
      case "ms_store":
        return "Application système ou protégée par Windows : désinstallation non proposée ici.";
      case "portable":
        return "Logiciel portable sans désinstalleur Windows : ouvrez le dossier pour le supprimer manuellement.";
      case "scoop":
      case "chocolatey":
      case "cargo":
        return "Outil installé via un gestionnaire CLI sans désinstalleur Windows standard.";
      case "launcher":
        return "Jeu géré par son launcher : désinstallez-le depuis celui-ci.";
      default:
        return "Aucun désinstalleur pris en charge détecté pour cet élément.";
    }
  };

  const direct = uninstallPlan ? DIRECT_UNINSTALL[uninstallPlan.method] : undefined;
  const displayText = (value: string) => (privacyMode ? anonymizePathText(value) : value);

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
            <ItemIcon item={item} size="lg" />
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
                {item.startupImpact === "active" ? (
                  <Badge tone="amber" className="gap-1">
                    <Zap className="h-3 w-3" />
                    Actif au démarrage
                  </Badge>
                ) : item.startupImpact === "disabled" ? (
                  <Badge tone="neutral">Démarrage désactivé</Badge>
                ) : null}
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
          {/* Quick secure actions */}
          <div className="flex flex-wrap items-center gap-2.5">
            {item.installLocation ? (
              <Button
                variant="secondary"
                size="sm"
                disabled={actionBusy}
                onClick={() => void handleOpenFolder()}
              >
                <ExternalLink className="h-3.5 w-3.5" />
                <span>Ouvrir le dossier</span>
              </Button>
            ) : null}

            <Button
              variant="secondary"
              size="sm"
              onClick={() => void copyValue("summary", formatItemSummary(item, privacyMode))}
            >
              {copiedField === "summary" ? (
                <>
                  <Check className="h-3.5 w-3.5 text-emerald-400" />
                  <span className="text-emerald-300">Fiche copiée</span>
                </>
              ) : (
                <>
                  <ClipboardList className="h-3.5 w-3.5" />
                  <span>Copier les infos</span>
                </>
              )}
            </Button>

            {item.uninstallString ? (
              <Button
                variant="danger"
                size="sm"
                disabled={actionBusy}
                onClick={() => void handleInspectUninstall()}
              >
                <Trash2 className="h-3.5 w-3.5" />
                <span>Désinstaller…</span>
              </Button>
            ) : null}
          </div>

          {!item.uninstallString ? (
            <p className="flex items-start gap-2 rounded-xl border border-zinc-800/80 bg-surface-950/60 px-3.5 py-2.5 text-xs text-zinc-400">
              <Info className="mt-0.5 h-3.5 w-3.5 shrink-0 text-zinc-500" />
              <span>{uninstallUnavailableReason()}</span>
            </p>
          ) : null}

          {actionError ? (
            <div className="flex items-start gap-2 rounded-xl border border-rose-500/35 bg-rose-500/10 px-4 py-3 text-xs text-rose-200">
              <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-rose-400" />
              <p className="break-words">{displayText(actionError)}</p>
            </div>
          ) : null}

          {actionSuccess ? (
            <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-4 py-3 text-xs text-emerald-200">
              <div className="flex items-start gap-2 min-w-0 flex-1">
                <Check className="mt-0.5 h-4 w-4 shrink-0 text-emerald-400" />
                <p>{actionSuccess}</p>
              </div>
              {onRefreshInventory ? (
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={isScanning}
                  onClick={onRefreshInventory}
                >
                  <RefreshCw className="h-3 w-3" />
                  <span>Actualiser</span>
                </Button>
              ) : null}
            </div>
          ) : null}

          {/* Explicit zero-trust uninstall confirmation showing executable & args separately */}
          {uninstallPlan ? (
            <section className="rounded-xl border border-amber-500/40 bg-amber-500/10 p-4 space-y-3">
              <div className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-amber-200">
                <AlertTriangle className="h-4 w-4 text-amber-400" />
                <span>Confirmation de désinstallation (vérifiée)</span>
              </div>

              {item.kind === "game" ? (
                <div className="space-y-2 rounded-lg border border-emerald-500/30 bg-emerald-500/8 p-3 text-xs text-emerald-100">
                  <p>
                    Les sauvegardes d&apos;un jeu restent souvent après sa désinstallation, mais pas
                    toujours. Faites-en une copie avant de continuer.
                  </p>
                  <ArchiveSavesButton
                    itemId={item.id}
                    itemName={item.name}
                    displayText={displayText}
                    label="Archiver les sauvegardes d'abord"
                  />
                </div>
              ) : null}

              <div className="space-y-2 text-xs">
                <div>
                  <p className="text-amber-200/75">
                    {direct
                      ? "Méthode de désinstallation"
                      : "Binaire exécuté"}
                  </p>
                  <p className="mt-0.5 break-all rounded-lg border border-zinc-800/80 bg-surface-950/80 px-2.5 py-1.5 font-mono text-zinc-100">
                    {direct
                      ? direct.method
                      : displayText(uninstallPlan.executable)}
                  </p>
                </div>

                <div>
                  <p className="text-amber-200/75">
                    {direct
                      ? direct.target
                      : `Arguments (${uninstallPlan.args.length})`}
                  </p>
                  {uninstallPlan.args.length === 0 ? (
                    <p className="mt-0.5 text-zinc-400 italic">Aucun argument</p>
                  ) : (
                    <div className="mt-1 flex flex-wrap gap-1.5">
                      {(direct ? uninstallPlan.args.slice(-1) : uninstallPlan.args).map((arg, idx) => (
                        <code
                          key={`${arg}-${idx}`}
                          className="break-all rounded-md border border-zinc-700/80 bg-surface-950/80 px-2 py-1 font-mono text-[11px] text-zinc-200"
                        >
                          {displayText(arg)}
                        </code>
                      ))}
                    </div>
                  )}
                </div>

                {direct && !direct.publisher ? null : (
                <div>
                  <p className="text-amber-200/75">Éditeur du désinstalleur</p>
                  <p className="mt-0.5 text-zinc-200">
                    {direct
                      ? direct.publisher
                      : uninstallPlan.signatureStatus === null
                        ? "Windows Installer (programme de Windows)"
                        : uninstallPlan.signatureStatus === "valid"
                          ? `Signé par ${uninstallPlan.signer ?? "un éditeur sans nom"}`
                          : uninstallPlan.signatureStatus === "unavailable"
                            ? "Signature non vérifiable"
                            : uninstallPlan.signatureStatus === "unsigned"
                              ? "Non signé"
                              : "Signature invalide"}
                  </p>
                </div>
                )}

                {uninstallPlan.warnings.length > 0 ? (
                  <ul className="space-y-1 rounded-lg border border-rose-500/40 bg-rose-500/10 p-2.5 text-rose-200">
                    {uninstallPlan.warnings.map((warning) => (
                      <li key={warning} className="flex gap-1.5">
                        <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-rose-400" />
                        <span>{warning}</span>
                      </li>
                    ))}
                  </ul>
                ) : null}

                {direct && !direct.publisher ? null : (
                <div>
                  <p className="text-amber-200/75">Répertoire de travail verrouillé</p>
                  <p className="mt-0.5 break-all font-mono text-[11px] text-zinc-300">
                    {displayText(uninstallPlan.workingDir)}
                  </p>
                </div>
                )}
              </div>

              <div className="flex items-center gap-2 pt-1">
                <Button
                  variant="danger"
                  size="sm"
                  disabled={actionBusy}
                  onClick={() => void handleConfirmUninstall()}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                  <span>{actionBusy ? "Désinstallation…" : uninstallPlan.method === "trash" ? "Mettre à la Corbeille" : "Confirmer et lancer"}</span>
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={actionBusy}
                  onClick={() => setInspected(null)}
                >
                  Annuler
                </Button>
              </div>
            </section>
          ) : null}

          <ItemNotesSection itemId={item.id} />

          {item.kind === "game" ? (
            <GameSavesSection itemId={item.id} itemName={item.name} scanId={scanId} displayText={displayText} />
          ) : null}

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
                <p className="text-xs text-zinc-500">Installation</p>
                <p className="mt-1 text-base font-semibold text-white tabular-nums">
                  {formatItemSize(item)}
                </p>
                <p className="mt-0.5 text-[11px] text-zinc-500">
                  {formatSizeSourceLabel(item.sizeSource)}
                </p>
                {item.sizeSource === "disk_partial" ? (
                  <div className="mt-2 space-y-1.5">
                    <p className="text-[11px] text-amber-300/90">
                      {isMacPlatform()
                        ? "Mesure arrêtée par la limite de temps ou de fichiers, ou dossier illisible : la taille réelle est plus grande."
                        : "Mesure arrêtée par la limite de temps ou de fichiers : la taille réelle est plus grande."}
                    </p>
                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={fullMeasureItemId === item.id}
                      onClick={() => void runFullMeasure(item.id)}
                    >
                      <RefreshCw
                        className={`h-3.5 w-3.5 ${fullMeasureItemId === item.id ? "animate-spin" : ""}`}
                      />
                      {fullMeasureItemId === item.id ? "Mesure en cours…" : "Mesurer en entier"}
                    </Button>
                    {fullMeasureError?.itemId === item.id ? (
                      <p className="text-[11px] text-rose-300">
                        {displayText(fullMeasureError.message)}
                      </p>
                    ) : null}
                  </div>
                ) : null}
              </div>
              <div className="rounded-lg border border-zinc-800/70 bg-surface-900/70 p-3">
                <p className="text-xs text-zinc-500">Données &amp; Caches</p>
                <p className="mt-1 text-base font-semibold text-sky-300 tabular-nums">
                  {footprintLoading
                    ? "Analyse…"
                    : footprint
                      ? `${footprint.partial ? "≥ " : ""}${formatBytes(footprint.companionTotalBytes)}`
                      : "—"}
                </p>
                <p className="mt-0.5 text-[11px] text-zinc-500">
                  {footprint && footprint.companionDirs.length > 0
                    ? `${footprint.companionDirs.length} dossier(s) · Total ${formatBytes((item.sizeBytes ?? 0) + footprint.companionTotalBytes)}`
                    : isMacPlatform() ? "Bibliothèque de l'utilisateur" : "AppData / Shaders"}
                </p>
                {footprint?.partial ? (
                  <p className="mt-1 text-[11px] text-amber-300/90">
                    Taille partielle : macOS protège une partie des données de cette application.
                  </p>
                ) : null}
              </div>
            </div>

            {footprint && footprint.companionDirs.length > 0 ? (
              <div className="space-y-1.5 pt-1">
                <p className="text-xs text-zinc-500">Dossiers annexes associés</p>
                <div className="space-y-1.5">
                  {footprint.companionDirs.map((dir) => (
                    <div
                      key={dir.path}
                      className="flex items-center justify-between gap-2 rounded-lg border border-zinc-800/70 bg-surface-900/70 px-3 py-2 text-xs"
                    >
                      <div className="min-w-0">
                        <div className="font-medium text-zinc-200">{dir.label}</div>
                        <div className="truncate font-mono text-[11px] text-zinc-500">
                          {displayText(dir.path)}
                        </div>
                      </div>
                      <span className="shrink-0 font-semibold text-sky-300 tabular-nums">
                        {formatBytes(dir.sizeBytes)}
                      </span>
                    </div>
                  ))}
                </div>
              </div>
            ) : null}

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

          {/* Signature & obsolescence */}
          <section className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-4 space-y-3">
            <div className="flex items-center justify-between gap-2">
              <span className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-zinc-400">
                {signature?.status === "valid" && !isWeakMacSignature(signature.mac) ? (
                  <ShieldCheck className="h-3.5 w-3.5 text-emerald-400" />
                ) : signature?.status === "invalid" ? (
                  <ShieldAlert className="h-3.5 w-3.5 text-rose-400" />
                ) : (
                  <ShieldQuestion className="h-3.5 w-3.5 text-amber-400" />
                )}
                {isMacPlatform() ? "Signature de l'application" : "Signature du fichier"}
              </span>
              {signatureLoading ? (
                <Badge tone="neutral">Vérification…</Badge>
              ) : signature?.mac ? (
                <MacSignatureBadge mac={signature.mac} />
              ) : signature?.status === "valid" && signature.revocationChecked ? (
                <Badge tone="emerald">Signé &amp; vérifié</Badge>
              ) : signature?.status === "valid" ? (
                <Badge tone="amber">Signé, révocation non vérifiée</Badge>
              ) : signature?.status === "unsigned" ? (
                <Badge tone="amber">Non signé</Badge>
              ) : signature?.status === "invalid" ? (
                <Badge tone="rose">Signature invalide</Badge>
              ) : (
                <Badge tone="neutral">Indisponible</Badge>
              )}
            </div>

            {signature ? (
              <div className="space-y-1 text-xs">
                {signature.signer ? (
                  <p className="text-zinc-200">
                    Signataire : <strong className="font-medium text-white">{signature.signer}</strong>
                  </p>
                ) : null}
                <p className="text-zinc-400">{displayText(signature.detail)}</p>
                {signature.viaCatalog ? (
                  <p className="text-zinc-400">Signé par un catalogue de Windows.</p>
                ) : null}
                {signature.binaryPath && !isMacPlatform() ? (
                  <p className="text-zinc-500">
                    Fichier vérifié :{" "}
                    <span className="break-all font-mono text-[11px]">
                      {displayText(signature.binaryPath)}
                    </span>
                    <span className="block text-[11px]">
                      Le résultat porte sur ce fichier seulement, pas sur tout le programme.
                    </span>
                  </p>
                ) : null}
                {signature.mac ? (
                  <MacSignatureDetails
                    mac={signature.mac}
                    busy={onlineCheckBusy}
                    onCheckOnline={() => void checkSignatureOnline(signature.itemId)}
                  />
                ) : signature.status === "valid" && !signature.revocationChecked ? (
                  <div className="flex flex-wrap items-center gap-2 pt-1">
                    <span className="text-amber-200/90">
                      La liste de révocation n&apos;était pas en cache : un certificat révoqué ne
                      serait pas détecté.
                    </span>
                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={onlineCheckBusy}
                      onClick={() => void checkSignatureOnline(signature.itemId)}
                    >
                      {onlineCheckBusy ? "Vérification…" : "Vérifier en ligne"}
                    </Button>
                  </div>
                ) : null}
              </div>
            ) : null}

            {isItemObsolete(item) ? (
              <div className="flex items-start gap-2 rounded-lg border border-amber-500/35 bg-amber-500/10 px-3 py-2 text-xs text-amber-200">
                <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-400" />
                <span>
                  Ce programme n&apos;a pas été mis à jour depuis plus de 2 ans ({itemVersionDate(item)}).
                </span>
              </div>
            ) : null}
          </section>

          {/* Startup entries */}
          {startupEntries.length > 0 || showMacStartupLimit ? (
            <section className="rounded-xl border border-zinc-800/80 bg-surface-950/60 p-4 space-y-3">
              <div className="flex items-center justify-between">
                <span className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-zinc-400">
                  <Zap className="h-3.5 w-3.5 text-amber-400" />
                  Démarrage
                </span>
                {startupEntries.length > 0 ? (
                  <Badge tone={item.startupImpact === "active" ? "amber" : "neutral"}>
                    {startupStateLabel(item)}
                  </Badge>
                ) : null}
              </div>
              <div className="space-y-2">
                {startupEntries.map((entry, idx) => {
                  return (
                    <div
                      key={`${entry.source}-${entry.name}-${idx}`}
                      className="rounded-lg border border-zinc-800/70 bg-surface-900/70 p-2.5 space-y-1 text-xs"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-medium text-zinc-200">{displayText(entry.name)}</span>
                        <div className="flex flex-wrap items-center justify-end gap-1.5">
                          {entry.shared ? <Badge tone="neutral">Commun à l&apos;éditeur</Badge> : null}
                          {entry.onDemand ? <Badge tone="neutral">À la demande</Badge> : null}
                          <Badge tone="neutral">{STARTUP_SOURCE_LABELS[entry.source] ?? "Tâche planifiée"}</Badge>
                          <Badge tone={entry.enabled ? "amber" : "neutral"}>
                            {entry.enabled ? "Activé" : "Désactivé"}
                          </Badge>
                        </div>
                      </div>
                      <p className="break-all font-mono text-[11px] text-zinc-400">
                        {displayText(entry.command)}
                      </p>
                    </div>
                  );
                })}
              </div>
              {showMacStartupLimit ? (
                <p className="text-xs text-zinc-500">
                  {startupEntries.length === 0 ? "Aucun agent de démarrage trouvé. " : ""}
                  Les éléments de Réglages Système &gt; Général &gt; Ouverture ne sont pas lus : macOS
                  demande un mot de passe administrateur pour les lister.
                </p>
              ) : null}
            </section>
          ) : null}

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

              {item.uninstallString && !item.uninstallString.startsWith("trash:") ? (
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
