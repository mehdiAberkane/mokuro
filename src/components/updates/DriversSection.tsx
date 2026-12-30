import { useMemo, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  Cpu,
  ExternalLink,
  History,
  RefreshCw,
  Search,
  ShieldAlert,
  ShieldCheck,
} from "lucide-react";
import type { DriversInventoryReport, DriverUpdatesReport } from "../../types/inventory";
import {
  checkDriverUpdates,
  createRestorePoint,
  listInstalledDrivers,
  openWindowsUpdateOptional,
} from "../../services/inventoryService";
import { useSessionState } from "../../hooks/useSessionState";
import { formatBytes } from "../../utils/format";
import { anonymizePathText } from "../../utils/privacy";
import { appendActivityEntry } from "../../utils/activityJournal";
import { Card } from "../ui/Card";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { EmptyState } from "../ui/EmptyState";

interface DriversSectionProps {
  privacyMode: boolean;
}

export function DriversSection({ privacyMode }: DriversSectionProps) {
  const [inventory, setInventory] = useSessionState<DriversInventoryReport | null>(
    "drivers.inventory",
    null,
  );
  const [updates, setUpdates] = useSessionState<DriverUpdatesReport | null>(
    "drivers.updates",
    null,
  );
  const [scanningDrivers, setScanningDrivers] = useState(false);
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [creatingRestore, setCreatingRestore] = useState(false);
  const [classFilter, setClassFilter] = useState("all");
  const [searchQuery, setSearchQuery] = useState("");
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const safe = (text: string) => (privacyMode ? anonymizePathText(text) : text);

  const handleScanInstalled = async () => {
    setScanningDrivers(true);
    setError(null);
    try {
      const report = await listInstalledDrivers();
      setInventory(report);
      if (report.error) {
        setError(safe(report.error));
      }
    } catch (err) {
      setError(safe(err instanceof Error ? err.message : String(err)));
    } finally {
      setScanningDrivers(false);
    }
  };

  const handleCheckUpdates = async () => {
    setCheckingUpdates(true);
    setError(null);
    setNotice(null);
    try {
      const report = await checkDriverUpdates();
      setUpdates(report);
      if (report.error) {
        setError(safe(report.error));
      } else if (report.updates.length === 0) {
        setNotice("Aucune mise à jour de pilote officielle en attente sur Windows Update.");
      }
    } catch (err) {
      setError(safe(err instanceof Error ? err.message : String(err)));
    } finally {
      setCheckingUpdates(false);
    }
  };

  const handleOpenWindowsUpdate = async () => {
    setError(null);
    try {
      await openWindowsUpdateOptional();
    } catch (err) {
      setError(safe(err instanceof Error ? err.message : String(err)));
    }
  };

  const handleCreateRestorePoint = async () => {
    setCreatingRestore(true);
    setError(null);
    setNotice(null);
    const label = "Avant mise à jour pilotes (Mokuro)";
    try {
      const res = await createRestorePoint(label);
      setNotice(res.message);
      appendActivityEntry({
        category: "restore_point",
        title: `Point de restauration créé : ${label}`,
        detail: res.message,
        status: "done",
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setError(safe(msg));
      appendActivityEntry({
        category: "restore_point",
        title: `Création de point de restauration : ${label}`,
        status: "failed",
        error: msg,
      });
    } finally {
      setCreatingRestore(false);
    }
  };

  const classes = useMemo(() => {
    if (!inventory) return [];
    return Array.from(new Set(inventory.drivers.map((d) => d.deviceClass))).sort((a, b) =>
      a.localeCompare(b, "fr"),
    );
  }, [inventory]);

  const filteredDrivers = useMemo(() => {
    if (!inventory) return [];
    const needle = searchQuery.trim().toLowerCase();
    return inventory.drivers.filter((driver) => {
      if (classFilter !== "all" && driver.deviceClass !== classFilter) return false;
      if (needle.length > 0) {
        const hay = `${driver.deviceName} ${driver.deviceClass} ${driver.manufacturer} ${driver.driverVersion} ${driver.signer ?? ""}`.toLowerCase();
        if (!hay.includes(needle)) return false;
      }
      return true;
    });
  }, [inventory, classFilter, searchQuery]);

  return (
    <div className="space-y-6">
      {/* En-tête & garde-fous officiels */}
      <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="space-y-1">
            <h2 className="flex items-center gap-2 text-base font-semibold text-white">
              <Cpu className="h-4 w-4 text-indigo-400" />
              Pilotes matériels &amp; Windows Update (WHQL)
            </h2>
            <p className="text-xs text-zinc-400">
              Inventorie vos pilotes installés via{" "}
              <code className="font-mono text-zinc-300">Win32_PnPSignedDriver</code> et recherche
              exclusivement les mises à jour signées officielles dans{" "}
              <strong>Windows Update</strong> (jamais de bases tierces non officielles).
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              variant="secondary"
              size="sm"
              disabled={checkingUpdates || scanningDrivers}
              onClick={() => void handleOpenWindowsUpdate()}
            >
              <ExternalLink className="h-3.5 w-3.5" />
              Windows Update (Mises à jour facultatives)
            </Button>
            <Button
              variant="primary"
              size="sm"
              disabled={checkingUpdates}
              onClick={() => void handleCheckUpdates()}
            >
              <RefreshCw className={`h-3.5 w-3.5 ${checkingUpdates ? "animate-spin" : ""}`} />
              {checkingUpdates ? "Recherche Windows Update…" : "Vérifier les pilotes (Windows Update)"}
            </Button>
          </div>
        </div>

        {/* Recommandation point de restauration (MOK-78) */}
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-indigo-500/30 bg-indigo-500/10 px-4 py-3 text-xs text-indigo-100">
          <div className="flex items-start gap-2 min-w-0 flex-1">
            <ShieldCheck className="mt-0.5 h-4 w-4 shrink-0 text-indigo-400" />
            <p>
              <strong>Conseil sécurité :</strong> créez un point de restauration système avant
              d&apos;installer une mise à jour de pilote matériel afin de pouvoir revenir en arrière
              facilement.
            </p>
          </div>
          <Button
            variant="secondary"
            size="sm"
            disabled={creatingRestore}
            onClick={() => void handleCreateRestorePoint()}
          >
            <History className={`h-3.5 w-3.5 ${creatingRestore ? "animate-spin" : ""}`} />
            {creatingRestore ? "Création…" : "Créer un point de restauration (UAC)"}
          </Button>
        </div>

        {notice ? (
          <div className="flex items-center gap-2 rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-4 py-2.5 text-xs text-emerald-100">
            <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-400" />
            <span>{notice}</span>
          </div>
        ) : null}

        {error ? (
          <div className="flex items-start gap-2 rounded-xl border border-rose-500/35 bg-rose-500/10 px-4 py-2.5 text-xs text-rose-100">
            <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-rose-400" />
            <span>{error}</span>
          </div>
        ) : null}
      </Card>

      {/* Mises à jour officielles Windows Update détectées */}
      {updates ? (
        <Card className="p-5 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h3 className="text-sm font-semibold text-white">
              Mises à jour de pilotes disponibles (Windows Update)
            </h3>
            <Badge tone={updates.updates.length > 0 ? "amber" : "emerald"}>
              {updates.updates.length} mise(s) à jour
            </Badge>
          </div>

          {updates.updates.length === 0 ? (
            <p className="text-xs text-zinc-400">
              Vos pilotes matériels sont à jour selon Windows Update.
            </p>
          ) : (
            <div className="divide-y divide-zinc-800/70 rounded-xl border border-zinc-800/80 bg-surface-950/50">
              {updates.updates.map((upd) => (
                <div
                  key={upd.updateId}
                  className="flex flex-wrap items-center justify-between gap-3 p-3.5 text-xs"
                >
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="font-medium text-zinc-100">{upd.title}</span>
                      <Badge tone="sky">{upd.driverClass}</Badge>
                      {upd.isMandatory ? <Badge tone="amber">Recommandé</Badge> : <Badge tone="neutral">Facultatif</Badge>}
                    </div>
                    <p className="text-zinc-400">
                      {upd.driverManufacturer}
                      {upd.driverModel ? ` · ${upd.driverModel}` : ""}
                      {upd.driverVerDate ? ` · Date : ${upd.driverVerDate}` : ""}
                      {upd.maxDownloadBytes > 0 ? ` · ~${formatBytes(upd.maxDownloadBytes)}` : ""}
                    </p>
                  </div>
                  <Button
                    variant="primary"
                    size="sm"
                    onClick={() => void handleOpenWindowsUpdate()}
                  >
                    <ExternalLink className="h-3.5 w-3.5" />
                    Installer via Windows Update
                  </Button>
                </div>
              ))}
            </div>
          )}
        </Card>
      ) : null}

      {/* Inventaire des pilotes installés */}
      <Card className="p-5 space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h3 className="text-sm font-semibold text-white">Pilotes matériels installés</h3>
            <p className="text-xs text-zinc-400">
              Liste en lecture seule des périphériques et pilotes signés enregistrés sur ce PC.
            </p>
          </div>
          <Button
            variant="secondary"
            size="sm"
            disabled={scanningDrivers}
            onClick={() => void handleScanInstalled()}
          >
            <RefreshCw className={`h-3.5 w-3.5 ${scanningDrivers ? "animate-spin" : ""}`} />
            {scanningDrivers
              ? "Lecture des pilotes…"
              : inventory
                ? "Actualiser l'inventaire"
                : "Scanner les pilotes installés"}
          </Button>
        </div>

        {!inventory ? (
          <EmptyState
            icon={Cpu}
            title="Inventaire des pilotes non encore lancé"
            description="Cliquez sur « Scanner les pilotes installés » pour consulter la version, la date et la signature de chaque pilote matériel."
          />
        ) : (
          <>
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-800/80 bg-surface-950/50 p-3">
              <div className="flex flex-wrap items-center gap-2">
                <Badge tone="neutral">{inventory.totalCount} pilote(s)</Badge>
                <Badge tone={inventory.unsignedCount > 0 ? "amber" : "emerald"}>
                  {inventory.unsignedCount > 0
                    ? `${inventory.unsignedCount} non signé(s)`
                    : "Tous signés"}
                </Badge>
                <select
                  aria-label="Filtrer par classe matérielle"
                  value={classFilter}
                  onChange={(e) => setClassFilter(e.target.value)}
                  className="h-8 rounded-lg border border-zinc-800 bg-surface-900 px-2.5 text-xs text-zinc-200 cursor-pointer"
                >
                  <option value="all">Toutes les classes</option>
                  {classes.map((cls) => (
                    <option key={cls} value={cls}>
                      {cls}
                    </option>
                  ))}
                </select>
              </div>
              <div className="relative min-w-[200px] flex-1 max-w-xs">
                <Search className="pointer-events-none absolute left-2.5 top-2 h-3.5 w-3.5 text-zinc-500" />
                <input
                  type="search"
                  aria-label="Rechercher un pilote"
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                  placeholder="Rechercher un périphérique ou fabricant…"
                  className="h-8 w-full rounded-lg border border-zinc-800 bg-surface-900 pl-8 pr-3 text-xs text-zinc-200 placeholder:text-zinc-500"
                />
              </div>
            </div>

            <div className="overflow-x-auto rounded-xl border border-zinc-800/80">
              <table className="w-full text-left text-xs">
                <thead className="border-b border-zinc-800 bg-surface-900/90 text-[11px] uppercase tracking-wider text-zinc-500">
                  <tr>
                    <th className="px-3 py-2.5">Périphérique</th>
                    <th className="px-3 py-2.5">Classe</th>
                    <th className="px-3 py-2.5">Fabricant</th>
                    <th className="px-3 py-2.5">Version</th>
                    <th className="px-3 py-2.5">Date</th>
                    <th className="px-3 py-2.5">Signature</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-zinc-800/60 bg-surface-950/40">
                  {filteredDrivers.map((driver, index) => (
                    <tr key={`${driver.deviceName}-${driver.driverVersion}-${index}`}>
                      <td className="px-3 py-2 font-medium text-zinc-100">{driver.deviceName}</td>
                      <td className="whitespace-nowrap px-3 py-2">
                        <Badge tone="neutral">{driver.deviceClass}</Badge>
                      </td>
                      <td className="px-3 py-2 text-zinc-300">{driver.manufacturer}</td>
                      <td className="whitespace-nowrap px-3 py-2 font-mono text-[11px] text-zinc-300">
                        {driver.driverVersion}
                      </td>
                      <td className="whitespace-nowrap px-3 py-2 tabular-nums text-zinc-400">
                        {driver.driverDate ?? "—"}
                      </td>
                      <td className="whitespace-nowrap px-3 py-2">
                        {driver.isSigned ? (
                          <Badge tone="emerald">Signé</Badge>
                        ) : (
                          <Badge tone="amber" className="gap-1">
                            <AlertTriangle className="h-3 w-3" />
                            Non signé
                          </Badge>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </>
        )}
      </Card>
    </div>
  );
}
