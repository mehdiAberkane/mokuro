import fs from "node:fs";
import process from "node:process";
import { pathToFileURL } from "node:url";

/**
 * Motifs de chemins locaux ou de runner à ne jamais exposer dans un SBOM publié (MOK-65).
 * Inclut les profils Windows/macOS/Linux, les dossiers de travail GitHub Actions (`D:\a\`,
 * `/home/runner/work/`, `/Users/runner/work/`) et les URIs `file:///`.
 */
const LOCAL_PATH_LEAK_RE =
  /(?:file:\/\/\/[^\s"'`<>]+|[A-Za-z]:\\(?:Users|a|xampp|home|work)\\[^\s"'`<>]*|\/(?:Users|home\/runner|private\/var)\/[^\s"'`<>]*)/gi;

/** Nettoie une chaîne pour en retirer tout chemin local absolu ou nom d'utilisateur. */
export function sanitizeSbomString(value) {
  return value.replace(LOCAL_PATH_LEAK_RE, (match) => {
    const normalized = match.replace(/\\/g, "/");
    const repoMarker = "/mokuro/";
    const idx = normalized.toLowerCase().lastIndexOf(repoMarker);
    if (idx !== -1) {
      return normalized.slice(idx + repoMarker.length) || "mokuro";
    }
    const tail = normalized.split("/").filter(Boolean).pop();
    return tail || "local";
  });
}

/** Nettoie récursivement toutes les chaînes d'un document CycloneDX. */
export function sanitizeSbomObject(node) {
  if (typeof node === "string") {
    return sanitizeSbomString(node);
  }
  if (Array.isArray(node)) {
    return node.map((entry) => sanitizeSbomObject(entry));
  }
  if (node && typeof node === "object") {
    const out = {};
    for (const [key, val] of Object.entries(node)) {
      out[key] = sanitizeSbomObject(val);
    }
    return out;
  }
  return node;
}

function parseMajorMinor(specVersion) {
  if (typeof specVersion !== "string") return null;
  const parts = specVersion.trim().split(".");
  if (parts.length < 2) return null;
  const major = Number.parseInt(parts[0], 10);
  const minor = Number.parseInt(parts[1], 10);
  if (!Number.isFinite(major) || !Number.isFinite(minor)) return null;
  return { major, minor };
}

/**
 * Valide qu'un document SBOM est bien au format CycloneDX >= 1.5, contient des composants,
 * et ne fuit aucun chemin local ni nom d'utilisateur après nettoyage.
 */
export function validateSbomObject(doc) {
  if (!doc || typeof doc !== "object") {
    throw new Error("SBOM invalide : objet JSON attendu.");
  }
  if (doc.bomFormat !== "CycloneDX") {
    throw new Error(`Format SBOM inattendu : "${String(doc.bomFormat)}" (CycloneDX requis).`);
  }
  const parsedVer = parseMajorMinor(doc.specVersion);
  if (!parsedVer || parsedVer.major < 1 || (parsedVer.major === 1 && parsedVer.minor < 5)) {
    throw new Error(
      `Version CycloneDX insuffisante : "${String(doc.specVersion)}" (>= 1.5 requise).`,
    );
  }
  if (!doc.metadata?.component?.name) {
    throw new Error("SBOM invalide : metadata.component.name absent.");
  }
  if (!Array.isArray(doc.components) || doc.components.length === 0) {
    throw new Error("SBOM invalide : liste components vide ou absente.");
  }

  const serialized = JSON.stringify(doc);
  LOCAL_PATH_LEAK_RE.lastIndex = 0;
  const leak = serialized.match(LOCAL_PATH_LEAK_RE);
  if (leak) {
    throw new Error(`Fuite de chemin local détectée dans le SBOM : ${leak[0]}`);
  }

  return {
    specVersion: doc.specVersion,
    componentCount: doc.components.length,
  };
}

function main() {
  const [inputPath, outputPath] = process.argv.slice(2);
  if (!inputPath) {
    console.error("Usage: node scripts/sanitize-and-validate-sbom.mjs <input.cdx.json> [output.cdx.json]");
    process.exit(1);
  }

  const raw = fs.readFileSync(inputPath, "utf8").replace(/^\uFEFF/, "");
  const parsed = JSON.parse(raw);
  const cleaned = sanitizeSbomObject(parsed);
  const summary = validateSbomObject(cleaned);
  const dest = outputPath || inputPath;
  fs.writeFileSync(dest, `${JSON.stringify(cleaned, null, 2)}\n`, "utf8");
  console.log(
    `SBOM CycloneDX ${summary.specVersion} validé (${summary.componentCount} composants) -> ${dest}`,
  );
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main();
}
