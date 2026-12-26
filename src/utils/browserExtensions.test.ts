import { describe, expect, it } from "vitest";
import type { BrowserExtension, ExtensionBrowser } from "../types/inventory";
import {
  managementAddress,
  matchesFilter,
  matchesQuery,
  profileLabel,
  reasonsToCheck,
  summarizePermissions,
} from "./browserExtensions";

const BASE: BrowserExtension = {
  key: "firefox:p:a@example.org",
  extensionId: "a@example.org",
  name: "Exemple",
  version: null,
  description: null,
  browserId: "firefox",
  profileId: "p",
  enabled: null,
  source: "store",
  provider: null,
  unsigned: false,
  permissions: [],
  allSites: false,
  hosts: [],
  hostCount: 0,
  permissionsKnown: true,
};

const FIREFOX: ExtensionBrowser = {
  id: "firefox",
  name: "Mozilla Firefox",
  accessDenied: false,
  profiles: [{ id: "p", name: "Alice" }],
  extensionsPage: "about:addons",
};

describe("browserExtensions", () => {
  it("sépare les accès sensibles des autres et garde le nom brut des autorisations inconnues", () => {
    const summary = summarizePermissions({
      ...BASE,
      hostCount: 2,
      permissions: ["tabs", "proxy", "constructor"],
    });
    expect(summary.sensitive).toEqual(["Modifie la connexion (proxy)"]);
    expect(summary.others).toEqual([
      "Accède à 2 adresses de sites",
      "Voit l'adresse des onglets ouverts",
      "constructor",
    ]);
  });

  it("signale l'origine et la signature, pas les autorisations", () => {
    expect(reasonsToCheck({ ...BASE, allSites: true })).toEqual([]);
    expect(reasonsToCheck({ ...BASE, source: "policy" })).toEqual([]);
    expect(reasonsToCheck({ ...BASE, source: "unpacked", unsigned: true })).toHaveLength(2);
  });

  it("ne classe pas un état inconnu parmi les désactivées", () => {
    expect(matchesFilter(BASE, "disabled")).toBe(false);
    expect(matchesFilter({ ...BASE, enabled: false }, "disabled")).toBe(true);
    expect(matchesQuery(BASE, " EXEMPLE ")).toBe(true);
  });

  it("masque le profil et compose l'adresse selon le navigateur", () => {
    expect(profileLabel(FIREFOX, "p", true)).toBe("Profil 1");
    expect(profileLabel(FIREFOX, "p", false)).toBe("Alice");
    expect(managementAddress(FIREFOX, BASE)).toBe("about:addons");
    expect(managementAddress({ ...FIREFOX, extensionsPage: null }, BASE)).toBeNull();
  });
});
