import { useEffect, useState, type FormEvent } from "react";
import { Bell, Check, Copy, EyeOff, FolderPlus, HardDrive, Info, Layers, Palette, Power, ShieldCheck, Trash2 } from "lucide-react";
import type {
  AppInfo,
  AutostartStatus,
  DiskAlertRule,
  DiskAlertsConfig,
  DiskThresholdUnit,
  DriveVolumeInfo,
} from "../types/inventory";
import type { UpdateState } from "../services/updaterService";
import {
  getAutostartStatus,
  getSettings,
  setAutostartEnabled,
  updateDiskAlertsConfig,
  updateTraySettings,
} from "../services/inventoryService";
import {
  DEFAULT_DISK_ALERTS_CONFIG,
  normalizeDiskAlertsConfig,
  normalizeVolumeKey,
} from "../utils/diskAlerts";
import { formatVolumeName } from "../utils/format";
import { appendActivityEntry } from "../utils/activityJournal";
import { anonymizePathText } from "../utils/privacy";
import { getThemeOption, loadTheme, setTheme, THEMES, type ThemeId } from "../utils/theme";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { UpdatesCard } from "../components/UpdatesCard";
import { isMacPlatform } from "../utils/platform";

interface SettingsPageProps {
  appInfo: AppInfo | null;
  portableDirs: string[];
  drives?: DriveVolumeInfo[];
  onDiskAlertsChange?: (config: DiskAlertsConfig) => void;
  onAddPortableDir: (path: string) => Promise<void>;
  onRemovePortableDir: (path: string) => Promise<void>;
  privacyMode: boolean;
  onTogglePrivacyMode: () => void;
  onExportAnonymizedJson: () => Promise<string>;
  updateState: UpdateState;
  onCheckForUpdates: () => void;
  onInstallUpdate: () => void;
}

const MAC_ACTIVE_SOURCES = [
  { name: "Applications", detail: "/Applications, /Applications/Utilities & ~/Applications" },
  { name: "Mac App Store", detail: "Reçus _MASReceipt des applications" },
  { name: "Homebrew", detail: "Casks et formules" },
  { name: "Steam", detail: "Bibliothèques internes et sur disque externe" },
  { name: "Autres launchers", detail: "Epic Games, GOG et Battle.net" },
];

const WINDOWS_ACTIVE_SOURCES = [
  { name: "Registre Windows", detail: "HKLM 64-bit, HKLM 32-bit, HKCU" },
  { name: "Steam", detail: "libraryfolders.vdf & manifests .acf" },
  { name: "Gestionnaires CLI", detail: "Scoop, Chocolatey & Cargo" },
  { name: "Launchers PC", detail: "Ubisoft Connect, EA App, Riot Client, itch.io" },
  { name: "Dossiers portables", detail: "Dossiers personnalisés + métadonnées PE" },
];

