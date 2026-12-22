import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { updateOptionalFile } from "./release-version.mjs";

describe("updateOptionalFile", () => {
  it("ignore un fichier absent sans lever d'erreur", () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "mokuro-relver-"));
    try {
      const missing = path.join(tmpDir, "missing.lock");
      const changed = updateOptionalFile(missing, (raw) => raw.replace("a", "b"));
      expect(changed).toBe(false);
      expect(fs.existsSync(missing)).toBe(false);
    } finally {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });

  it("met à jour un fichier existant en place et tronque correctement", () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "mokuro-relver-"));
    try {
      const file = path.join(tmpDir, "Cargo.lock");
      fs.writeFileSync(file, 'name = "mokuro"\nversion = "0.10.123"\n', "utf8");
      const changed = updateOptionalFile(file, (raw) =>
        raw.replace(/(name = "mokuro"\r?\nversion = )"[^"]+"/, '$1"0.6.0"'),
      );
      expect(changed).toBe(true);
      expect(fs.readFileSync(file, "utf8")).toBe('name = "mokuro"\nversion = "0.6.0"\n');
    } finally {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });

  it("retourne false si la transformation ne modifie pas le contenu", () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "mokuro-relver-"));
    try {
      const file = path.join(tmpDir, "package-lock.json");
      const original = '{"name": "mokuro", "version": "0.6.0"}\n';
      fs.writeFileSync(file, original, "utf8");
      const changed = updateOptionalFile(file, (raw) => raw);
      expect(changed).toBe(false);
      expect(fs.readFileSync(file, "utf8")).toBe(original);
    } finally {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });
});
