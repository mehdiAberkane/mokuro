import type { InstalledItem, OrphanLeftover } from "../types/inventory";
import { canUninstallItem } from "../hooks/useUninstallQueue";
import { daysSinceIsoDate } from "./storageAnalytics";

export type SpaceSuggestionKind = "reconstructible_cache" | "orphan_high" | "dormant_heavy";
export type SpaceSuggestionRisk = "low" | "medium";

export interface SpaceSuggestion {
  id: string;
  kind: SpaceSuggestionKind;
  risk: SpaceSuggestionRisk;
  title: string;
  subtitle: string;
  sizeBytes: number;
  drive: string | null;
  reason: string;
  whatIsLost: string;
  howItRebuilds: string;
  item?: InstalledItem;
  orphan?: OrphanLeftover;
}

export interface DuplicateGameGroup {
  normalizedName: string;
  displayName: string;
  items: InstalledItem[];
  reclaimableBytes: number;
}

export interface RuntimeFamilyGroup {
  family: string;
  items: InstalledItem[];
  totalBytes: number;
  dependencyHint: string;
}

export interface SpaceAdviceReport {
  suggestions: SpaceSuggestion[];
  duplicateGames: DuplicateGameGroup[];
  runtimeFamilies: RuntimeFamilyGroup[];
  totalRecoverableBytes: number;
}

export interface BuildSpaceAdviceOptions {
  items: readonly InstalledItem[];
  orphans: readonly OrphanLeftover[];
  targetDrive?: "all" | string;
  dormantThresholdDays?: number;
  minDormantBytes?: number;
  nowMs?: number;
}

const MB = 1024 * 1024;
const DEFAULT_MIN_DORMANT_BYTES = 200 * MB;

function extractDriveFromPath(path: string): string | null {
  const winMatch = /^([A-Za-z]:)[\\/]/.exec(path.trim());
  if (winMatch) return winMatch[1].toUpperCase();
  if (path.startsWith("/")) return "/";
  return null;
}

function matchesDrive(drive: string | null, targetDrive: string): boolean {
  if (targetDrive === "all") return true;
  if (!drive) return false;
  return drive.toUpperCase() === targetDrive.toUpperCase();
}

interface CacheClassification {
  whatIsLost: string;
  howItRebuilds: string;
  reason: string;
}

/**
 * Identifie un cache reconstructible par sa catégorie et la structure de son chemin,
 * jamais sur un simple mot isolé pouvant toucher des sauvegardes ou réglages.
 */
function classifyReconstructibleCache(orphan: OrphanLeftover): CacheClassification | null {
  if (orphan.probableSaves || orphan.containsSensitiveFiles || orphan.category === "my_games") {
    return null;
  }

  if (orphan.category === "steam_shadercache") {
    return {
      reason: "Cache de shaders Steam orphelin",
      whatIsLost: "Shaders précompilés pour un jeu absent ou désinstallé.",
      howItRebuilds:
        "Steam retélécharge ou recompile automatiquement les shaders si le jeu est réinstallé.",
    };
  }

  const normalized = orphan.path.replace(/\\/g, "/").toLowerCase();
  if (
    /\/steamapps\/downloading(\/|$)/.test(normalized) ||
    /\/epicgameslauncher\/vaultcache(\/|$)/.test(normalized) ||
    /\/gog\.com\/galaxy\/downloads(\/|$)/.test(normalized)
  ) {
    return {
      reason: "Cache de téléchargement de launcher",
      whatIsLost: "Fichiers temporaires de téléchargement déjà terminés ou interrompus.",
      howItRebuilds: "Le launcher retélécharge automatiquement les fichiers si nécessaire.",
    };
  }

  if (
    /\/(shadercache|dxshader|dxcache|glcache|nv_cache|webcache|gpucache|code cache)(\/|$)/.test(
      normalized,
    )
  ) {
    return {
      reason: "Cache graphique ou web reconstructible",
      whatIsLost: "Données de cache compilées localement.",
      howItRebuilds:
        "Recréé automatiquement à la volée au prochain démarrage du programme concerné.",
    };
  }

  if (/\/(package cache|downloaded installations|installers?)(\/|$)/.test(normalized)) {
    return {
      reason: "Dossier d'installeurs mis en cache par l'éditeur",
      whatIsLost: "Copies locales d'anciens installeurs déjà exécutés.",
      howItRebuilds:
        "Les installeurs restent téléchargeables depuis l'éditeur ou le gestionnaire de paquets.",
    };
  }

  return null;
}