export function SettingsPage({
  appInfo,
  portableDirs,
  drives = [],
  onDiskAlertsChange,
  onAddPortableDir,
  onRemovePortableDir,
  privacyMode,
  onTogglePrivacyMode,
  onExportAnonymizedJson,
  updateState,
  onCheckForUpdates,
  onInstallUpdate,
}: SettingsPageProps) {
  const [dirInput, setDirInput] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [exportStatus, setExportStatus] = useState<"idle" | "copied" | "error">("idle");
  const [autostart, setAutostart] = useState<AutostartStatus | null>(null);
  const [autostartLoading, setAutostartLoading] = useState(true);
  const [autostartBusy, setAutostartBusy] = useState(false);
  const [autostartError, setAutostartError] = useState<string | null>(null);
  const [traySettings, setTraySettings] = useState({
    trayIconEnabled: true,
    closeToTray: false,
    startMinimized: false,
    dailyBackgroundScan: false,
  });
  const [trayBusy, setTrayBusy] = useState(false);
  const [trayError, setTrayError] = useState<string | null>(null);
  const [diskAlerts, setDiskAlerts] = useState<DiskAlertsConfig>(DEFAULT_DISK_ALERTS_CONFIG);
  const [diskAlertsBusy, setDiskAlertsBusy] = useState(false);
  const [diskAlertsError, setDiskAlertsError] = useState<string | null>(null);
  const [activeTheme, setActiveTheme] = useState<ThemeId>(() => loadTheme());

  const handleSelectTheme = (id: ThemeId) => {
    setTheme(id);
    setActiveTheme(id);
  };

  useEffect(() => {
    let active = true;
    void getSettings()
      .then((s) => {
        if (!active) return;
        setTraySettings({
          trayIconEnabled: s.trayIconEnabled ?? true,
          closeToTray: s.closeToTray ?? false,
          startMinimized: s.startMinimized ?? false,
          dailyBackgroundScan: s.dailyBackgroundScan ?? false,
        });
        setDiskAlerts(normalizeDiskAlertsConfig(s.diskAlerts));
      })
      .catch(() => {
        // Hors Tauri : valeurs par défaut conservées
      });
    void getAutostartStatus()
      .then((status) => {
        if (active) setAutostart(status);
      })
      .catch(() => {
        if (active) {
          setAutostart({
            enabled: false,
            supported: false,
            scope: "user",
            note: "Disponible uniquement dans l'application desktop Mokuro.",
          });
        }
      })
      .finally(() => {
        if (active) setAutostartLoading(false);
      });
    return () => {
      active = false;
    };
  }, []);

  const handleUpdateTray = async (
    patch: Partial<{
      trayIconEnabled: boolean;
      closeToTray: boolean;
      startMinimized: boolean;
      dailyBackgroundScan: boolean;
    }>,
  ) => {
    if (trayBusy) return;
    const next = { ...traySettings, ...patch };
    if (!next.trayIconEnabled) {
      next.closeToTray = false;
    }
    setTrayBusy(true);
    setTrayError(null);
    try {
      const saved = await updateTraySettings(next);
      setTraySettings({
        trayIconEnabled: saved.trayIconEnabled ?? next.trayIconEnabled,
        closeToTray: saved.closeToTray ?? next.closeToTray,
        startMinimized: saved.startMinimized ?? next.startMinimized,
        dailyBackgroundScan: saved.dailyBackgroundScan ?? next.dailyBackgroundScan,
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setTrayError(privacyMode ? anonymizePathText(msg) : msg);
    } finally {
      setTrayBusy(false);
    }
  };

  const handleSaveDiskAlerts = async (next: DiskAlertsConfig) => {
    if (diskAlertsBusy) return;
    setDiskAlertsBusy(true);
    setDiskAlertsError(null);
    try {
      const saved = await updateDiskAlertsConfig(next);
      const normalized = normalizeDiskAlertsConfig(saved.diskAlerts ?? next);
      setDiskAlerts(normalized);
      onDiskAlertsChange?.(normalized);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setDiskAlertsError(privacyMode ? anonymizePathText(msg) : msg);
    } finally {
      setDiskAlertsBusy(false);
    }
  };

  const handleToggleAutostart = async () => {
    if (!autostart || !autostart.supported || autostartBusy) return;
    const nextEnabled = !autostart.enabled;
    setAutostartBusy(true);
    setAutostartError(null);
    try {
      const updated = await setAutostartEnabled(nextEnabled);
      setAutostart(updated);
      appendActivityEntry({
        category: "startup",
        title: updated.enabled
          ? "Lancement automatique de Mokuro activé"
          : "Lancement automatique de Mokuro désactivé",
        subtitle: isMacPlatform() ? "LaunchAgent utilisateur" : "HKCU\\...\\Run",
        status: "done",
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setAutostartError(privacyMode ? anonymizePathText(msg) : msg);
      appendActivityEntry({
        category: "startup",
        title: "Modification du lancement automatique de Mokuro",
        status: "failed",
        error: msg,
      });
    } finally {
      setAutostartBusy(false);
    }
  };

  const handleCopyAnonymizedExport = async () => {
    try {
      const json = await onExportAnonymizedJson();
      await navigator.clipboard.writeText(json);
      setExportStatus("copied");
      window.setTimeout(() => setExportStatus("idle"), 2000);
    } catch {
      setExportStatus("error");
      window.setTimeout(() => setExportStatus("idle"), 2500);
    }
  };

  const handleAdd = async (event: FormEvent) => {
    event.preventDefault();
    const trimmed = dirInput.trim();
    if (!trimmed) return;

    setBusy(true);
    setError(null);
    try {
      await onAddPortableDir(trimmed);
      setDirInput("");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleRemove = async (dir: string) => {
    setBusy(true);
    setError(null);
    try {
      await onRemovePortableDir(dir);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="mx-auto max-w-4xl space-y-6">
      {/* In-app updates */}
      <UpdatesCard
        appVersion={appInfo?.version ?? "0.1.0"}
        updateState={updateState}
        onCheckForUpdates={onCheckForUpdates}
        onInstallUpdate={onInstallUpdate}
      />

      {/* Appearance & Themes */}
      <Card className="p-6 space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-indigo-500/15 text-indigo-400">
              <Palette className="h-4 w-4" />
            </div>
            <div>
              <h2 className="text-base font-semibold text-white">Apparence &amp; thèmes</h2>
              <p className="text-xs text-zinc-400">
                Personnalisez la palette de Mokuro et de sa mini-fenêtre. Le choix est conservé
                localement et appliqué dès le démarrage.
              </p>
            </div>
          </div>
          <Badge tone="indigo">{getThemeOption(activeTheme).name}</Badge>
        </div>

        <div
          className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3"
          role="radiogroup"
          aria-label="Choisir un thème visuel"
        >
          {THEMES.map((theme) => {
            const selected = activeTheme === theme.id;
            return (
              <button
                key={theme.id}
                type="button"
                role="radio"
                aria-checked={selected}
                onClick={() => handleSelectTheme(theme.id)}
                className={`flex flex-col gap-2.5 rounded-xl border p-3.5 text-left transition-colors cursor-pointer ${
                  selected
                    ? "border-indigo-500 bg-indigo-500/10"
                    : "border-zinc-800 bg-surface-950/50 hover:border-zinc-700"
                }`}
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1.5" aria-hidden="true">
                    {theme.swatches.map((hex, index) => (
                      <span
                        key={index}
                        className="h-4 w-4 rounded-full border border-zinc-700/80"
                        style={{ backgroundColor: hex }}
                      />
                    ))}
                  </div>
                  {selected ? <Check className="h-4 w-4 text-indigo-400" /> : null}
                </div>
                <div className="space-y-0.5">
                  <p className="text-sm font-medium text-zinc-100">{theme.name}</p>
                  <p className="text-[11px] leading-snug text-zinc-400">{theme.description}</p>
                </div>
              </button>
            );
          })}
        </div>
      </Card>

      {/* System Autostart */}
      <Card className="p-6 space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-emerald-500/15 text-emerald-400">
              <Power className="h-4 w-4" />
            </div>
            <div>
              <h2 className="text-base font-semibold text-white">
                Démarrage avec {isMacPlatform() ? "macOS" : "Windows"}
              </h2>
              <p className="text-xs text-zinc-400">
                {isMacPlatform() ? (
                  <>
                    Lance automatiquement Mokuro à l&apos;ouverture de votre session via{" "}
                    <code>~/Library/LaunchAgents</code>.
                  </>
                ) : (
                  <>
                    Lance automatiquement Mokuro à l&apos;ouverture de votre session Windows (
                    <code>HKCU\...\Run</code>, sans droits administrateur).
                  </>
                )}
              </p>
            </div>
          </div>
          <Badge tone={autostart?.enabled ? "emerald" : "neutral"}>
            {autostartLoading
              ? "Vérification…"
              : autostart?.enabled
                ? "Activé"
                : "Désactivé"}
          </Badge>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-800/80 bg-surface-950/50 px-4 py-3">
          <div className="space-y-0.5">
            <p className="text-sm font-medium text-zinc-100">
              Lancer Mokuro au démarrage du système
            </p>
            <p className="text-xs text-zinc-500">
              Désactivé par défaut. L&apos;état est relu depuis le système à chaque ouverture de
              cette page.
            </p>
          </div>
          <button
            type="button"
            role="switch"
            aria-label="Lancer Mokuro au démarrage du système"
            aria-checked={Boolean(autostart?.enabled)}
            disabled={autostartLoading || autostartBusy || !autostart?.supported}
            onClick={() => void handleToggleAutostart()}
            className={`relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors cursor-pointer disabled:cursor-not-allowed disabled:opacity-45 ${
              autostart?.enabled ? "bg-indigo-600" : "bg-zinc-700"
            }`}
          >
            <span
              className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                autostart?.enabled ? "translate-x-6" : "translate-x-1"
              }`}
            />
          </button>
        </div>

        {autostart?.note ? (
          <p className="text-xs text-amber-200/90">{autostart.note}</p>
        ) : null}

        {autostartError ? (
          <p className="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-200">
            {autostartError}
          </p>
        ) : null}

        <div className="space-y-2.5 border-t border-zinc-800/70 pt-3">
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-800/80 bg-surface-950/50 px-4 py-3">
            <div className="space-y-0.5">
              <p className="text-sm font-medium text-zinc-100">
                Afficher l&apos;icône dans{" "}
                {isMacPlatform() ? "la barre de menus" : "la zone de notification"}
              </p>
              <p className="text-xs text-zinc-500">
                Accès rapide : ouvrir Mokuro, mini-fenêtre, relancer un scan, mises à jour en
                attente et quitter.
              </p>
            </div>
            <button
              type="button"
              role="switch"
              aria-label="Afficher l'icône dans la zone de notification"
              aria-checked={traySettings.trayIconEnabled}
              disabled={trayBusy}
              onClick={() =>
                void handleUpdateTray({ trayIconEnabled: !traySettings.trayIconEnabled })
              }
              className={`relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors cursor-pointer disabled:opacity-45 ${
                traySettings.trayIconEnabled ? "bg-indigo-600" : "bg-zinc-700"
              }`}
            >
              <span
                className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                  traySettings.trayIconEnabled ? "translate-x-6" : "translate-x-1"
                }`}
              />
            </button>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-800/80 bg-surface-950/50 px-4 py-3">
            <div className="space-y-0.5">
              <p className="text-sm font-medium text-zinc-100">
                Fermer la fenêtre garde Mokuro actif
              </p>
              <p className="text-xs text-zinc-500">
                La croix masque la fenêtre en arrière-plan ; utilisez « Quitter » dans le menu
                d&apos;icône pour arrêter Mokuro.
              </p>
            </div>
            <button
              type="button"
              role="switch"
              aria-label="Fermer la fenêtre garde Mokuro actif"
              aria-checked={traySettings.closeToTray}
              disabled={trayBusy || !traySettings.trayIconEnabled}
              onClick={() => void handleUpdateTray({ closeToTray: !traySettings.closeToTray })}
              className={`relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors cursor-pointer disabled:cursor-not-allowed disabled:opacity-45 ${
                traySettings.closeToTray ? "bg-indigo-600" : "bg-zinc-700"
              }`}
            >
              <span
                className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                  traySettings.closeToTray ? "translate-x-6" : "translate-x-1"
                }`}
              />
            </button>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-800/80 bg-surface-950/50 px-4 py-3">
            <div className="space-y-0.5">
              <p className="text-sm font-medium text-zinc-100">Démarrer réduit</p>
              <p className="text-xs text-zinc-500">
                Utilisé par le lancement au démarrage (<code>--minimized</code>) : ouvre Mokuro
                discrètement sans afficher la fenêtre principale.
              </p>
            </div>
            <button
              type="button"
              role="switch"
              aria-label="Démarrer réduit"
              aria-checked={traySettings.startMinimized}
              disabled={trayBusy}
              onClick={() =>
                void handleUpdateTray({ startMinimized: !traySettings.startMinimized })
              }
              className={`relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors cursor-pointer disabled:opacity-45 ${
                traySettings.startMinimized ? "bg-indigo-600" : "bg-zinc-700"
              }`}
            >
              <span
                className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                  traySettings.startMinimized ? "translate-x-6" : "translate-x-1"
                }`}
              />
            </button>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-800/80 bg-surface-950/50 px-4 py-3">
            <div className="space-y-0.5">
              <p className="text-sm font-medium text-zinc-100">
                Scan quotidien en arrière-plan
              </p>
              <p className="text-xs text-zinc-500">
                Enregistre au plus un point par jour dans l&apos;historique de l&apos;inventaire
                sans ouvrir la fenêtre.
              </p>
            </div>
            <button
              type="button"
              role="switch"
              aria-label="Scan quotidien en arrière-plan"
              aria-checked={traySettings.dailyBackgroundScan}
              disabled={trayBusy}
              onClick={() =>
                void handleUpdateTray({
                  dailyBackgroundScan: !traySettings.dailyBackgroundScan,
                })
              }
              className={`relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors cursor-pointer disabled:opacity-45 ${
                traySettings.dailyBackgroundScan ? "bg-indigo-600" : "bg-zinc-700"
              }`}
            >
              <span
                className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                  traySettings.dailyBackgroundScan ? "translate-x-6" : "translate-x-1"
                }`}
              />
            </button>
          </div>

          {trayError ? (
            <p className="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-200">
              {trayError}
            </p>
          ) : null}
        </div>
      </Card>

      {/* Disk space alerts (MOK-122) */}
      <Card className="p-6 space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-amber-500/15 text-amber-400">
              <Bell className="h-4 w-4" />
            </div>
            <div>
              <h2 className="text-base font-semibold text-white">Alertes d&apos;espace disque</h2>
              <p className="text-xs text-zinc-400">
                Affiche un bandeau sur le tableau de bord, colore la mini-fenêtre et envoie une
                notification système (une seule fois par franchissement) lorsqu&apos;un volume fixe
                passe sous son seuil d&apos;espace libre.
              </p>
            </div>
          </div>
          <Badge tone={diskAlerts.enabled ? "amber" : "neutral"}>
            {diskAlerts.enabled ? "Actives" : "Coupées"}
          </Badge>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-800/80 bg-surface-950/50 px-4 py-3">
          <div className="space-y-0.5">
            <p className="text-sm font-medium text-zinc-100">
              Activer les alertes d&apos;espace disque faible
            </p>
            <p className="text-xs text-zinc-500">
              Les volumes amovibles ou absents ne déclenchent jamais d&apos;alerte.
            </p>
          </div>
          <button
            type="button"
            role="switch"
            aria-label="Activer les alertes d'espace disque faible"
            aria-checked={diskAlerts.enabled}
            disabled={diskAlertsBusy}
            onClick={() =>
              void handleSaveDiskAlerts({ ...diskAlerts, enabled: !diskAlerts.enabled })
            }
            className={`relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors cursor-pointer disabled:opacity-45 ${
              diskAlerts.enabled ? "bg-indigo-600" : "bg-zinc-700"
            }`}
          >
            <span
              className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                diskAlerts.enabled ? "translate-x-6" : "translate-x-1"
              }`}
            />
          </button>
        </div>

        {diskAlerts.enabled ? (
          <div className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-800/80 bg-surface-950/50 px-4 py-3">
              <div className="space-y-0.5">
                <p className="text-sm font-medium text-zinc-100">Seuil par défaut (espace libre)</p>
                <p className="text-xs text-zinc-500">
                  Appliqué à tous les volumes fixes qui n&apos;ont pas de règle dédiée.
                </p>
              </div>
              <div className="flex items-center gap-2">
                <input
                  type="number"
                  min={1}
                  max={diskAlerts.defaultRule.unit === "percent" ? 95 : 100000}
                  aria-label="Valeur du seuil disque par défaut"
                  value={diskAlerts.defaultRule.value}
                  disabled={diskAlertsBusy}
                  onChange={(e) => {
                    const num = Math.max(1, Number.parseInt(e.target.value || "1", 10) || 1);
                    void handleSaveDiskAlerts({
                      ...diskAlerts,
                      defaultRule: { ...diskAlerts.defaultRule, value: num },
                    });
                  }}
                  className="h-8 w-20 rounded-lg border border-zinc-700 bg-surface-900 px-2.5 text-xs text-white tabular-nums focus:border-indigo-500 focus:outline-none"
                />
                <select
                  aria-label="Unité du seuil disque par défaut"
                  value={diskAlerts.defaultRule.unit}
                  disabled={diskAlertsBusy}
                  onChange={(e) => {
                    const unit = e.target.value as DiskThresholdUnit;
                    const value = unit === "percent" ? Math.min(95, diskAlerts.defaultRule.value) : diskAlerts.defaultRule.value;
                    void handleSaveDiskAlerts({
                      ...diskAlerts,
                      defaultRule: { ...diskAlerts.defaultRule, unit, value },
                    });
                  }}
                  className="h-8 rounded-lg border border-zinc-700 bg-surface-900 px-2 text-xs text-white focus:border-indigo-500 focus:outline-none"
                >
                  <option value="percent">% libre</option>
                  <option value="gb">Go libres</option>
                </select>
              </div>
            </div>

            {drives.length > 0 ? (
              <div className="space-y-2">
                <p className="text-xs font-medium text-zinc-400">Réglage par volume fixe</p>
                {drives.map((vol) => {
                  const key = normalizeVolumeKey(vol.drive);
                  const custom: DiskAlertRule | undefined = diskAlerts.perVolume[key];
                  const effective = custom ?? diskAlerts.defaultRule;
                  const updateVol = (rule: DiskAlertRule | null) => {
                    const nextPer = { ...diskAlerts.perVolume };
                    if (rule === null) {
                      delete nextPer[key];
                    } else {
                      nextPer[key] = rule;
                    }
                    void handleSaveDiskAlerts({ ...diskAlerts, perVolume: nextPer });
                  };
                  return (
                    <div
                      key={key}
                      className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-800/70 bg-surface-950/40 px-3.5 py-2.5 text-xs"
                    >
                      <div className="flex items-center gap-2">
                        <HardDrive className="h-3.5 w-3.5 text-sky-400" />
                        <span className="font-medium text-zinc-100">
                          {formatVolumeName(vol.drive)}
                        </span>
                        {custom ? (
                          <Badge tone={custom.enabled ? "indigo" : "neutral"}>
                            {custom.enabled ? "Personnalisé" : "Coupé"}
                          </Badge>
                        ) : (
                          <Badge tone="neutral">Défaut</Badge>
                        )}
                      </div>
                      <div className="flex flex-wrap items-center gap-2">
                        <input
                          type="number"
                          min={1}
                          max={effective.unit === "percent" ? 95 : 100000}
                          aria-label={`Seuil d'alerte pour ${vol.drive}`}
                          value={effective.value}
                          disabled={diskAlertsBusy || !effective.enabled}
                          onChange={(e) => {
                            const num = Math.max(
                              1,
                              Number.parseInt(e.target.value || "1", 10) || 1,
                            );
                            updateVol({ ...effective, enabled: true, value: num });
                          }}
                          className="h-7 w-16 rounded border border-zinc-700 bg-surface-900 px-2 text-xs text-white tabular-nums disabled:opacity-45"
                        />
                        <select
                          aria-label={`Unité d'alerte pour ${vol.drive}`}
                          value={effective.unit}
                          disabled={diskAlertsBusy || !effective.enabled}
                          onChange={(e) => {
                            const unit = e.target.value as DiskThresholdUnit;
                            const value =
                              unit === "percent" ? Math.min(95, effective.value) : effective.value;
                            updateVol({ ...effective, enabled: true, unit, value });
                          }}
                          className="h-7 rounded border border-zinc-700 bg-surface-900 px-1.5 text-xs text-white disabled:opacity-45"
                        >
                          <option value="percent">% libre</option>
                          <option value="gb">Go libres</option>
                        </select>
                        <Button
                          variant="ghost"
                          size="sm"
                          disabled={diskAlertsBusy}
                          onClick={() =>
                            updateVol({ ...effective, enabled: !effective.enabled })
                          }
                        >
                          {effective.enabled ? "Couper" : "Réactiver"}
                        </Button>
                        {custom ? (
                          <Button
                            variant="ghost"
                            size="sm"
                            disabled={diskAlertsBusy}
                            onClick={() => updateVol(null)}
                          >
                            Défaut
                          </Button>
                        ) : null}
                      </div>
                    </div>
                  );
                })}
              </div>
            ) : null}
          </div>
        ) : null}

        {diskAlertsError ? (
          <p className="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-200">
            {diskAlertsError}
          </p>
        ) : null}
      </Card>

      {/* Custom Portable Folders */}
      <Card className="p-6 space-y-4">
        <div className="flex items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-indigo-500/15 text-indigo-400">
              <FolderPlus className="h-4 w-4" />
            </div>
            <div>
              <h2 className="text-base font-semibold text-white">Dossiers portables personnalisés</h2>
              <p className="text-xs text-zinc-400">
                Scanne les logiciels portables (ex. <code>C:\Tools</code>,{" "}
                <code>D:\AppsPortables</code>) avec lecture des métadonnées PE (version, éditeur).
              </p>
            </div>
          </div>
          <Badge tone="indigo">{portableDirs.length} dossier(s)</Badge>
        </div>

        <form onSubmit={(e) => void handleAdd(e)} className="flex gap-2.5">
          <input
            type="text"
            value={dirInput}
            onChange={(e) => setDirInput(e.target.value)}
            placeholder="Ex. D:\AppsPortables ou C:\Tools"
            aria-label="Chemin d'un dossier portable"
            className="h-9 flex-1 rounded-lg border border-zinc-800 bg-surface-950/90 px-3 font-mono text-sm text-zinc-100 placeholder:text-zinc-500 focus:border-indigo-500/70 focus:outline-none"
          />
          <Button variant="primary" size="md" type="submit" disabled={busy || !dirInput.trim()}>
            <FolderPlus className="h-4 w-4" />
            Ajouter
          </Button>
        </form>

        {error ? (
          <p className="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-200">
            {error}
          </p>
        ) : null}

        {portableDirs.length === 0 ? (
          <p className="rounded-lg border border-dashed border-zinc-800 bg-surface-950/50 px-4 py-3 text-xs text-zinc-500">
            Aucun dossier personnalisé configuré pour le moment. Les dossiers système (
            {isMacPlatform() ? (
              <>
                <code>/System</code>, <code>/Library</code>, <code>/Applications</code>
              </>
            ) : (
              <>
                <code>C:\Windows</code>, <code>C:\Program Files</code>
              </>
            )}
            , etc.) sont automatiquement protégés.
          </p>
        ) : (
          <ul className="divide-y divide-zinc-800/70 rounded-lg border border-zinc-800/80 bg-surface-950/50">
            {portableDirs.map((dir) => {
              const displayedDir = privacyMode ? anonymizePathText(dir) : dir;
              return (
                <li key={dir} className="flex items-center justify-between gap-3 px-4 py-2.5">
                  <span className="truncate font-mono text-xs text-zinc-200" title={displayedDir}>
                    {displayedDir}
                  </span>
                  <Button
                    variant="ghost"
                    size="sm"
                    disabled={busy}
                    onClick={() => void handleRemove(dir)}
                    aria-label={`Supprimer ${displayedDir}`}
                    className="h-7 px-2 text-zinc-400 hover:text-rose-300"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </Button>
                </li>
              );
            })}
          </ul>
        )}
      </Card>

      {/* Active Sources */}
      <Card className="p-6 space-y-4">
        <div className="flex items-center gap-2.5">
          <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-sky-500/15 text-sky-400">
            <Layers className="h-4 w-4" />
          </div>
          <h2 className="text-base font-semibold text-white">Sources de détection actives</h2>
        </div>

        <ul className="divide-y divide-zinc-800/60">
          {(isMacPlatform() ? MAC_ACTIVE_SOURCES : WINDOWS_ACTIVE_SOURCES).map((source) => (
            <li key={source.name} className="flex items-center justify-between gap-3 py-2.5">
              <div>
                <p className="text-sm font-medium text-zinc-200">{source.name}</p>
                <p className="text-xs text-zinc-500">{source.detail}</p>
              </div>
              <Badge tone="emerald">Actif</Badge>
            </li>
          ))}
        </ul>
      </Card>

      {/* About */}
      <Card className="p-6">
        <div className="flex items-center gap-2.5">
          <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-indigo-500/15 text-indigo-400">
            <Info className="h-4 w-4" />
          </div>
          <h2 className="text-base font-semibold text-white">À propos de Mokuro</h2>
        </div>

        <dl className="mt-5 grid gap-4 sm:grid-cols-3">
          <div className="rounded-lg border border-zinc-800/80 bg-surface-950/60 p-4">
            <dt className="text-xs text-zinc-500">Application</dt>
            <dd className="mt-1 text-sm font-medium text-zinc-100 capitalize">
              {appInfo?.name ?? "mokuro"}
            </dd>
          </div>
          <div className="rounded-lg border border-zinc-800/80 bg-surface-950/60 p-4">
            <dt className="text-xs text-zinc-500">Version</dt>
            <dd className="mt-1 text-sm font-medium text-zinc-100">
              v{appInfo?.version ?? "0.1.0"}
            </dd>
          </div>
          <div className="rounded-lg border border-zinc-800/80 bg-surface-950/60 p-4">
            <dt className="text-xs text-zinc-500">Plateforme</dt>
            <dd className="mt-1 text-sm font-medium text-zinc-100">
              {appInfo?.platform ?? "web"}
            </dd>
          </div>
        </dl>
      </Card>

      <Card className="p-6 space-y-4">
        <div className="flex items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-emerald-500/15 text-emerald-400">
              <ShieldCheck className="h-4 w-4" />
            </div>
            <div>
              <h2 className="text-base font-semibold text-white">
                Confidentialité &amp; mode Capture
              </h2>
              <p className="text-xs text-zinc-400">
                {isMacPlatform() ? (
                  <>
                    Masque votre nom d&apos;utilisateur dans les chemins (<code>/Users/…</code>{" "}
                    devient <code>~</code>).
                  </>
                ) : (
                  <>
                    Masque votre nom d&apos;utilisateur Windows par <code>%USERPROFILE%</code> /{" "}
                    <code>%LOCALAPPDATA%</code> / <code>%APPDATA%</code>.
                  </>
                )}
              </p>
            </div>
          </div>
          <Badge tone={privacyMode ? "indigo" : "emerald"}>
            {privacyMode ? "Mode Capture actif" : "100 % local"}
          </Badge>
        </div>

        <p className="text-sm leading-relaxed text-zinc-400">
          Toutes les analyses de Mokuro s&apos;exécutent exclusivement sur votre machine, sans
          télémétrie. Le protocole <code>asset://</code> est strictement verrouillé sur le cache
          isolé <code>$APPLOCALDATA/icon-cache</code>.
        </p>

        <div className="flex flex-wrap items-center gap-3">
          <Button
            variant={privacyMode ? "primary" : "secondary"}
            size="md"
            onClick={onTogglePrivacyMode}
            aria-pressed={privacyMode}
          >
            <EyeOff className="h-4 w-4" />
            <span>
              {privacyMode
                ? "Désactiver le mode Confidentialité"
                : "Activer le mode Confidentialité / Capture"}
            </span>
          </Button>

          <Button
            variant="secondary"
            size="md"
            onClick={() => void handleCopyAnonymizedExport()}
          >
            {exportStatus === "copied" ? (
              <>
                <Check className="h-4 w-4 text-emerald-400" />
                <span className="text-emerald-300">Export anonymisé copié</span>
              </>
            ) : (
              <>
                <Copy className="h-4 w-4" />
                <span>
                  {exportStatus === "error"
                    ? "Échec de l'export"
                    : "Copier l'inventaire JSON anonymisé"}
                </span>
              </>
            )}
          </Button>
        </div>
      </Card>
    </div>
  );
}
