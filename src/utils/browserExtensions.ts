import type {
  BrowserExtension,
  BrowserExtensionsReport,
  ExtensionBrowser,
  ExtensionSource,
} from "../types/inventory";

export type ExtensionFilter = "all" | "sensitive" | "check" | "disabled";

export const SOURCE_LABELS: Record<ExtensionSource, string> = {
  store: "Boutique officielle",
  outside_store: "Hors boutique",
  external: "Ajoutée par un autre programme",
  policy: "Imposée par une organisation",
  unpacked: "Chargée à la main",
  app: "Fournie par une application",
  unknown: "Origine inconnue",
};

/** Autorisations qui donnent accès à des données personnelles ou au contrôle du navigateur. */
const SENSITIVE_PERMISSIONS = new Map(Object.entries({
  clipboardRead: "Lit le presse-papiers",
  cookies: "Lit et modifie les cookies",
  debugger: "Contrôle les onglets (débogueur)",
  desktopCapture: "Peut capturer l'écran",
  history: "Lit et modifie l'historique",
  management: "Gère les autres extensions",
  nativeMessaging: "Communique avec un programme de l'ordinateur",
  privacy: "Modifie les réglages de confidentialité",
  proxy: "Modifie la connexion (proxy)",
  tabCapture: "Peut capturer le contenu des onglets",
  webRequestBlocking: "Bloque ou modifie les requêtes web",
}));

/** Autorisations utiles à connaître, moins intrusives. */
const OTHER_PERMISSIONS = new Map(Object.entries({
  activeTab: "Lit l'onglet actif quand vous l'utilisez",
  bookmarks: "Lit et modifie les favoris",
  browsingData: "Peut effacer les données de navigation",
  declarativeNetRequest: "Bloque des requêtes web",
  downloads: "Gère les téléchargements",
  geolocation: "Accède à la position",
  scripting: "Exécute des scripts sur les sites autorisés",
  tabs: "Voit l'adresse des onglets ouverts",
  topSites: "Lit les sites les plus visités",
  webNavigation: "Suit la navigation entre les pages",
  webRequest: "Observe les requêtes web",
}));

export interface PermissionSummary {
  sensitive: string[];
  others: string[];
}

export function summarizePermissions(extension: BrowserExtension): PermissionSummary {
  const sensitive = extension.allSites ? ["Lit et modifie tous les sites"] : [];
  const others: string[] = [];
  if (!extension.allSites && extension.hostCount > 0) {
    others.push(
      extension.hostCount === 1
        ? "Accède à 1 adresse de site"
        : `Accède à ${extension.hostCount} adresses de sites`,
    );
  }
  for (const permission of extension.permissions) {
    const label = SENSITIVE_PERMISSIONS.get(permission);
    if (label) sensitive.push(label);
    else others.push(OTHER_PERMISSIONS.get(permission) ?? permission);
  }
  return { sensitive, others };
}

/** Raisons factuelles de regarder l'extension de plus près ; vide si rien à signaler. */
export function reasonsToCheck(extension: BrowserExtension): string[] {
  const reasons: string[] = [];
  if (extension.source === "external") {
    reasons.push("Un autre programme de l'ordinateur l'a ajoutée au navigateur.");
  }
  if (extension.source === "outside_store") {
    reasons.push("Elle ne vient pas de la boutique officielle du navigateur.");
  }
  if (extension.source === "unpacked") {
    reasons.push("Elle a été chargée à la main, sans contrôle ni mise à jour par une boutique.");
  }
  if (extension.unsigned) {
    reasons.push("Elle n'a pas de signature valide de Mozilla.");
  }
  return reasons;
}

export function matchesFilter(extension: BrowserExtension, filter: ExtensionFilter): boolean {
  switch (filter) {
    case "sensitive":
      return summarizePermissions(extension).sensitive.length > 0;
    case "check":
      return reasonsToCheck(extension).length > 0;
    case "disabled":
      return extension.enabled === false;
    default:
      return true;
  }
}

export function matchesQuery(extension: BrowserExtension, query: string): boolean {
  const wanted = query.trim().toLowerCase();
  return (
    wanted === "" ||
    [extension.name, extension.extensionId, extension.provider ?? ""].some((text) =>
      text.toLowerCase().includes(wanted),
    )
  );
}

/** Le nom d'un profil est souvent celui d'une personne : masqué en mode confidentialité. */
export function profileLabel(
  browser: ExtensionBrowser,
  profileId: string,
  privacyMode: boolean,
): string {
  const index = browser.profiles.findIndex((profile) => profile.id === profileId);
  if (privacyMode || index < 0) return `Profil ${index + 1 || "inconnu"}`;
  return browser.profiles[index].name;
}

/** Page à coller dans la barre d'adresse ; les navigateurs Chromium ouvrent la fiche visée. */
export function managementAddress(
  browser: ExtensionBrowser,
  extension?: BrowserExtension,
): string | null {
  const page = browser.extensionsPage;
  if (!page || !extension || page.startsWith("about:")) return page;
  return `${page}/?id=${extension.extensionId}`;
}

export function countByFilter(
  report: BrowserExtensionsReport | null,
): Record<ExtensionFilter, number> {
  const extensions = report?.extensions ?? [];
  const count = (filter: ExtensionFilter) =>
    extensions.filter((extension) => matchesFilter(extension, filter)).length;
  return {
    all: extensions.length,
    sensitive: count("sensitive"),
    check: count("check"),
    disabled: count("disabled"),
  };
}
