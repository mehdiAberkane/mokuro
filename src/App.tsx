import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { FolderSearch, Gamepad2, HardDrive, Layers } from "lucide-react";

interface AppInfo {
  name: string;
  version: string;
  platform: string;
}

const HIGHLIGHTS = [
  {
    icon: Layers,
    title: "Inventaire unifié",
    description:
      "Centralise les programmes classiques Windows, applications Store et outils installés.",
  },
  {
    icon: Gamepad2,
    title: "Bibliothèques de jeux",
    description:
      "Détection dédiée des jeux (Steam et launchers PC) avec fusion sans doublons.",
  },
  {
    icon: HardDrive,
    title: "Taille & stockage réels",
    description:
      "Analyse l'espace réellement occupé sur chaque disque et l'emplacement exact d'installation.",
  },
  {
    icon: FolderSearch,
    title: "Suivi & métadonnées",
    description:
      "Versions, éditeurs, dates d'installation et dernière utilisation en un coup d'œil.",
  },
];

export default function App() {
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);

  useEffect(() => {
    let active = true;
    invoke<AppInfo>("get_app_info")
      .then((info) => {
        if (active) setAppInfo(info);
      })
      .catch(() => {
        // Hors contexte Tauri (ex. aperçu navigateur Vite)
      });

    return () => {
      active = false;
    };
  }, []);

  return (
    <main className="min-h-screen bg-zinc-950 text-zinc-100 flex items-center justify-center p-8">
      <div className="w-full max-w-4xl space-y-8">
        <header className="space-y-3">
          <div className="inline-flex items-center gap-2 rounded-full border border-indigo-500/30 bg-indigo-500/10 px-3 py-1 text-xs font-medium text-indigo-300">
            <span>Mokuro</span>
            <span className="text-indigo-500/60">•</span>
            <span>{appInfo ? `v${appInfo.version} (${appInfo.platform})` : "v0.1.0"}</span>
          </div>
          <h1 className="text-4xl font-semibold tracking-tight text-white">
            Tableau de bord de vos logiciels &amp; jeux
          </h1>
          <p className="max-w-2xl text-base text-zinc-400">
            Socle applicatif Tauri v2 initialisé. Les modules de scan Windows, Steam et
            d&apos;analyse de stockage arriveront au fil des tickets Todoom.
          </p>
        </header>

        <section className="grid gap-4 sm:grid-cols-2">
          {HIGHLIGHTS.map(({ icon: Icon, title, description }) => (
            <div
              key={title}
              className="rounded-xl border border-zinc-800/80 bg-zinc-900/50 p-5 transition-colors hover:border-zinc-700"
            >
              <div className="mb-3 inline-flex h-10 w-10 items-center justify-center rounded-lg bg-indigo-500/15 text-indigo-400">
                <Icon className="h-5 w-5" />
              </div>
              <h2 className="text-base font-medium text-zinc-100">{title}</h2>
              <p className="mt-1 text-sm text-zinc-400">{description}</p>
            </div>
          ))}
        </section>
      </div>
    </main>
  );
}
