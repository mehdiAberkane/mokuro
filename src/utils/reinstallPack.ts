import type { InstalledItem, ItemKind } from "../types/inventory";
import { looksLikeBrewfile, parseBrewfile } from "./brewfile";
import { compareText } from "./collator";
import { normalizeAnnotation, type ItemAnnotations } from "./itemAnnotations";
import { anonymizePathText } from "./privacy";

export const WINGET_SCHEMA_URL = "https://aka.ms/winget-packages.schema.2.0.json";
export const MOKURO_PACK_FORMAT = "mokuro-reinstall-pack" as const;
const MAX_IMPORT_BYTES = 10 * 1024 * 1024;
/** Bien au-delà d'un PC réel (quelques centaines d'éléments) ; garde l'affichage fluide. */
export const MAX_IMPORT_ITEMS = 5_000;
const VALID_WINGET_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._+-]{1,127}$/;

export interface MokuroPackItem {
  name: string;
  publisher: string | null;
  version: string | null;
  kind: ItemKind;
  source: string | null;
  wingetId: string | null;
  steamAppId: number | null;
  /** Note personnelle, chemins de profil masqués. Absente si vide. */
  note?: string;
  /** Étiquettes personnelles. Absentes si aucune. */
  tags?: string[];
}

export interface MokuroPackManifest {
  format: typeof MOKURO_PACK_FORMAT;
  schemaVersion: 1;
  exportedAt: string;
  label: string;
  itemCount: number;
  items: MokuroPackItem[];
}

export interface WingetPackageRef {
  packageIdentifier: string;
  source?: string;
}

export interface WingetImportSourceBlock {
  Packages: Array<{ PackageIdentifier: string }>;
  SourceDetails: {
    Argument: string;
    Identifier: string;
    Name: string;
    Type: string;
  };
}

export interface WingetImportManifest {
  $schema: string;
  CreationDate: string;
  Sources: WingetImportSourceBlock[];
}

export type ImportedManifestFormat = "mokuro-pack" | "mokuro-inventory" | "winget-import" | "brewfile";

export interface ImportedManifest {
  format: ImportedManifestFormat;
  label: string;
  exportedAt: string | null;
  items: MokuroPackItem[];
  /** Texte d'origine d'un Brewfile et lignes à relire avant de le lancer. */
  brewfile?: { content: string; unknownLines: string[] };
}

export interface VersionDiffEntry {
  name: string;
  publisher: string | null;
  kind: ItemKind;
  wingetId: string | null;
  localVersion: string;
  remoteVersion: string;
  localItemId: string;
}

export interface MatchingEntry {
  name: string;
  version: string | null;
  kind: ItemKind;
  wingetId: string | null;
  localItemId: string;
}

export interface PcDiffReport {
  remoteLabel: string;
  remoteFormat: ImportedManifestFormat;
  missingLocally: MokuroPackItem[];
  versionDiffs: VersionDiffEntry[];
  onlyLocal: MokuroPackItem[];
  matching: MatchingEntry[];
}

const SOURCE_DETAILS: Record<string, WingetImportSourceBlock["SourceDetails"]> = {
  winget: {
    Argument: "https://cdn.winget.microsoft.com/cache",
    Identifier: "Microsoft.Winget.Source_8wekyb3d8bbwe",
    Name: "winget",
    Type: "Microsoft.PreIndexed.Package",
  },
  msstore: {
    Argument: "https://storeedgefd.dsx.mp.microsoft.com/v9.0",
    Identifier: "StoreEdgeFD",
    Name: "msstore",
    Type: "Microsoft.Rest",
  },
};

export function isValidWingetId(value: string): boolean {
  return VALID_WINGET_ID_RE.test(value.trim());
}

/**
 * Normalise un nom de logiciel pour le croisement inter-machines en conservant les préfixes
 * alphanumériques liés par tiret (ex. "7-Zip 24.08 (x64 edition)" -> "7zip").
 */