const RUNTIME_FAMILIES: Array<{
  family: string;
  pattern: RegExp;
  dependencyHint: string;
}> = [
  {
    family: "Microsoft Visual C++ Redistributable",
    pattern: /microsoft visual c\+\+.*redistributable/i,
    dependencyHint:
      "Utilisé par de nombreux jeux Steam/DirectX et logiciels Windows : chaque année (2013, 2015-2022…) et architecture (x86/x64) peut être requise indépendamment.",
  },
  {
    family: "Microsoft .NET Runtime / SDK",
    pattern: /microsoft (?:\.net|windows desktop) (?:runtime|sdk|core|asp\.net)/i,
    dependencyHint:
      "Les applications .NET ciblent une version majeure précise (ex. .NET 6, 8, 9). Ne pas retirer sans vérifier les logiciels qui en dépendent.",
  },
  {
    family: "Java / OpenJDK",
    pattern: /\b(?:java|openjdk|temurin|corretto|zulu)\b.*(?:runtime|jre|jdk|se\s+\d)/i,
    dependencyHint:
      "Certains outils et jeux (ex. Minecraft, IDE) nécessitent une version majeure spécifique de Java.",
  },
  {
    family: "Python",
    pattern: /^python\s+\d+\.\d+/i,
    dependencyHint:
      "Des environnements virtuels ou scripts locaux peuvent pointer vers une version mineure précise de Python.",
  },
];

function detectRuntimeFamily(name: string): (typeof RUNTIME_FAMILIES)[number] | null {
  for (const rule of RUNTIME_FAMILIES) {
    if (rule.pattern.test(name)) {
      return rule;
    }
  }
  return null;
}

function normalizeGameTitle(name: string): string {
  return name
    .toLowerCase()
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .replace(/[™®©]/g, "")
    .replace(/[^a-z0-9]+/g, " ")
    .trim();
}

