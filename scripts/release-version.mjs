import fs from "node:fs";
import path from "node:path";
import process from "node:process";

const ROOT = process.cwd();
const PACKAGE_JSON = path.join(ROOT, "package.json");
const PACKAGE_LOCK = path.join(ROOT, "package-lock.json");
const TAURI_CONF = path.join(ROOT, "src-tauri", "tauri.conf.json");
const CARGO_TOML = path.join(ROOT, "src-tauri", "Cargo.toml");
const CARGO_LOCK = path.join(ROOT, "src-tauri", "Cargo.lock");

const SEMVER_RE = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;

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

  if (fs.existsSync(PACKAGE_LOCK)) {
    const lockRaw = fs.readFileSync(PACKAGE_LOCK, "utf8");
    const updatedLock = lockRaw.replace(
      /("name": "mokuro",\s*"version": )"[^"]+"/g,
      `$1"${cleaned}"`,
    );
    fs.writeFileSync(PACKAGE_LOCK, updatedLock, "utf8");
  }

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

  if (fs.existsSync(CARGO_LOCK)) {
    const cargoLockRaw = fs.readFileSync(CARGO_LOCK, "utf8");
    const updatedCargoLock = cargoLockRaw.replace(
      /(name = "mokuro"\r?\nversion = )"[^"]+"/,
      `$1"${cleaned}"`,
    );
    fs.writeFileSync(CARGO_LOCK, updatedCargoLock, "utf8");
  }

  console.log(
    `Version mise à jour vers ${cleaned} dans package.json, package-lock.json, tauri.conf.json, Cargo.toml et Cargo.lock.`,
  );
}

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
