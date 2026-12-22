import { describe, expect, it } from "vitest";
import {
  sanitizeSbomObject,
  sanitizeSbomString,
  validateSbomObject,
} from "./sanitize-and-validate-sbom.mjs";

describe("sanitize-and-validate-sbom", () => {
  it("strips Windows, macOS, GitHub runner and file:// paths without breaking CycloneDX 1.5", () => {
    const raw = {
      bomFormat: "CycloneDX",
      specVersion: "1.5",
      metadata: {
        component: {
          "bom-ref": "file:///D:/a/mokuro/mokuro/src-tauri/Cargo.toml#mokuro@0.5.0",
          name: "mokuro",
          version: "0.5.0",
        },
      },
      components: [
        {
          "bom-ref": "pkg:cargo/serde@1.0.230",
          name: "serde",
          version: "1.0.230",
          properties: [
            {
              name: "cdx:local:path",
              value: "C:\\Users\\Jean\\mokuro\\src-tauri\\Cargo.lock",
            },
            {
              name: "cdx:runner:path",
              value: "/home/runner/work/mokuro/mokuro/package.json",
            },
          ],
        },
      ],
    };

    const cleaned = sanitizeSbomObject(raw);
    const summary = validateSbomObject(cleaned);
    expect(summary).toEqual({ specVersion: "1.5", componentCount: 1 });

    const text = JSON.stringify(cleaned);
    expect(text).not.toContain("Jean");
    expect(text).not.toContain("D:/a/");
    expect(text).not.toContain("/home/runner/");
    expect(text).not.toContain("file:///");
    expect(sanitizeSbomString("/Users/alice/projects/mokuro/src/App.tsx")).toBe("src/App.tsx");
  });

  it("rejects non-CycloneDX, outdated specVersion (< 1.5) or empty components", () => {
    expect(() =>
      validateSbomObject({
        bomFormat: "SPDX",
        specVersion: "2.3",
        metadata: { component: { name: "mokuro" } },
        components: [{ name: "react" }],
      }),
    ).toThrow(/CycloneDX/);

    expect(() =>
      validateSbomObject({
        bomFormat: "CycloneDX",
        specVersion: "1.4",
        metadata: { component: { name: "mokuro" } },
        components: [{ name: "react" }],
      }),
    ).toThrow(/>= 1\.5/);

    expect(() =>
      validateSbomObject({
        bomFormat: "CycloneDX",
        specVersion: "1.5",
        metadata: { component: { name: "mokuro" } },
        components: [],
      }),
    ).toThrow(/components/);
  });
});