export function normalizeCompareKey(raw: string): string {
  const words = raw.split(/[\s()[\],]+/);
  const parts: string[] = [];
  for (const word of words) {
    const trimmed = word.trim();
    if (!trimmed) continue;
    if (/^[vV]?\d+(?:\.\d+)*$/.test(trimmed)) continue;
    const alnum = trimmed.replace(/[^A-Za-z0-9]/g, "").toLowerCase();
    if (
      !alnum ||
      alnum === "x64" ||
      alnum === "x86" ||
      alnum === "64bit" ||
      alnum === "32bit" ||
      alnum === "bit" ||
      alnum === "edition" ||
      alnum === "user" ||
      alnum === "installer"
    ) {
      continue;
    }
    parts.push(alnum);
  }
  return parts.join("");
}

export function normalizeVersionForCompare(version: string | null | undefined): string | null {
  if (!version) return null;
  const cleaned = version.trim().replace(/^v(?=\d)/i, "");
  return cleaned.length > 0 ? cleaned : null;
}

/**
 * Convertit un élément Mokuro en entrée de pack strictement anonymisée
 * (aucun chemin local, aucune commande de désinstallation ni entrée de démarrage).
 */
export function toMokuroPackItem(
  item: InstalledItem,
  wingetByItemId: Record<string, string>,
  annotations: ItemAnnotations = {},
): MokuroPackItem {
  const annotation = annotations[item.id];
  const note = annotation?.note.trim() ? anonymizePathText(annotation.note.trim()) : null;
  const rawWinget = wingetByItemId[item.id];
  const wingetId = rawWinget && isValidWingetId(rawWinget) ? rawWinget.trim() : null;
  return {
    name: item.name.trim(),
    publisher: item.publisher ? item.publisher.trim() : null,
    version: item.version ? item.version.trim() : null,
    kind: item.kind,
    source: item.source,
    wingetId,
    steamAppId: item.steamAppId ?? null,
    ...(note ? { note } : {}),
    ...(annotation?.tags.length ? { tags: [...annotation.tags] } : {}),
  };
}

/**
 * Génère un manifeste JSON Mokuro anonymisé (sans aucun chemin disque personnel).
 */
export function buildMokuroPackManifest(
  selectedItems: InstalledItem[],
  wingetByItemId: Record<string, string>,
  label = "Pack PC Mokuro",
  now: Date = new Date(),
  annotations: ItemAnnotations = {},
): MokuroPackManifest {
  const sanitizedLabel = label.trim().slice(0, 80) || "Pack PC Mokuro";
  const items = selectedItems
    .map((item) => toMokuroPackItem(item, wingetByItemId, annotations))
    .sort((a, b) => compareText(a.name, b.name));

  return {
    format: MOKURO_PACK_FORMAT,
    schemaVersion: 1,
    exportedAt: now.toISOString(),
    label: sanitizedLabel,
    itemCount: items.length,
    items,
  };
}

/**
 * Génère un manifeste officiel compatible `winget import -i <fichier.json>` (schéma 2.0).
 */
