import type { InstalledItem } from "../types/inventory";
import { anonymizePathText } from "./privacy";

export interface CycloneDxProperty {
  name: string;
  value: string;
}

export interface CycloneDxComponent {
  type: "application";
  "bom-ref": string;
  name: string;
  version: string;
  publisher?: string;
  purl: string;
  properties: CycloneDxProperty[];
}

export interface CycloneDxBom {
  bomFormat: "CycloneDX";
  specVersion: "1.5";
  version: 1;
  metadata: {
    timestamp: string;
    tools: {
      components: Array<{
        type: "application";
        name: "Mokuro";
        version: string;
      }>;
    };
    component: {
      type: "application";
      "bom-ref": string;
      name: string;
      version: string;
    };
  };
  components: CycloneDxComponent[];
  dependencies: Array<{
    ref: string;
    dependsOn: string[];
  }>;
}

export interface CycloneDxExportOutcome {
  bom: CycloneDxBom;
  exportedCount: number;
  skippedNoVersionCount: number;
  byPurlType: Record<string, number>;
}

function slugSegment(raw: string): string {
  const cleaned = anonymizePathText(raw)
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9._-]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return cleaned || "unknown";
}

function encodePurlSegment(raw: string): string {
  return encodeURIComponent(raw.trim());
}

function cleanVersion(raw: string | null | undefined): string | null {
  if (!raw) return null;
  const trimmed = anonymizePathText(raw).trim();
  if (!trimmed || trimmed.length > 64) return null;
  if (/^(unknown|n\/a|-|\?)$/i.test(trimmed)) return null;
  return trimmed;
}

function extractHomebrewName(item: InstalledItem): string {
  // Les identifiants Homebrew sont de la forme `homebrew:cask:<nom>` ou `homebrew:formula:<nom>`
  const parts = item.id.split(":");
  if (parts.length >= 3 && parts[0] === "homebrew") {
    return parts.slice(2).join(":");
  }
  return slugSegment(item.name);
}

/**
 * Construit un Package URL (PURL) standard à partir d'un élément de l'inventaire Mokuro,
 * sans aucun chemin personnel ni nom de compte (MOK-121).
 */
export function buildItemPurl(
  item: InstalledItem,
  version: string,
  wingetId?: string,
): { purl: string; purlType: string } {
  const ver = encodePurlSegment(version);
  if (wingetId && wingetId.trim()) {
    return {
      purl: `pkg:winget/${encodePurlSegment(wingetId.trim())}@${ver}`,
      purlType: "winget",
    };
  }
  if (item.source === "cargo") {
    return {
      purl: `pkg:cargo/${encodePurlSegment(slugSegment(item.name))}@${ver}`,
      purlType: "cargo",
    };
  }
  if (item.source === "homebrew_cask" || item.source === "homebrew_formula") {
    const brewName = extractHomebrewName(item);
    return {
      purl: `pkg:brew/${encodePurlSegment(brewName)}@${ver}`,
      purlType: "brew",
    };
  }
  if (item.source === "steam" && item.steamAppId != null) {
    return {
      purl: `pkg:generic/steam-${item.steamAppId}@${ver}?source=steam`,
      purlType: "generic",
    };
  }
  const nameSeg = slugSegment(item.name);
  const pubSeg = item.publisher ? slugSegment(item.publisher) : "";
  const qualifier = `?source=${encodePurlSegment(item.source)}`;
  if (pubSeg && pubSeg !== "unknown") {
    return {
      purl: `pkg:generic/${encodePurlSegment(pubSeg)}/${encodePurlSegment(nameSeg)}@${ver}${qualifier}`,
      purlType: "generic",
    };
  }
  return {
    purl: `pkg:generic/${encodePurlSegment(nameSeg)}@${ver}${qualifier}`,
    purlType: "generic",
  };
}

/**
 * Exporte l'inventaire sélectionné en SBOM CycloneDX 1.5 JSON prêt pour `nyx scan <fichier>.cdx.json --vulns`
 * (ou tout outil SCA compatible). Ne contient aucun chemin local ni nom de compte et n'effectue aucune requête réseau.
 */
export function buildCycloneDxBom(
  items: InstalledItem[],
  options: {
    wingetByItemId?: Record<string, string>;
    appVersion?: string;
    label?: string;
    now?: Date;
  } = {},
): CycloneDxExportOutcome {
  const { wingetByItemId = {}, appVersion = "0.10.1", label, now = new Date() } = options;
  const rootRef = "mokuro-host-inventory";
  const components: CycloneDxComponent[] = [];
  const byPurlType: Record<string, number> = {};
  const seenRefs = new Set<string>();
  let skippedNoVersionCount = 0;

  for (const item of items) {
    const version = cleanVersion(item.version);
    if (!version) {
      skippedNoVersionCount += 1;
      continue;
    }

    const wingetId = wingetByItemId[item.id];
    const { purl, purlType } = buildItemPurl(item, version, wingetId);
    let bomRef = purl;
    let suffix = 2;
    while (seenRefs.has(bomRef)) {
      bomRef = `${purl}#${suffix}`;
      suffix += 1;
    }
    seenRefs.add(bomRef);
    byPurlType[purlType] = (byPurlType[purlType] ?? 0) + 1;

    const properties: CycloneDxProperty[] = [
      { name: "nyx:direct", value: "true" },
      { name: "mokuro:source", value: item.source },
      { name: "mokuro:kind", value: item.kind },
    ];
    if (wingetId) {
      properties.push({ name: "mokuro:wingetId", value: wingetId });
    }

    const safeName = anonymizePathText(item.name).trim();
    const safePublisher = item.publisher ? anonymizePathText(item.publisher).trim() : undefined;

    components.push({
      type: "application",
      "bom-ref": bomRef,
      name: safeName,
      version,
      ...(safePublisher ? { publisher: safePublisher } : {}),
      purl,
      properties,
    });
  }

  const rootName = label?.trim() ? anonymizePathText(label.trim()) : "mokuro-host-inventory";

  const bom: CycloneDxBom = {
    bomFormat: "CycloneDX",
    specVersion: "1.5",
    version: 1,
    metadata: {
      timestamp: now.toISOString(),
      tools: {
        components: [
          {
            type: "application",
            name: "Mokuro",
            version: appVersion,
          },
        ],
      },
      component: {
        type: "application",
        "bom-ref": rootRef,
        name: rootName,
        version: now.toISOString().slice(0, 10),
      },
    },
    components,
    dependencies: [
      {
        ref: rootRef,
        dependsOn: components.map((c) => c["bom-ref"]),
      },
    ],
  };

  return {
    bom,
    exportedCount: components.length,
    skippedNoVersionCount,
    byPurlType,
  };
}
