import { useState, type FormEvent } from "react";
import { FolderPlus, Info, Layers, ShieldCheck, Trash2 } from "lucide-react";
import type { AppInfo } from "../types/inventory";
import type { UpdateState } from "../services/updaterService";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { UpdatesCard } from "../components/UpdatesCard";

interface SettingsPageProps {
  appInfo: AppInfo | null;
  portableDirs: string[];
  onAddPortableDir: (path: string) => Promise<void>;
  onRemovePortableDir: (path: string) => Promise<void>;
  updateState: UpdateState;
  onCheckForUpdates: () => void;
  onInstallUpdate: () => void;
}

const ACTIVE_SOURCES = [
  { name: "Registre Windows", detail: "HKLM 64-bit, HKLM 32-bit, HKCU" },
  { name: "Steam", detail: "libraryfolders.vdf & manifests .acf" },
  { name: "Gestionnaires CLI", detail: "Scoop, Chocolatey & Cargo" },
  { name: "Launchers PC", detail: "Ubisoft Connect, EA App, Riot Client, itch.io" },
  { name: "Dossiers portables", detail: "Dossiers personnalisés + métadonnées PE" },
];

export function SettingsPage({
  appInfo,
  portableDirs,
  onAddPortableDir,
  onRemovePortableDir,
  updateState,
  onCheckForUpdates,
  onInstallUpdate,
}: SettingsPageProps) {
  const [dirInput, setDirInput] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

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
            <code>C:\Windows</code>, <code>C:\Program Files</code>, etc.) sont automatiquement
            protégés.
          </p>
        ) : (
          <ul className="divide-y divide-zinc-800/70 rounded-lg border border-zinc-800/80 bg-surface-950/50">
            {portableDirs.map((dir) => (
              <li key={dir} className="flex items-center justify-between gap-3 px-4 py-2.5">
                <span className="truncate font-mono text-xs text-zinc-200" title={dir}>
                  {dir}
                </span>
                <Button
                  variant="ghost"
                  size="sm"
                  disabled={busy}
                  onClick={() => void handleRemove(dir)}
                  aria-label={`Supprimer ${dir}`}
                  className="h-7 px-2 text-zinc-400 hover:text-rose-300"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </Button>
              </li>
            ))}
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
          {ACTIVE_SOURCES.map((source) => (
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

      <Card className="p-6">
        <div className="flex items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-emerald-500/15 text-emerald-400">
              <ShieldCheck className="h-4 w-4" />
            </div>
            <h2 className="text-base font-semibold text-white">Confidentialité &amp; fonctionnement</h2>
          </div>
          <Badge tone="emerald">100 % local</Badge>
        </div>
        <p className="mt-3 text-sm leading-relaxed text-zinc-400">
          Toutes les analyses de Mokuro (Registre Windows, bibliothèques Steam, gestionnaires CLI,
          dossiers portables et cache local) s&apos;exécutent exclusivement sur votre machine, sans
          télémétrie ni envoi de données externes.
        </p>
      </Card>
    </div>
  );
}