export function buildSpaceAdvice({
  items,
  orphans,
  targetDrive = "all",
  dormantThresholdDays = 90,
  minDormantBytes = DEFAULT_MIN_DORMANT_BYTES,
  nowMs = Date.now(),
}: BuildSpaceAdviceOptions): SpaceAdviceReport {
  const suggestions: SpaceSuggestion[] = [];

  // 1. Caches reconstructibles & résidus orphelins de confiance haute (jamais sauvegardes ni sensibles).
  for (const orphan of orphans) {
    if (orphan.probableSaves || orphan.containsSensitiveFiles || orphan.category === "my_games") {
      continue;
    }
    const drive = extractDriveFromPath(orphan.path);
    if (!matchesDrive(drive, targetDrive)) continue;
    if (orphan.sizeBytes <= 0) continue;

    const cacheInfo = classifyReconstructibleCache(orphan);
    if (cacheInfo) {
      suggestions.push({
        id: `orphan:${orphan.id}`,
        kind: "reconstructible_cache",
        risk: "low",
        title: orphan.name,
        subtitle: orphan.path,
        sizeBytes: orphan.sizeBytes,
        drive,
        reason: cacheInfo.reason,
        whatIsLost: cacheInfo.whatIsLost,
        howItRebuilds: cacheInfo.howItRebuilds,
        orphan,
      });
    } else if (orphan.confidence === "high") {
      suggestions.push({
        id: `orphan:${orphan.id}`,
        kind: "orphan_high",
        risk: "low",
        title: orphan.name,
        subtitle: orphan.path,
        sizeBytes: orphan.sizeBytes,
        drive,
        reason: `Résidu orphelin (confiance haute) — ${orphan.reason}`,
        whatIsLost: "Dossier résiduel d'un programme qui n'est plus détecté comme installé.",
        howItRebuilds: "Envoi vers la Corbeille : restaurable à tout moment si besoin.",
        orphan,
      });
    }
  }

  // 2. Gros éléments non lancés depuis longtemps (GARDE-FOU : jamais « usage inconnu »).
  for (const item of items) {
    if (!item.lastUsedAt) continue; // Usage inconnu ≠ inutilisé (MOK-37 / MOK-41)
    if (!canUninstallItem(item)) continue;
    if (detectRuntimeFamily(item.name)) continue; // Jamais suggérer la suppression d'un runtime
    const size = item.sizeBytes ?? 0;
    if (size < minDormantBytes) continue;
    if (!matchesDrive(item.drive, targetDrive)) continue;

    const inactiveDays = daysSinceIsoDate(item.lastUsedAt, nowMs);
    if (inactiveDays === null || inactiveDays < dormantThresholdDays) continue;

    suggestions.push({
      id: `item:${item.id}`,
      kind: "dormant_heavy",
      risk: "medium",
      title: item.name,
      subtitle: item.publisher ?? item.installLocation ?? "Programme installé",
      sizeBytes: size,
      drive: item.drive,
      reason: `Non lancé depuis ${inactiveDays} jours (dernière util. : ${item.lastUsedAt})`,
      whatIsLost:
        item.kind === "game"
          ? "Fichiers d'installation du jeu (vos sauvegardes ne sont pas supprimées par Mokuro)."
          : "Le logiciel sera désinstallé via son désinstalleur officiel.",
      howItRebuilds: "Réinstallable depuis son launcher, le Store ou le Pack de réinstallation.",
      item,
    });
  }

  // Classement : risque croissant (low d'abord), puis gain décroissant.
  const riskOrder: Record<SpaceSuggestionRisk, number> = { low: 0, medium: 1 };
  suggestions.sort(
    (a, b) =>
      riskOrder[a.risk] - riskOrder[b.risk] ||
      b.sizeBytes - a.sizeBytes ||
      a.title.localeCompare(b.title, "fr"),
  );

  // 3. Jeux en doublon dans plusieurs launchers (ou emplacements distincts).
  const gamesByNorm = new Map<string, InstalledItem[]>();
  for (const item of items) {
    if (item.kind !== "game") continue;
    if (!matchesDrive(item.drive, targetDrive)) continue;
    const norm = normalizeGameTitle(item.name);
    if (norm.length < 2) continue;
    const list = gamesByNorm.get(norm) ?? [];
    list.push(item);
    gamesByNorm.set(norm, list);
  }

  const duplicateGames: DuplicateGameGroup[] = [];
  for (const [normalizedName, group] of gamesByNorm.entries()) {
    const distinctSources = new Set(group.map((g) => g.source));
    if (group.length >= 2 && distinctSources.size >= 2) {
      const sorted = [...group].sort((a, b) => (b.sizeBytes ?? 0) - (a.sizeBytes ?? 0));
      const reclaimableBytes = sorted
        .slice(1)
        .reduce((sum, item) => sum + (item.sizeBytes ?? 0), 0);
      duplicateGames.push({
        normalizedName,
        displayName: sorted[0].name,
        items: sorted,
        reclaimableBytes,
      });
    }
  }
  duplicateGames.sort((a, b) => b.reclaimableBytes - a.reclaimableBytes);

  // 4. Runtimes multiples (affichage informatif uniquement, sans action de suppression).
  const runtimesByFamily = new Map<
    string,
    { dependencyHint: string; items: InstalledItem[] }
  >();
  for (const item of items) {
    const rule = detectRuntimeFamily(item.name);
    if (!rule) continue;
    const bucket = runtimesByFamily.get(rule.family) ?? {
      dependencyHint: rule.dependencyHint,
      items: [],
    };
    bucket.items.push(item);
    runtimesByFamily.set(rule.family, bucket);
  }

  const runtimeFamilies: RuntimeFamilyGroup[] = [];
  for (const [family, data] of runtimesByFamily.entries()) {
    if (data.items.length >= 2) {
      const totalBytes = data.items.reduce((sum, i) => sum + (i.sizeBytes ?? 0), 0);
      runtimeFamilies.push({
        family,
        items: [...data.items].sort((a, b) => a.name.localeCompare(b.name, "fr")),
        totalBytes,
        dependencyHint: data.dependencyHint,
      });
    }
  }
  runtimeFamilies.sort((a, b) => b.items.length - a.items.length);

  const totalRecoverableBytes = suggestions.reduce((sum, s) => sum + s.sizeBytes, 0);

  return {
    suggestions,
    duplicateGames,
    runtimeFamilies,
    totalRecoverableBytes,
  };
}

/** Sélectionne les suggestions les moins risquées et plus rentables jusqu'à atteindre l'objectif. */
export function pickSuggestionsForGoal(
  suggestions: readonly SpaceSuggestion[],
  goalBytes: number,
): Set<string> {
  const picked = new Set<string>();
  if (goalBytes <= 0) return picked;
  let accumulated = 0;
  for (const s of suggestions) {
    if (accumulated >= goalBytes) break;
    picked.add(s.id);
    accumulated += s.sizeBytes;
  }
  return picked;
}
