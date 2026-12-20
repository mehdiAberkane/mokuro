import type { InstalledItem } from "../types/inventory";

/**
 * Détecte `<X>:\Users\<Nom>` et `<X>:/Users/<Nom>` (y compris les noms de compte contenant
 * des espaces comme `Jean Dupont`), en excluant `Public` et `Default`.
 */
const WINDOWS_USER_PATH_RE =
  /[A-Za-z]:[\\/]Users[\\/](?!(?:Public|Default)(?:[\\/]|"|'|\s|,|$))[^\\/'"\r\n,]+(?:[\\/]AppData[\\/](?:Local|Roaming)(?=[\\/]|"|'|\s|,|$))?/gi;

/** `/Users/<nom>` (profil macOS) en début de chemin, hors dossier partagé `Shared`. */
const MAC_USER_PATH_RE = /(^|[\s"'=,(])\/Users\/(?!Shared(?:[/"'\s,)]|$))[^/"'\s,)]+/g;

export function anonymizePathText(input: string): string {
  return anonymizeWindowsUserPaths(input).replace(
    MAC_USER_PATH_RE,
    (_match, before: string) => `${before}~`,
  );
}

function anonymizeWindowsUserPaths(input: string): string {
  return input.replace(WINDOWS_USER_PATH_RE, (match) => {
    const normalized = match.replace(/\//g, "\\").toLowerCase();
    if (normalized.endsWith("\\appdata\\local")) {
      return "%LOCALAPPDATA%";
    }
    if (normalized.endsWith("\\appdata\\roaming")) {
      return "%APPDATA%";
    }
    return "%USERPROFILE%";
  });
}

const anonymizedItems = new WeakMap<InstalledItem, InstalledItem>();

/**
 * Anonymise une liste en réutilisant le résultat de chaque élément inchangé : un lot de
 * tailles ne retraite que les éléments qu'il modifie, et les lignes inchangées gardent la
 * même référence.
 */
export function anonymizeInstalledItems(items: InstalledItem[]): InstalledItem[] {
  return items.map((item) => {
    let result = anonymizedItems.get(item);
    if (!result) {
      result = anonymizeInstalledItem(item);
      anonymizedItems.set(item, result);
    }
    return result;
  });
}

export function anonymizeInstalledItem(item: InstalledItem): InstalledItem {
  return {
    ...item,
    id: anonymizePathText(item.id),
    installLocation: item.installLocation ? anonymizePathText(item.installLocation) : null,
    uninstallString: item.uninstallString ? anonymizePathText(item.uninstallString) : null,
    displayIcon: item.displayIcon ? anonymizePathText(item.displayIcon) : null,
    startupEntries: item.startupEntries?.map((entry) => ({
      ...entry,
      name: anonymizePathText(entry.name),
      command: anonymizePathText(entry.command),
    })),
  };
}

/** Variante dédiée à l'export JSON : retire aussi `iconCachePath` (chemin sous `%LOCALAPPDATA%`). */
export function anonymizeItemForExport(item: InstalledItem): InstalledItem {
  const safe = anonymizeInstalledItem(item);
  return {
    ...safe,
    iconCachePath: null,
  };
}
