import type { InstalledItem } from "../types/inventory";

const WINDOWS_USER_PATH_RE =
  /[A-Za-z]:\\Users\\(?!(?:Public|Default)(?:\\|\/|"|\s|,|$))[^\\/"\s,]+(?:\\AppData\\(?:Local|Roaming)(?=\\|\/|"|\s|,|$))?/gi;

export function anonymizePathText(input: string): string {
  return input.replace(WINDOWS_USER_PATH_RE, (match) => {
    const lower = match.toLowerCase();
    if (lower.endsWith("\\appdata\\local")) {
      return "%LOCALAPPDATA%";
    }
    if (lower.endsWith("\\appdata\\roaming")) {
      return "%APPDATA%";
    }
    return "%USERPROFILE%";
  });
}

export function anonymizeInstalledItem(item: InstalledItem): InstalledItem {
  return {
    ...item,
    installLocation: item.installLocation ? anonymizePathText(item.installLocation) : null,
    uninstallString: item.uninstallString ? anonymizePathText(item.uninstallString) : null,
    displayIcon: item.displayIcon ? anonymizePathText(item.displayIcon) : null,
    startupEntries: item.startupEntries?.map((entry) => ({
      ...entry,
      command: anonymizePathText(entry.command),
    })),
  };
}
