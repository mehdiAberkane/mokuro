import type { InstalledItem } from "../types/inventory";
import type { StorageAnalytics } from "./storageAnalytics";
import { formatBytes, formatSizeSourceLabel, formatSourceLabel } from "./format";

/** Enregistre un texte comme fichier téléchargé par le WebView. */
export function downloadTextFile(filename: string, content: string, mimeType: string): void {
  const blob = new Blob([content], { type: `${mimeType};charset=utf-8` });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = filename;
  document.body.appendChild(anchor);
  anchor.click();
  document.body.removeChild(anchor);
  URL.revokeObjectURL(url);
}

/** Jour local `AAAA-MM-JJ`, pour nommer les fichiers. */
export function fileDateStamp(date = new Date()): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

const CSV_SEPARATOR = ";";

/**
 * Une cellule sûre pour un tableur : un nom de programme vient de l'extérieur, et une valeur
 * qui commence par `=`, `+`, `-`, `@` (ou une tabulation, un retour) serait lue comme formule.
 */
export function csvCell(value: string | number | null | undefined): string {
  if (value === null || value === undefined) return "";
  let text = String(value);
  if (typeof value === "string" && /^[=+\-@\t\r]/.test(text)) text = `'${text}`;
  return /[";\n\r]/.test(text) ? `"${text.replace(/"/g, '""')}"` : text;
}

const CSV_COLUMNS: Array<[string, (item: InstalledItem) => string | number | null]> = [
  ["Nom", (i) => i.name],
  ["Catégorie", (i) => (i.kind === "game" ? "Jeu" : "Logiciel")],
  ["Source", (i) => formatSourceLabel(i.source)],
  ["Éditeur", (i) => i.publisher],
  ["Version", (i) => i.version],
  ["Taille (octets)", (i) => i.sizeBytes],
  ["Taille", (i) => (i.sizeBytes === null ? null : formatBytes(i.sizeBytes))],
  ["Fiabilité de la taille", (i) => formatSizeSourceLabel(i.sizeSource)],
  ["Lecteur", (i) => i.drive],
  ["Installé le", (i) => i.installDate],
  ["Dernière utilisation", (i) => i.lastUsedAt],
];

/**
 * CSV des éléments donnés, dans leur ordre. Aucun chemin ni commande n'est exporté :
 * le fichier peut quitter la machine.
 * Point-virgule et BOM UTF-8 : ouverture directe dans un tableur réglé en français.
 */
export function inventoryToCsv(items: readonly InstalledItem[]): string {
  const lines = [
    CSV_COLUMNS.map(([header]) => csvCell(header)).join(CSV_SEPARATOR),
    ...items.map((item) => CSV_COLUMNS.map(([, pick]) => csvCell(pick(item))).join(CSV_SEPARATOR)),
  ];
  return `\uFEFF${lines.join("\r\n")}\r\n`;
}

/** Texte inerte en Markdown : ni lien, ni HTML, ni mise en forme, ni colonne de tableau. */
export function markdownText(text: string): string {
  return text
    .replace(/[\\`*_[\]#|!~]/g, (c) => `\\${c}`)
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/[\r\n]+/g, " ");
}

export interface ReportScope {
  kindLabel: string;
  driveLabel: string;
  dormantThresholdDays: number;
  generatedAt?: Date;
}

/**
 * Rapport Markdown lisible sans l'application : totaux par lecteur, plus gros éléments,
 * dormants. Il ne contient ni chemin ni commande.
 */
export function buildStorageReport(analytics: StorageAnalytics, scope: ReportScope): string {
  const date = (scope.generatedAt ?? new Date()).toLocaleString("fr-FR", {
    dateStyle: "long",
    timeStyle: "short",
  });
  const row = (cells: string[]) => `| ${cells.join(" | ")} |`;
  const lines: string[] = [
    "# Rapport de stockage Mokuro",
    "",
    `Généré le ${date}. Périmètre : ${markdownText(scope.kindLabel)}, ${markdownText(scope.driveLabel)}.`,
    "",
    `- Éléments : ${analytics.scopedCount} (${analytics.programsCount} logiciels, ${analytics.gamesCount} jeux)`,
    `- Espace occupé : ${formatBytes(analytics.scopedBytes)} (logiciels ${analytics.programsPercent} %, jeux ${analytics.gamesPercent} %)`,
    "",
    "## Par lecteur",
    "",
    row(["Lecteur", "Espace occupé", "Part", "Éléments"]),
    row(["---", "---:", "---:", "---:"]),
    ...analytics.allDrives.map((d) =>
      row([markdownText(d.drive), formatBytes(d.totalBytes), `${d.percent} %`, String(d.totalCount)]),
    ),
    "",
    "## Les plus volumineux",
    "",
  ];

  if (analytics.topHeaviest.length === 0) {
    lines.push("Aucune taille connue.");
  } else {
    lines.push(row(["Nom", "Taille", "Lecteur"]), row(["---", "---:", "---"]));
    for (const item of analytics.topHeaviest) {
      lines.push(row([markdownText(item.name), formatBytes(item.sizeBytes), markdownText(item.drive ?? "—")]));
    }
  }

  lines.push("", `## Dormants (non utilisés depuis ${scope.dormantThresholdDays} jours ou plus)`, "");
  if (analytics.dormantHeaviest.length === 0) {
    lines.push("Aucun élément dormant.");
  } else {
    lines.push(
      `${analytics.dormantTotalCount} élément(s), ${formatBytes(analytics.dormantTotalBytes)} au total. Les plus lourds :`,
      "",
      row(["Nom", "Taille", "Dernière utilisation"]),
      row(["---", "---:", "---"]),
    );
    for (const entry of analytics.dormantHeaviest) {
      lines.push(
        row([markdownText(entry.item.name), formatBytes(entry.item.sizeBytes), entry.lastUsedAt]),
      );
    }
  }

  if (analytics.unknownUsageTotalCount > 0) {
    lines.push(
      "",
      `Usage inconnu (non compté comme dormant) : ${analytics.unknownUsageTotalCount} élément(s), ${formatBytes(analytics.unknownUsageTotalBytes)}.`,
    );
  }
  return `${lines.join("\n")}\n`;
}
