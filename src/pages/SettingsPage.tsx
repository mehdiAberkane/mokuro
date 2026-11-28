import { Info, ShieldCheck } from "lucide-react";
import type { AppInfo } from "../types/inventory";
import { Card } from "../components/ui/Card";
import { Badge } from "../components/ui/Badge";

interface SettingsPageProps {
  appInfo: AppInfo | null;
}

export function SettingsPage({ appInfo }: SettingsPageProps) {
  return (
    <div className="mx-auto max-w-4xl space-y-6">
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
          Toutes les analyses de Mokuro (Registre Windows, dossiers d&apos;installation,
          bibliothèques Steam et cache local) s&apos;exécutent exclusivement sur votre machine, sans
          télémétrie ni envoi de données externes.
        </p>
      </Card>
    </div>
  );
}