export function buildWingetImportManifest(
  packages: WingetPackageRef[],
  now: Date = new Date(),
): WingetImportManifest {
  const bySource = new Map<string, Map<string, string>>();

  for (const pkg of packages) {
    const id = pkg.packageIdentifier.trim();
    if (!isValidWingetId(id)) continue;
    const srcName = (pkg.source ?? "winget").trim().toLowerCase() || "winget";
    const key = id.toLowerCase();
    let bucket = bySource.get(srcName);
    if (!bucket) {
      bucket = new Map<string, string>();
      bySource.set(srcName, bucket);
    }
    if (!bucket.has(key)) {
      bucket.set(key, id);
    }
  }

  const orderedSources = Array.from(bySource.entries()).sort(([a], [b]) => {
    if (a === "winget") return -1;
    if (b === "winget") return 1;
    return a.localeCompare(b);
  });

  const Sources: WingetImportSourceBlock[] = orderedSources.map(([srcName, bucket]) => {
    const details = SOURCE_DETAILS[srcName] ?? {
      Argument: "https://cdn.winget.microsoft.com/cache",
      Identifier: srcName,
      Name: srcName,
      Type: "Microsoft.PreIndexed.Package",
    };

    const sortedIds = Array.from(bucket.values()).sort((a, b) =>
      a.toLowerCase().localeCompare(b.toLowerCase()),
    );

    return {
      Packages: sortedIds.map((PackageIdentifier) => ({ PackageIdentifier })),
      SourceDetails: details,
    };
  });

  return {
    $schema: WINGET_SCHEMA_URL,
    CreationDate: now.toISOString(),
    Sources,
  };
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function asNonEmptyString(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : null;
}

function parseItemKind(value: unknown): ItemKind {
  return value === "game" ? "game" : "program";
}

/** Refuse un import trop gros. À appeler sur `file.size`, avant de lire le fichier. */
export function assertImportSize(size: number): void {
  if (size > MAX_IMPORT_BYTES) {
    throw new Error("Le fichier importé dépasse la taille maximale autorisée (10 Mo).");
  }
}

function assertImportItemCount(count: number): void {
  if (count > MAX_IMPORT_ITEMS) {
    throw new Error(
      `Le manifeste contient trop d'éléments (${MAX_IMPORT_ITEMS} au maximum).`,
    );
  }
}

/**
 * Attribue à chaque ligne une clé unique qui ne dépend pas du filtre affiché : deux lignes
 * de même identité sont départagées par leur rang dans la liste complète.
 */
export function stableRowKeys<T extends object>(
  rows: readonly T[],
  identity: (row: T) => string,
): Map<T, string> {
  const seen = new Map<string, number>();
  const keys = new Map<T, string>();
  for (const row of rows) {
    const base = identity(row);
    const rank = seen.get(base) ?? 0;
    seen.set(base, rank + 1);
    keys.set(row, `${base}#${rank}`);
  }
  return keys;
}

/**
 * Parse un fichier JSON importé pour le comparateur inter-machines (« PC Diff »).
 * Accepte :
 * 1. Un manifeste Pack Mokuro (`format: "mokuro-reinstall-pack"`),
 * 2. Un export d'inventaire anonymisé Mokuro (`{ items: [...] }`),
 * 3. Un manifeste officiel `winget export` / `winget import` (`{ Sources: [...] }`).
 */
/** Note et étiquettes d'une entrée importée, validées comme celles saisies ici. */
function annotationFields(entry: Record<string, unknown>): Pick<MokuroPackItem, "note" | "tags"> {
  const annotation = normalizeAnnotation({ note: entry.note, tags: entry.tags });
  if (!annotation) return {};
  return {
    ...(annotation.note.trim() ? { note: annotation.note.trim() } : {}),
    ...(annotation.tags.length ? { tags: annotation.tags } : {}),
  };
}

function importBrewfile(content: string): ImportedManifest {
  const { entries, unknownLines } = parseBrewfile(content);
  assertImportItemCount(entries.length);
  const items = entries
    .filter((entry) => entry.kind !== "tap")
    .map((entry): MokuroPackItem => {
      // `utilisateur/tap/outil` est inventorié ici sous le nom `outil`.
      const name = entry.kind === "mas" ? entry.name : (entry.name.split("/").pop() ?? entry.name);
      return {
        name,
        publisher: null,
        version: null,
        kind: "program",
        source: {
          brew: "homebrew_formula",
          cask: "homebrew_cask",
          mas: "mac_app_store",
          tap: null,
        }[entry.kind],
        wingetId: entry.kind !== "mas" && isValidWingetId(name) ? name : null,
        steamAppId: null,
      };
    });
  if (items.length === 0) throw new Error("Aucun paquet reconnu dans ce Brewfile.");
  return {
    format: "brewfile",
    label: "Autre Mac (Brewfile)",
    exportedAt: null,
    items,
    brewfile: { content, unknownLines },
  };
}

export function parseImportedManifest(rawJson: string): ImportedManifest {
  assertImportSize(rawJson.length);

  const cleaned = rawJson.replace(/^\uFEFF/, "").trim();
  if (!cleaned) {
    throw new Error("Le fichier JSON est vide.");
  }

  if (looksLikeBrewfile(cleaned)) return importBrewfile(cleaned);

  let parsed: unknown;
  try {
    parsed = JSON.parse(cleaned);
  } catch {
    throw new Error("Format JSON invalide : impossible de lire le manifeste.");
  }

  const root = asRecord(parsed);
  if (!root) {
    throw new Error("Le manifeste JSON doit être un objet.");
  }

  // Format 1 & 2 : Pack Mokuro ou export d'inventaire Mokuro
  if (Array.isArray(root.items)) {
    const isPack = root.format === MOKURO_PACK_FORMAT;
    assertImportItemCount(root.items.length);
    const items: MokuroPackItem[] = [];
    for (const rawEntry of root.items) {
      const entry = asRecord(rawEntry);
      if (!entry) continue;
      const name = asNonEmptyString(entry.name);
      if (!name) continue;
      const rawWinget = asNonEmptyString(entry.wingetId);
      const wingetId = rawWinget && isValidWingetId(rawWinget) ? rawWinget : null;
      const steamAppId =
        typeof entry.steamAppId === "number" && Number.isInteger(entry.steamAppId)
          ? entry.steamAppId
          : null;

      items.push({
        name,
        publisher: asNonEmptyString(entry.publisher),
        version: asNonEmptyString(entry.version),
        kind: parseItemKind(entry.kind),
        source: asNonEmptyString(entry.source),
        wingetId,
        steamAppId,
        ...annotationFields(entry),
      });
    }

    if (items.length === 0) {
      throw new Error("Aucun logiciel valide trouvé dans ce manifeste Mokuro.");
    }

    return {
      format: isPack ? "mokuro-pack" : "mokuro-inventory",
      label: asNonEmptyString(root.label) ?? "Autre PC (Mokuro)",
      exportedAt: asNonEmptyString(root.exportedAt),
      items,
    };
  }

  // Format 3 : Manifeste officiel winget export / import
  if (Array.isArray(root.Sources)) {
    const seen = new Set<string>();
    const items: MokuroPackItem[] = [];
    let packageCount = 0;

    for (const rawSource of root.Sources) {
      const srcObj = asRecord(rawSource);
      if (!srcObj || !Array.isArray(srcObj.Packages)) continue;
      packageCount += srcObj.Packages.length;
      assertImportItemCount(packageCount);
      const details = asRecord(srcObj.SourceDetails);
      const sourceName = asNonEmptyString(details?.Name) ?? "winget";

      for (const rawPkg of srcObj.Packages) {
        const pkgObj = asRecord(rawPkg);
        if (!pkgObj) continue;
        const pkgId = asNonEmptyString(pkgObj.PackageIdentifier);
        if (!pkgId || !isValidWingetId(pkgId)) continue;
        const key = pkgId.toLowerCase();
        if (seen.has(key)) continue;
        seen.add(key);

        const parts = pkgId.split(".");
        const displayName = parts.length > 1 ? parts[parts.length - 1] : pkgId;
        const publisher = parts.length > 1 ? parts[0] : null;
        const version = asNonEmptyString(pkgObj.Version);

        items.push({
          name: displayName,
          publisher,
          version,
          kind: "program",
          source: sourceName,
          wingetId: pkgId,
          steamAppId: null,
        });
      }
    }

    if (items.length === 0) {
      throw new Error("Aucun paquet winget valide trouvé dans ce manifeste.");
    }

    return {
      format: "winget-import",
      label: "Autre PC (manifeste winget)",
      exportedAt: asNonEmptyString(root.CreationDate),
      items,
    };
  }

  throw new Error(
    "Format non reconnu : importez un Pack Mokuro (.json), un export anonymisé Mokuro ou un manifeste winget.",
  );
}

/**
 * Compare l'inventaire du PC actuel avec un manifeste distant (« PC Diff »).
 */
export function compareInventories(
  localItems: InstalledItem[],
  localWingetByItemId: Record<string, string>,
  remote: ImportedManifest,
): PcDiffReport {
  const localByWinget = new Map<string, InstalledItem>();
  const localBySteam = new Map<number, InstalledItem>();
  const localByKey = new Map<string, InstalledItem>();

  for (const item of localItems) {
    const wid = localWingetByItemId[item.id];
    if (wid && isValidWingetId(wid)) {
      const wKey = wid.trim().toLowerCase();
      if (!localByWinget.has(wKey)) {
        localByWinget.set(wKey, item);
      }
    }
    if (item.steamAppId !== null && item.steamAppId !== undefined) {
      if (!localBySteam.has(item.steamAppId)) {
        localBySteam.set(item.steamAppId, item);
      }
    }
    const nKey = normalizeCompareKey(item.name);
    if (nKey.length >= 3 && !localByKey.has(nKey)) {
      localByKey.set(nKey, item);
    }
  }

  const matchedLocalIds = new Set<string>();
  const missingLocally: MokuroPackItem[] = [];
  const versionDiffs: VersionDiffEntry[] = [];
  const matching: MatchingEntry[] = [];

  for (const remoteItem of remote.items) {
    let localMatch: InstalledItem | undefined;

    if (remoteItem.wingetId) {
      localMatch = localByWinget.get(remoteItem.wingetId.toLowerCase());
    }
    if (!localMatch && remoteItem.steamAppId !== null) {
      localMatch = localBySteam.get(remoteItem.steamAppId);
    }
    if (!localMatch) {
      const rKey = normalizeCompareKey(remoteItem.name);
      if (rKey.length >= 3) {
        localMatch = localByKey.get(rKey);
      }
      if (!localMatch && remoteItem.wingetId) {
        const tail = remoteItem.wingetId.split(".").pop() ?? "";
        const tailKey = normalizeCompareKey(tail);
        if (tailKey.length >= 3) {
          localMatch = localByKey.get(tailKey);
        }
      }
    }

    if (!localMatch) {
      missingLocally.push(remoteItem);
      continue;
    }

    matchedLocalIds.add(localMatch.id);
    const localVer = normalizeVersionForCompare(localMatch.version);
    const remoteVer = normalizeVersionForCompare(remoteItem.version);
    const resolvedWinget =
      remoteItem.wingetId ?? localWingetByItemId[localMatch.id] ?? null;

    if (localVer && remoteVer && localVer.toLowerCase() !== remoteVer.toLowerCase()) {
      versionDiffs.push({
        name: localMatch.name,
        publisher: localMatch.publisher ?? remoteItem.publisher,
        kind: localMatch.kind,
        wingetId: resolvedWinget,
        localVersion: localVer,
        remoteVersion: remoteVer,
        localItemId: localMatch.id,
      });
    } else {
      matching.push({
        name: localMatch.name,
        version: localVer ?? remoteVer,
        kind: localMatch.kind,
        wingetId: resolvedWinget,
        localItemId: localMatch.id,
      });
    }
  }

  const onlyLocal = localItems
    .filter((item) => !matchedLocalIds.has(item.id))
    .map((item) => toMokuroPackItem(item, localWingetByItemId))
    .sort((a, b) => compareText(a.name, b.name));

  missingLocally.sort((a, b) => compareText(a.name, b.name));
  versionDiffs.sort((a, b) => compareText(a.name, b.name));
  matching.sort((a, b) => compareText(a.name, b.name));

  return {
    remoteLabel: remote.label,
    remoteFormat: remote.format,
    missingLocally,
    versionDiffs,
    onlyLocal,
    matching,
  };
}
