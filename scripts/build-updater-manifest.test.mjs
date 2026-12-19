// @vitest-environment node
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { buildUpdaterManifest } from "./build-updater-manifest.mjs";

const REPO = "owner/mokuro";
let dir;

function write(name, content = "x") {
  fs.writeFileSync(path.join(dir, name), content, "utf8");
}

beforeEach(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "mokuro-manifest-"));
});

afterEach(() => {
  fs.rmSync(dir, { recursive: true, force: true });
});

describe("buildUpdaterManifest", () => {
  it("lists Windows and macOS when both signed installers are present", () => {
    write("Mokuro_0.5.0_x64-setup.exe");
    write("Mokuro_0.5.0_x64-setup.exe.sig", "sig-win\n");
    write("Mokuro_0.5.0_x64_en-US.msi");
    write("Mokuro_0.5.0_x64_en-US.msi.sig", "sig-msi");
    write("Mokuro_0.5.0_aarch64.dmg");
    write("Mokuro_0.5.0_aarch64.app.tar.gz");
    write("Mokuro_0.5.0_aarch64.app.tar.gz.sig", "sig-mac");

    const manifest = buildUpdaterManifest({
      tagName: "v0.5.0",
      repo: REPO,
      assetsDir: dir,
      notes: "- notes\n",
      requiredPlatforms: ["windows-x86_64", "darwin-aarch64"],
      now: new Date("2026-12-19T00:00:00Z"),
    });

    expect(manifest).toEqual({
      version: "0.5.0",
      notes: "- notes",
      pub_date: "2026-12-19T00:00:00.000Z",
      platforms: {
        "windows-x86_64": {
          signature: "sig-win",
          url: "https://github.com/owner/mokuro/releases/download/v0.5.0/Mokuro_0.5.0_x64-setup.exe",
        },
        "darwin-aarch64": {
          signature: "sig-mac",
          url: "https://github.com/owner/mokuro/releases/download/v0.5.0/Mokuro_0.5.0_aarch64.app.tar.gz",
        },
      },
    });
  });

  it("refuses a release missing a required platform", () => {
    write("Mokuro_0.5.0_x64-setup.exe");
    write("Mokuro_0.5.0_x64-setup.exe.sig", "sig-win");

    expect(() =>
      buildUpdaterManifest({
        tagName: "v0.5.0",
        repo: REPO,
        assetsDir: dir,
        requiredPlatforms: ["windows-x86_64", "darwin-aarch64"],
      }),
    ).toThrow(/darwin-aarch64/);
  });

  it("refuses an unsigned or ambiguous installer", () => {
    write("Mokuro_0.5.0_aarch64.app.tar.gz");
    expect(() => buildUpdaterManifest({ tagName: "v0.5.0", repo: REPO, assetsDir: dir })).toThrow(
      /Signature Minisign introuvable/,
    );

    write("Mokuro_0.5.0_aarch64.app.tar.gz.sig", "  ");
    expect(() => buildUpdaterManifest({ tagName: "v0.5.0", repo: REPO, assetsDir: dir })).toThrow(
      /vide/,
    );

    write("Mokuro_0.5.0_aarch64.app.tar.gz.sig", "sig");
    write("Other.app.tar.gz");
    expect(() => buildUpdaterManifest({ tagName: "v0.5.0", repo: REPO, assetsDir: dir })).toThrow(
      /Plusieurs fichiers/,
    );
  });

  it("validates the tag and repository it puts in download URLs", () => {
    write("Mokuro.exe");
    write("Mokuro.exe.sig", "sig");
    expect(() => buildUpdaterManifest({ tagName: "latest", repo: REPO, assetsDir: dir })).toThrow(
      /Tag invalide/,
    );
    expect(() =>
      buildUpdaterManifest({ tagName: "v1.0.0", repo: "evil.com/x/y", assetsDir: dir }),
    ).toThrow(/Dépôt invalide/);
  });
});
