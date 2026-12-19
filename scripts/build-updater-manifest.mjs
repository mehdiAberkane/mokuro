// Génère latest.json, le manifeste lu par l'updater Tauri, à partir des installeurs signés d'une release.
// Une entrée par plateforme dont les fichiers sont présents dans le dossier d'artefacts :
// - windows-x86_64 : installeur NSIS `*.exe` et sa signature Minisign `*.exe.sig` ;
// - darwin-aarch64 : archive `*.app.tar.gz` et sa signature `*.app.tar.gz.sig`.
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const PLATFORMS = [
  { key: "windows-x86_64", label: "installeur Windows .exe", matches: (name) => name.endsWith(".exe") },
  {
    key: "darwin-aarch64",
    label: "archive macOS .app.tar.gz",
    matches: (name) => name.endsWith(".app.tar.gz"),
  },
];

/**
 * @param {object} options
 * @param {string} options.tagName Tag de la release (vX.Y.Z).
 * @param {string} options.repo Dépôt GitHub (owner/repo).
 * @param {string} options.assetsDir Dossier contenant les artefacts signés.
 * @param {string} [options.notes] Notes de version.
 * @param {string[]} [options.requiredPlatforms] Plateformes qui doivent être présentes.
 * @param {Date} [options.now]
 */
export function buildUpdaterManifest({
  tagName,
  repo,
  assetsDir,
  notes,
  requiredPlatforms = [],
  now = new Date(),
}) {
  if (!/^v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(tagName ?? "")) {
    throw new Error(`Tag invalide : ${tagName}`);
  }
  if (!/^[\w.-]+\/[\w.-]+$/.test(repo ?? "")) {
    throw new Error(`Dépôt invalide : ${repo}`);
  }

  const entries = fs.readdirSync(assetsDir);
  const platforms = {};

  for (const platform of PLATFORMS) {
    const candidates = entries.filter(platform.matches);
    if (candidates.length === 0) {
      continue;
    }
    if (candidates.length > 1) {
      throw new Error(`Plusieurs fichiers pour ${platform.key} : ${candidates.join(", ")}`);
    }

    const fileName = candidates[0];
    const sigPath = path.join(assetsDir, `${fileName}.sig`);
    if (!fs.existsSync(sigPath)) {
      throw new Error(`Signature Minisign introuvable pour ${platform.label} : ${sigPath}`);
    }
    const signature = fs.readFileSync(sigPath, "utf8").trim();
    if (!signature) {
      throw new Error(`Signature Minisign vide : ${sigPath}`);
    }

    platforms[platform.key] = {
      signature,
      url: `https://github.com/${repo}/releases/download/${encodeURIComponent(tagName)}/${encodeURIComponent(fileName)}`,
    };
  }

  const missing = requiredPlatforms.filter((key) => !platforms[key]);
  if (missing.length > 0) {
    throw new Error(`Plateformes manquantes dans ${assetsDir} : ${missing.join(", ")}`);
  }
  if (Object.keys(platforms).length === 0) {
    throw new Error(`Aucun installeur signé trouvé dans ${assetsDir}`);
  }

  return {
    version: tagName.replace(/^v/, ""),
    notes: notes?.trim() || `Mise à jour Mokuro ${tagName} installable directement depuis l'application.`,
    pub_date: now.toISOString(),
    platforms,
  };
}

function main() {
  const [tagName, repo, assetsDir, notesFile] = process.argv.slice(2);
  if (!tagName || !repo || !assetsDir) {
    console.error(
      "Usage: node scripts/build-updater-manifest.mjs <vX.Y.Z> <owner/repo> <assets-dir> [notes-file]",
    );
    process.exit(1);
  }

  const notes = notesFile && fs.existsSync(notesFile) ? fs.readFileSync(notesFile, "utf8") : undefined;
  const required = (process.env.REQUIRED_PLATFORMS ?? "")
    .split(",")
    .map((key) => key.trim())
    .filter(Boolean);

  try {
    const manifest = buildUpdaterManifest({ tagName, repo, assetsDir, notes, requiredPlatforms: required });
    const outPath = path.join(assetsDir, "latest.json");
    fs.writeFileSync(outPath, `${JSON.stringify(manifest, null, 2)}\n`, "utf8");
    console.log(`Manifeste updater généré : ${outPath} (${Object.keys(manifest.platforms).join(", ")})`);
  } catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exit(1);
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
