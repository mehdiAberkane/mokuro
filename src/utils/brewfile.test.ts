import { describe, expect, it } from "vitest";
import type { BrewfileHints, InstalledItem } from "../types/inventory";
import { buildBrewfile, looksLikeBrewfile, parseBrewfile } from "./brewfile";
import { parseImportedManifest } from "./reinstallPack";

const item = (id: string, name: string, publisher: string | null = null) =>
  ({ id, name, publisher, kind: "program", source: "mac_app" }) as InstalledItem;

const HINTS: BrewfileHints = {
  entries: {
    f: { kind: "brew", name: "acme/tap/outil", masId: null },
    c: { kind: "cask", name: "nebula-editor", masId: null },
    m: { kind: "mas", name: "Orbit", masId: 409201541 },
  },
  suggestions: { s: { token: "comet", homepage: "https://comet.example/" } },
};
const ITEMS = [
  item("f", "outil"),
  item("c", "Nebula Editor"),
  item("m", "Orbit"),
  item("s", "Comet"),
  item("x", "Outil maison", "Acme"),
];

describe("Brewfile", () => {
  it("sépare paquets, propositions et installations à la main", () => {
    const result = buildBrewfile(ITEMS, HINTS);
    expect(result.content).toContain('\nbrew "acme/tap/outil"\n');
    expect(result.content).toContain('\ncask "nebula-editor"\n');
    expect(result.content).toContain('\nmas "Orbit", id: 409201541\n');
    expect(result.content).toContain('\n# cask "comet" # Comet : https://comet.example/\n');
    expect(result.content).toContain("\n# - Outil maison (Acme)\n");
    expect(result).toMatchObject({ packageCount: 3, suggestedCount: 1, manualCount: 1 });

    const accepted = buildBrewfile(ITEMS, HINTS, new Set(["s"]));
    expect(accepted.content).toContain('\ncask "comet"\n');
    expect(accepted.packageCount).toBe(4);
  });

  it("ne laisse jamais un nom devenir du code Ruby ni montrer un chemin personnel", () => {
    const evil = 'X"\nsystem("id") #{`id`}\u2028\\';
    const { content } = buildBrewfile(
      [item("m", evil), item("x", evil, "/Users/alice/Apps"), item("b", "b")],
      {
        entries: {
          m: { kind: "mas", name: evil, masId: 1 },
          b: { kind: "brew", name: 'a"; system("id")', masId: null },
        },
        suggestions: {},
      },
    );
    const active = content.split("\n").filter((l) => l && !l.startsWith("#"));
    expect(active).toEqual(['mas "X system(id) {id}", id: 1']);
    expect(content).not.toContain("alice");
    expect(content).not.toContain("\u2028");
  });

  it("relit son propre fichier et signale les lignes à vérifier", () => {
    const { content } = buildBrewfile(ITEMS, HINTS);
    expect(looksLikeBrewfile(content)).toBe(true);
    expect(parseBrewfile(content)).toEqual({
      entries: [
        { kind: "brew", name: "acme/tap/outil", masId: null },
        { kind: "cask", name: "nebula-editor", masId: null },
        { kind: "mas", name: "Orbit", masId: 409201541 },
      ],
      unknownLines: [],
    });
    const risky = parseBrewfile(
      'brew "wget", restart_service: :changed # ok\nbrew "x#{`id`}"\nsystem "id"\ncask "a"; exec "id"',
    );
    expect(risky.entries).toHaveLength(1);
    expect(risky.unknownLines).toHaveLength(3);
  });

  it("alimente le comparateur sans prendre un JSON pour un Brewfile", () => {
    const manifest = parseImportedManifest('tap "acme/tap"\nbrew "acme/tap/outil"\ncask "nebula-editor"\n');
    expect(manifest.format).toBe("brewfile");
    expect(manifest.items.map((i) => [i.name, i.source])).toEqual([
      ["outil", "homebrew_formula"],
      ["nebula-editor", "homebrew_cask"],
    ]);
    expect(looksLikeBrewfile('{"a": "\\nbrew \\"x\\""}')).toBe(false);
  });
});
