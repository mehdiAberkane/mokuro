import { useCallback, useEffect, useMemo, useState } from "react";
import { AlertTriangle, ExternalLink, Info, Puzzle, RefreshCw, Search } from "lucide-react";
import type {
  BrowserExtension,
  BrowserExtensionsReport,
  ExtensionBrowser,
} from "../types/inventory";
import { listBrowserExtensions, openBrowser } from "../services/inventoryService";
import { useSessionState } from "../hooks/useSessionState";
import {
  SOURCE_LABELS,
  countByFilter,
  managementAddress,
  matchesFilter,
  matchesQuery,
  profileLabel,
  reasonsToCheck,
  summarizePermissions,
  type ExtensionFilter,
} from "../utils/browserExtensions";
import { anonymizePathText } from "../utils/privacy";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { Card } from "../components/ui/Card";
import { EmptyState } from "../components/ui/EmptyState";

interface ExtensionsPageProps {
  privacyMode: boolean;
}

const FILTERS: { id: ExtensionFilter; label: string }[] = [
  { id: "all", label: "Toutes" },
  { id: "sensitive", label: "Accès sensibles" },
  { id: "check", label: "À vérifier" },
  { id: "disabled", label: "Désactivées" },
];

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function ExtensionsPage({ privacyMode }: ExtensionsPageProps) {
  const [report, setReport] = useSessionState<BrowserExtensionsReport | null>(
    "extensions.report",
    null,
  );
  const [loading, setLoading] = useState(report === null);
  const [error, setError] = useState<string | null>(null);
  const [banner, setBanner] = useState<{ ok: boolean; text: string } | null>(null);
  const [filter, setFilter] = useState<ExtensionFilter>("all");
  const [query, setQuery] = useState("");

  const load = useCallback(() => {
    listBrowserExtensions()
      .then((next) => {
        setReport(next);
        setError(null);
      })
      .catch((err: unknown) => setError(errorText(err)))
      .finally(() => setLoading(false));
  }, [setReport]);

  useEffect(() => {
    if (report === null) load();
    // Seulement à l'ouverture : la suite passe par « Actualiser ».
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const counts = useMemo(() => countByFilter(report), [report]);
  const visible = useMemo(
    () =>
      (report?.extensions ?? []).filter(
        (extension) => matchesFilter(extension, filter) && matchesQuery(extension, query),
      ),
    [report, filter, query],
  );

  const manage = async (browser: ExtensionBrowser, extension?: BrowserExtension) => {
    setBanner(null);
    const address = managementAddress(browser, extension);
    let copied = false;
    if (address) {
      try {
        await navigator.clipboard.writeText(address);
        copied = true;
      } catch {
        // Le message donne l'adresse à saisir.
      }
    }
    try {
      await openBrowser(browser.id);
    } catch (err) {
      setBanner({ ok: false, text: errorText(err) });
      return;
    }
    const inProfile =
      extension && browser.profiles.length > 1
        ? ` Utilisez une fenêtre du profil « ${profileLabel(browser, extension.profileId, privacyMode)} ».`
        : "";
    const text = !address
      ? `${browser.name} est ouvert : allez dans Réglages > Extensions.`
      : copied
        ? `${browser.name} est ouvert. L'adresse ${address} est copiée : collez-la dans la barre d'adresse.${inProfile}`
        : `${browser.name} est ouvert. Saisissez ${address} dans la barre d'adresse.${inProfile}`;
    setBanner({ ok: true, text });
  };

  return (
    <div className="mx-auto max-w-7xl space-y-6">
      <Card className="p-5">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="max-w-3xl space-y-1">
            <h2 className="flex items-center gap-2 text-base font-semibold text-white">
              <Puzzle className="h-5 w-5 text-indigo-400" />
              Extensions installées
            </h2>
            <p className="text-sm text-zinc-400">
              Mokuro lit la liste et ne modifie rien. Pour désactiver ou retirer une extension,
              ouvrez sa page dans le navigateur. Un accès sensible n&apos;est pas un danger en soi :
              un bloqueur de publicité a besoin de lire tous les sites.
            </p>
          </div>
          <Button
            size="sm"
            disabled={loading}
            onClick={() => {
              setLoading(true);
              load();
            }}
          >
            <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
            Actualiser
          </Button>
        </div>

        <div className="mt-4 flex flex-wrap items-center justify-between gap-3">
          <div className="inline-flex flex-wrap rounded-lg border border-zinc-800 bg-surface-950/90 p-0.5">
            {FILTERS.map((entry) => (
              <button
                key={entry.id}
                type="button"
                aria-pressed={filter === entry.id}
                onClick={() => setFilter(entry.id)}
                className={`rounded-md px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer ${
                  filter === entry.id
                    ? "bg-indigo-600 text-white"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
              >
                {entry.label} ({counts[entry.id]})
              </button>
            ))}
          </div>
          <div className="relative w-full sm:w-72">
            <Search className="pointer-events-none absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-zinc-500" />
            <input
              type="search"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder="Filtrer par nom ou identifiant…"
              aria-label="Filtrer les extensions"
              className="h-9 w-full rounded-lg border border-zinc-800 bg-surface-950/90 pl-8 pr-3 text-xs text-zinc-200 placeholder:text-zinc-500 focus:border-indigo-500/70 focus:outline-none"
            />
          </div>
        </div>
      </Card>

      {banner ? (
        <div
          role="status"
          className={`flex items-start gap-2.5 rounded-xl border px-4 py-3 text-sm ${
            banner.ok
              ? "border-sky-500/35 bg-sky-500/10 text-sky-100"
              : "border-rose-500/35 bg-rose-500/10 text-rose-200"
          }`}
        >
          {banner.ok ? (
            <Info className="mt-0.5 h-4 w-4 shrink-0" />
          ) : (
            <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
          )}
          <span className="min-w-0 break-words">
            {privacyMode ? anonymizePathText(banner.text) : banner.text}
          </span>
        </div>
      ) : null}

      {error ? (
        <Card className="border-rose-500/35 bg-rose-500/10 p-4 text-sm text-rose-200">
          {privacyMode ? anonymizePathText(error) : error}
        </Card>
      ) : null}

      {loading && !report ? (
        <p className="py-12 text-center text-sm text-zinc-400">Lecture des extensions…</p>
      ) : null}

      {report && report.browsers.length === 0 ? (
        <EmptyState
          icon={Puzzle}
          title="Aucun navigateur pris en charge"
          description="Mokuro lit les extensions de Chrome, Edge, Brave, Opera, Firefox et Safari."
        />
      ) : null}

      {report?.browsers.map((browser) => {
        const total = report.extensions.filter((e) => e.browserId === browser.id).length;
        const shown = visible.filter((e) => e.browserId === browser.id);
        return (
          <Card key={browser.id} className="p-5">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <h3 className="text-sm font-semibold text-white">
                {browser.name}{" "}
                {browser.accessDenied ? null : (
                  <span className="font-normal text-zinc-500">
                    {total} extension{total > 1 ? "s" : ""}
                    {browser.profiles.length > 1 ? ` · ${browser.profiles.length} profils` : ""}
                  </span>
                )}
              </h3>
              <Button size="sm" variant="ghost" onClick={() => void manage(browser)}>
                <ExternalLink className="h-3.5 w-3.5" />
                Ouvrir {browser.name}
              </Button>
            </div>

            {browser.accessDenied ? (
              <p className="mt-3 flex items-start gap-2 rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-100">
                <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                Le système interdit à Mokuro de lire les données de ce navigateur : ses extensions
                sont inconnues. Sur Mac, activez Mokuro dans Réglages Système &gt; Confidentialité et
                sécurité &gt; Accès complet au disque, puis rouvrez Mokuro.
              </p>
            ) : shown.length === 0 ? (
              <p className="mt-3 text-xs text-zinc-500">
                {total === 0
                  ? "Aucune extension trouvée."
                  : "Aucune extension ne correspond aux filtres."}
              </p>
            ) : (
              <ul className="mt-3 divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/70 bg-surface-950/40">
                {shown.map((extension) => (
                  <ExtensionRow
                    key={extension.key}
                    extension={extension}
                    profile={
                      browser.profiles.length > 1
                        ? profileLabel(browser, extension.profileId, privacyMode)
                        : null
                    }
                    onManage={() => void manage(browser, extension)}
                  />
                ))}
              </ul>
            )}
          </Card>
        );
      })}
    </div>
  );
}

interface ExtensionRowProps {
  extension: BrowserExtension;
  profile: string | null;
  onManage: () => void;
}

function ExtensionRow({ extension, profile, onManage }: ExtensionRowProps) {
  const { sensitive, others } = summarizePermissions(extension);
  const reasons = reasonsToCheck(extension);
  return (
    <li className="flex flex-wrap items-start justify-between gap-4 p-4">
      <div className="min-w-0 flex-1 space-y-2">
        <div className="flex flex-wrap items-center gap-2">
          <span className="min-w-0 break-words text-sm font-medium text-zinc-100">
            {extension.name}
          </span>
          {extension.version ? (
            <span className="text-xs text-zinc-500 tabular-nums">{extension.version}</span>
          ) : null}
          {extension.enabled === null ? (
            <Badge>État inconnu</Badge>
          ) : (
            <Badge tone={extension.enabled ? "emerald" : "neutral"}>
              {extension.enabled ? "Active" : "Désactivée"}
            </Badge>
          )}
          {profile ? <Badge tone="indigo">{profile}</Badge> : null}
          <Badge tone={reasons.length > 0 ? "amber" : "neutral"}>
            {extension.source === "app" && extension.provider
              ? `Fournie par ${extension.provider}`
              : SOURCE_LABELS[extension.source]}
          </Badge>
        </div>
        {extension.description ? (
          <p className="line-clamp-2 text-xs text-zinc-400">{extension.description}</p>
        ) : null}
        {reasons.map((reason) => (
          <p key={reason} className="text-xs text-amber-300/90">
            {reason}
          </p>
        ))}
        {sensitive.length > 0 ? (
          <div className="flex flex-wrap gap-1.5">
            {sensitive.map((label) => (
              <Badge key={label} tone="rose">
                {label}
              </Badge>
            ))}
          </div>
        ) : null}
        {!extension.permissionsKnown ? (
          <p className="text-xs text-zinc-500">Autorisations illisibles.</p>
        ) : others.length > 0 || extension.hosts.length > 0 ? (
          <details className="text-xs text-zinc-400">
            <summary className="cursor-pointer hover:text-zinc-200">Toutes les autorisations</summary>
            <ul className="mt-1.5 list-disc space-y-0.5 pl-5">
              {others.map((label) => (
                <li key={label}>{label}</li>
              ))}
            </ul>
            {extension.hosts.length > 0 ? (
              <p className="mt-1.5 break-all font-mono text-[11px] text-zinc-500">
                {extension.hosts.join("  ")}
                {extension.hostCount > extension.hosts.length
                  ? ` … et ${extension.hostCount - extension.hosts.length} de plus`
                  : ""}
              </p>
            ) : null}
          </details>
        ) : sensitive.length === 0 ? (
          <p className="text-xs text-zinc-500">Aucune autorisation particulière.</p>
        ) : null}
      </div>
      <Button size="sm" aria-label={`Gérer ${extension.name}`} onClick={onManage}>
        <ExternalLink className="h-3.5 w-3.5" />
        Gérer
      </Button>
    </li>
  );
}
