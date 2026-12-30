export type ThemeId =
  | "obsidian"
  | "light"
  | "nord"
  | "midnight"
  | "todoist-red"
  | "forest";

export interface ThemeOption {
  id: ThemeId;
  name: string;
  description: string;
  mode: "dark" | "light";
  /** Aperçu visuel : [fond, surface carte, couleur d'accent] */
  swatches: readonly [string, string, string];
}

export const DEFAULT_THEME_ID: ThemeId = "obsidian";
export const THEME_STORAGE_KEY = "mokuro:theme:v1";

export const THEMES: readonly ThemeOption[] = [
  {
    id: "obsidian",
    name: "Sombre Mokuro",
    description: "Thème sombre par défaut, équilibré et reposant.",
    mode: "dark",
    swatches: ["#09090d", "#161620", "#6366f1"],
  },
  {
    id: "light",
    name: "Clair",
    description: "Interface lumineuse à fort contraste pour la journée.",
    mode: "light",
    swatches: ["#f8fafc", "#ffffff", "#4f46e5"],
  },
  {
    id: "nord",
    name: "Ardoise Nord",
    description: "Palette bleu-ardoise douce inspirée de Nord.",
    mode: "dark",
    swatches: ["#1e2430", "#283040", "#5e81ac"],
  },
  {
    id: "midnight",
    name: "Minuit (Contraste élevé)",
    description: "Noir profond et accents cyan très lisibles.",
    mode: "dark",
    swatches: ["#030306", "#0d0d14", "#0ea5e9"],
  },
  {
    id: "todoist-red",
    name: "Carmin",
    description: "Charbon chaleureux et accent rouge inspiré de Todoist.",
    mode: "dark",
    swatches: ["#181414", "#241d1d", "#de4c4a"],
  },
  {
    id: "forest",
    name: "Forêt Émeraude",
    description: "Teintes sombres végétales avec accents émeraude.",
    mode: "dark",
    swatches: ["#0b1411", "#13221d", "#10b981"],
  },
];

const VALID_THEME_IDS = new Set<string>(THEMES.map((t) => t.id));

export function isThemeId(value: unknown): value is ThemeId {
  return typeof value === "string" && VALID_THEME_IDS.has(value);
}

export function getThemeOption(id: ThemeId): ThemeOption {
  return THEMES.find((t) => t.id === id) ?? THEMES[0];
}

export function loadTheme(): ThemeId {
  try {
    const stored = window.localStorage.getItem(THEME_STORAGE_KEY);
    if (isThemeId(stored)) return stored;
  } catch {
    // Ignoré hors DOM / stockage restreint
  }
  return DEFAULT_THEME_ID;
}

export function applyTheme(id: ThemeId): void {
  const option = getThemeOption(id);
  const root = document.documentElement;
  root.dataset.theme = option.id;
  root.classList.toggle("dark", option.mode === "dark");
  root.classList.toggle("light", option.mode === "light");
}

export function setTheme(id: ThemeId): void {
  const option = getThemeOption(id);
  applyTheme(option.id);
  try {
    window.localStorage.setItem(THEME_STORAGE_KEY, option.id);
  } catch {
    // Ignoré
  }
}

let storageListenerBound = false;

/** Applique immédiatement le thème persisté et synchronise les fenêtres (principale + mini). */
export function initTheme(): ThemeId {
  const current = loadTheme();
  applyTheme(current);
  if (!storageListenerBound) {
    storageListenerBound = true;
    window.addEventListener("storage", (event) => {
      if (event.key === THEME_STORAGE_KEY && isThemeId(event.newValue)) {
        applyTheme(event.newValue);
      }
    });
  }
  return current;
}
