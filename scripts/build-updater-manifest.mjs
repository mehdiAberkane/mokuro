import fs from "node:fs";
import path from "node:path";
import process from "node:process";

const [tagName, repo, assetsDir, notesFile] = process.argv.slice(2);

if (!tagName || !repo || !assetsDir) {
  console.error(
    "Usage: node scripts/build-updater-manifest.mjs <vX.Y.Z> <owner/repo> <assets-dir> [notes-file]",
  );
  process.exit(1);
}

const version = tagName.replace(/^v/, "").trim();
const entries = fs.readdirSync(assetsDir);

const nsisExe = entries.find((name) => name.endsWith(".exe"));
if (!nsisExe) {
  console.error(`Aucun installeur .exe trouvé dans ${assetsDir}`);
  process.exit(1);
}

const sigName = `${nsisExe}.sig`;
const sigPath = path.join(assetsDir, sigName);
if (!fs.existsSync(sigPath)) {
  console.error(`Signature Minisign introuvable : ${sigPath}`);
  process.exit(1);
}

const signature = fs.readFileSync(sigPath, "utf8").trim();
if (!signature) {
  console.error(`Signature Minisign vide : ${sigPath}`);
  process.exit(1);
}

let notes = `Mise à jour Mokuro ${tagName} installable directement depuis l'application.`;
if (notesFile && fs.existsSync(notesFile)) {
  const customNotes = fs.readFileSync(notesFile, "utf8").trim();
  if (customNotes) {
    notes = customNotes;
  }
}

const downloadUrl = `https://github.com/${repo}/releases/download/${encodeURIComponent(tagName)}/${encodeURIComponent(nsisExe)}`;

const manifest = {
  version,
  notes,
  pub_date: new Date().toISOString(),
  platforms: {
    "windows-x86_64": {
      signature,
      url: downloadUrl,
    },
  },
};

const outPath = path.join(assetsDir, "latest.json");
fs.writeFileSync(outPath, `${JSON.stringify(manifest, null, 2)}\n`, "utf8");
console.log(`Manifeste updater généré : ${outPath} (${nsisExe})`);
