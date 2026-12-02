import type { InstalledItem } from "../types/inventory";
import { formatBytes, formatSizeSourceLabel, formatSourceLabel } from "./format";
import { anonymizePathText } from "./privacy";

/**
 * Formate une fiche synthétique lisible d'un programme/jeu pour copie dans le presse-papiers.
 * Respecte automatiquement le mode confidentialité (masquage du profil Windows).
 */
export function formatItemSummary(item: InstalledItem, privacyMode = false): string {
  const safe = (text: string) => (privacyMode ? anonymizePathText(text) : text);

  const lines: string[] = [
    `Nom : ${item.name}`,
    `Catégorie : ${item.kind === "game" ? "Jeu vidéo" : "Logiciel"}`,
    `Source : ${formatSourceLabel(item.source)}`,
  ];

  if (item.publisher) {
    lines.push(`Éditeur : ${item.publisher}`);
  }
  if (item.version) {
    lines.push(`Version : ${item.version}`);
  }
  lines.push(
    `Taille : ${formatBytes(item.sizeBytes)} (${formatSizeSourceLabel(item.sizeSource)})`,
  );
  if (item.drive) {
    lines.push(`Disque : ${item.drive}`);
  }
  if (item.installLocation) {
    lines.push(`Dossier : ${safe(item.installLocation)}`);
  }
  if (item.installDate) {
    lines.push(`Installé le : ${item.installDate}`);
  }
  if (item.lastUsedAt) {
    lines.push(`Dernière utilisation : ${item.lastUsedAt}`);
  }
  if (item.steamAppId !== null) {
    lines.push(`Steam AppID : ${item.steamAppId}`);
  }

  return lines.join("\n");
}
