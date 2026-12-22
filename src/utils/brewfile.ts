import type { BrewfileEntry, BrewfileHints, InstalledItem } from "../types/inventory";
import { compareText } from "./collator";
import { anonymizePathText } from "./privacy";

/** Même règle que `is_valid_brew_name` côté Rust. */
const BREW_NAME_RE = /^[A-Za-z0-9_+@][A-Za-z0-9._+@-]*(?:\/[A-Za-z0-9._+@-]+){0,2}$/;

/** `brew "x"`, `cask "x"`, `mas "x", id: 1`, `tap "x"`, avec des options simples. */
const ENTRY_RE =
  /^(brew|cask|mas|tap)\s+"([^"\\#]+)"((?:\s*,\s*[a-z_]+:\s*(?::[a-z_]+|\d+|true|false|"[^"\\#]*"|\[(?:"[^"\\#]*"|[\s,])*\]))*)\s*(?:#.*)?$/;

export interface ParsedBrewfileEntry {
  kind: "brew" | "cask" | "mas" | "tap";
  name: string;
  masId: number | null;
}

export interface ParsedBrewfile {
  entries: ParsedBrewfileEntry[];
  /** Lignes qui ne sont ni un paquet simple ni un commentaire : à relire avant de lancer brew. */
  unknownLines: string[];
}

export function isValidBrewName(name: string): boolean {
  return name.length <= 128 && !name.includes("..") && BREW_NAME_RE.test(name);
}

/**
 * Texte sûr dans un Brewfile. Ce fichier est du code Ruby exécuté par `brew bundle` : un nom
 * d'application ne doit pouvoir ni fermer la chaîne, ni interpoler (`#{…}`), ni changer de ligne.
 */
function safeText(raw: string): string {
  return anonymizePathText(raw)
    .replace(/["\\#`]/g, "")
    .replace(/[\p{C}\p{Z}]+/gu, " ")
    .trim()
    .slice(0, 120);
}

function entryLine(entry: BrewfileEntry): string | null {
  if (entry.kind === "mas") {
    const name = safeText(entry.name);
    return name && Number.isSafeInteger(entry.masId) && Number(entry.masId) > 0
      ? `mas "${name}", id: ${entry.masId}`
      : null;
  }
  return isValidBrewName(entry.name) ? `${entry.kind} "${entry.name}"` : null;
}

function safeUrl(raw: string | null): string {
  if (!raw || !/^https?:\/\/[^\s"\\#`]+$/.test(raw)) return "";
  return ` : ${raw}`;
}

export interface BrewfileResult {
  content: string;
  /** Paquets réellement installés par le fichier. */
  packageCount: number;
  suggestedCount: number;
  manualCount: number;
}

/**
 * Écrit le `Brewfile` des éléments choisis. Les casks proposés restent en commentaire tant que
 * l'utilisateur ne les a pas acceptés (`acceptedIds`).
 */
export function buildBrewfile(
  items: InstalledItem[],
  hints: BrewfileHints,
  acceptedIds: ReadonlySet<string> = new Set(),
): BrewfileResult {
  const groups = { brew: new Set<string>(), cask: new Set<string>(), mas: new Set<string>() };
  const suggested: string[] = [];
  const manual: string[] = [];

  for (const item of [...items].sort((a, b) => compareText(a.name, b.name))) {
    const entry = hints.entries[item.id];
    const line = entry ? entryLine(entry) : null;
    if (entry && line) {
      groups[entry.kind].add(line);
      continue;
    }
    const label = safeText(item.name);
    const suggestion = hints.suggestions[item.id];
    if (suggestion && isValidBrewName(suggestion.token)) {
      const cask = `cask "${suggestion.token}"`;
      if (acceptedIds.has(item.id)) groups.cask.add(cask);
      else suggested.push(`# ${cask} # ${label}${safeUrl(suggestion.homepage)}`);
      continue;
    }
    const publisher = item.publisher ? safeText(item.publisher) : "";
    manual.push(`# - ${label}${publisher ? ` (${publisher})` : ""}`);
  }

  const lines = [
    "# Pack de réinstallation Mokuro",
    "# À lancer depuis le dossier de ce fichier : brew bundle --file=Brewfile",
  ];
  const section = (title: string, content: Iterable<string>) => {
    const rows = [...content];
    if (rows.length > 0) lines.push("", `# ${title}`, ...rows);
  };
  section("Outils en ligne de commande", groups.brew);
  section("Applications", groups.cask);
  section("Mac App Store (être connecté à l'App Store)", groups.mas);
  section("Casks proposés : retirer le premier # pour les installer", suggested);
  section("À installer à la main", manual);

  return {
    content: `${lines.join("\n")}\n`,
    packageCount: groups.brew.size + groups.cask.size + groups.mas.size,
    suggestedCount: suggested.length,
    manualCount: manual.length,
  };
}

/** Vrai si le texte ressemble à un Brewfile et pas à du JSON. */
export function looksLikeBrewfile(text: string): boolean {
  return !/^\s*[[{]/.test(text) && /^\s*(?:brew|cask|mas|tap)\s+["']/m.test(text);
}

/** Lit un Brewfile comme du texte : rien n'est évalué. */
export function parseBrewfile(text: string): ParsedBrewfile {
  const entries: ParsedBrewfileEntry[] = [];
  const unknownLines: string[] = [];
  for (const rawLine of text.split(/\r\n|[\n\r]/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    const match = ENTRY_RE.exec(line);
    const kind = match?.[1] as ParsedBrewfileEntry["kind"] | undefined;
    if (!match || !kind || (kind !== "mas" && !isValidBrewName(match[2]))) {
      unknownLines.push(line);
      continue;
    }
    const masId = kind === "mas" ? /\bid:\s*(\d+)/.exec(match[3])?.[1] : undefined;
    entries.push({ kind, name: match[2], masId: masId ? Number(masId) : null });
  }
  return { entries, unknownLines };
}
