import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const ROOT = process.cwd();
const PACKAGE_JSON = path.join(ROOT, "package.json");
const PACKAGE_LOCK = path.join(ROOT, "package-lock.json");
const TAURI_CONF = path.join(ROOT, "src-tauri", "tauri.conf.json");
const CARGO_TOML = path.join(ROOT, "src-tauri", "Cargo.toml");
const CARGO_LOCK = path.join(ROOT, "src-tauri", "Cargo.lock");

const SEMVER_RE = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;

export function updateOptionalFile(filePath, transform) {
  let fd;
  try {
    fd = fs.openSync(filePath, "r+");
  } catch (err) {
    if (err && typeof err === "object" && "code" in err && err.code === "ENOENT") {
      return false;
    }
    throw err;
  }

  try {
    const raw = fs.readFileSync(fd, "utf8");
    const updated = transform(raw);
    if (updated === raw) {
      return false;
    }
    const buf = Buffer.from(updated, "utf8");
    fs.ftruncateSync(fd, 0);
    fs.writeSync(fd, buf, 0, buf.length, 0);
    return true;
  } finally {
    fs.closeSync(fd);
  }
}

function readVersions() {
  const pkg = JSON.parse(fs.readFileSync(PACKAGE_JSON, "utf8"));
  const tauriConf = JSON.parse(fs.readFileSync(TAURI_CONF, "utf8"));
  const cargoToml = fs.readFileSync(CARGO_TOML, "utf8");
  const cargoMatch = cargoToml.match(/^version\s*=\s*"([^"]+)"/m);
  if (!cargoMatch) {
    throw new Error("Impossible de trouver `version` dans src-tauri/Cargo.toml.");
  }

  return {
    packageJson: String(pkg.version ?? ""),
    tauriConf: String(tauriConf.version ?? ""),
    cargoToml: cargoMatch[1],
  };
}

function checkVersions(expectedTag) {
  const versions = readVersions();
  const unique = new Set(Object.values(versions));

  if (unique.size !== 1) {
    console.error("Versions désynchronisées détectées :", versions);
    process.exit(1);
  }

  const current = versions.packageJson;
  if (!SEMVER_RE.test(current)) {
    console.error(`Version SemVer invalide : "${current}"`);
    process.exit(1);
  }

  if (expectedTag) {
    const cleanTag = expectedTag.replace(/^v/, "");
    if (cleanTag !== current) {
      console.error(
        `Le tag "${expectedTag}" ne correspond pas à la version du dépôt "${current}".`,
      );
      process.exit(1);
    }
  }

  console.log(`Versions synchronisées OK : ${current}`);
}

function bumpVersions(nextVersion) {
  const cleaned = nextVersion.replace(/^v/, "").trim();
  if (!SEMVER_RE.test(cleaned)) {
    console.error(
      `Version invalide : "${nextVersion}". Format attendu : X.Y.Z (ex. 0.2.0).`,
    );
    process.exit(1);
  }

  const pkg = JSON.parse(fs.readFileSync(PACKAGE_JSON, "utf8"));
  pkg.version = cleaned;
  fs.writeFileSync(PACKAGE_JSON, `${JSON.stringify(pkg, null, 2)}\n`, "utf8");

  updateOptionalFile(PACKAGE_LOCK, (lockRaw) =>
    lockRaw.replace(/("name": "mokuro",\s*"version": )"[^"]+"/g, `$1"${cleaned}"`),
  );

  const tauriConf = JSON.parse(fs.readFileSync(TAURI_CONF, "utf8"));
  tauriConf.version = cleaned;
  fs.writeFileSync(TAURI_CONF, `${JSON.stringify(tauriConf, null, 2)}\n`, "utf8");

  const cargoRaw = fs.readFileSync(CARGO_TOML, "utf8");
  const updatedCargo = cargoRaw.replace(
    /^version\s*=\s*"[^"]+"/m,
    `version = "${cleaned}"`,
  );
  if (updatedCargo === cargoRaw && !cargoRaw.includes(`version = "${cleaned}"`)) {
    console.error("Impossible de mettre à jour `version` dans src-tauri/Cargo.toml.");
    process.exit(1);
  }
  fs.writeFileSync(CARGO_TOML, updatedCargo, "utf8");

  updateOptionalFile(CARGO_LOCK, (cargoLockRaw) =>
    cargoLockRaw.replace(/(name = "mokuro"\r?\nversion = )"[^"]+"/, `$1"${cleaned}"`),
  );

  console.log(
    `Version mise à jour vers ${cleaned} dans package.json, package-lock.json, tauri.conf.json, Cargo.toml et Cargo.lock.`,
  );
}

const isDirectRun =
  process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);

if (isDirectRun) {
  const args = process.argv.slice(2);
  if (args[0] === "--check") {
    checkVersions(args[1]);
  } else if (args[0]) {
    bumpVersions(args[0]);
  } else {
    console.error(
      "Usage:\n  node scripts/release-version.mjs --check [vX.Y.Z]\n  node scripts/release-version.mjs <X.Y.Z>",
    );
    process.exit(1);
  }
}
