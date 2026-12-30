import { describe, expect, it } from "vitest";
import type {
  AuthenticodeInfo,
  BrowserCleanReport,
  OrphanLeftover,
  OrphanScanReport,
  SystemCleanReport,
} from "../types/inventory";
import {
  buildCleanupItems,
  removeOrphans,
  signatureProblem,
  unreadableBrowsers,
} from "./healthCheck";

const system: SystemCleanReport = {
  categories: ["user_temp", "macos_user_logs", "recycle_bin", "npm_cache"].map((id) => ({
    id,
    group: "system",
    label: id,
    description: "",
    path: "/x",
    sizeBytes: 10,
    fileCount: 1,
    available: true,
    requiresAdmin: false,
    defaultSelected: true,
    sampleEntries: [],
  })),
  totalBytes: 40,
  totalFiles: 4,
  scannedAtMs: 0,
};

const browsers: BrowserCleanReport = {
  browsers: [true, false].map((isRunning, index) => ({
    id: `b${index}`,
    name: `Nav ${index}`,
    isRunning,
    accessLimited: false,
    accessNote: null,
    profileCount: 1,
    totalBytes: 60,
    categories: (["cache", "history", "cookies"] as const).map((kind) => ({
      id: `b${index}:${kind}`,
      browserId: `b${index}`,
      kind,
      label: kind,
      description: "",
      sizeBytes: 20,
      fileCount: 1,
      defaultSelected: kind === "cache",
      note: null,
    })),
  })),
  totalBytes: 120,
  scannedAtMs: 0,
};

function orphan(id: string, extra: Partial<OrphanLeftover> = {}): OrphanLeftover {
  return {
    id,
    name: id,
    category: "appdata_local",
    path: `/x/${id}`,
    sizeBytes: 5,
    lastModifiedDate: null,
    inactiveDays: null,
    confidence: "high",
    reason: "",
    ...extra,
  };
}

const orphans: OrphanScanReport = {
  items: [
    orphan("ok"),
    orphan("moyen", { confidence: "medium" }),
    orphan("sauvegarde", { probableSaves: true }),
    orphan("sensible", { containsSensitiveFiles: true }),
    orphan("cache", { category: "mac_caches" }),
    orphan("vide", { sizeBytes: 0 }),
  ],
  totalBytes: 25,
  highConfidenceCount: 5,
  scannedAtMs: 0,
};

describe("healthCheck", () => {
  it("ne propose que des caches reconstructibles et des résidus sûrs", () => {
    const items = buildCleanupItems(system, browsers, orphans);
    expect(items.map((item) => item.key).sort()).toEqual([
      "browser:b0:cache",
      "browser:b1:cache",
      "orphan:ok",
      "system:user_temp",
    ]);
    expect(items.filter((item) => item.blocked).map((item) => item.key)).toEqual([
      "browser:b0:cache",
    ]);
  });

  it("retire les résidus mis à la Corbeille", () => {
    const left = removeOrphans(orphans, new Set(["ok"]));
    expect(left.items).toHaveLength(5);
    expect(left.totalBytes).toBe(20);
    expect(left.highConfidenceCount).toBe(4);
  });

  it("signale les signatures absentes, invalides ou non confirmées par Apple", () => {
    const info = (extra: Partial<AuthenticodeInfo>): AuthenticodeInfo => ({
      itemId: "a",
      binaryPath: null,
      status: "valid",
      signer: null,
      revocationChecked: true,
      viaCatalog: false,
      detail: "",
      ...extra,
    });
    expect(signatureProblem(info({}))).toBeNull();
    expect(signatureProblem(info({ status: "unavailable" }))).toBeNull();
    expect(signatureProblem(info({ status: "unsigned" }))).toBe("Non signé");
    expect(signatureProblem(info({ status: "invalid" }))).toBe("Signature invalide");
    const mac = { distribution: "ad_hoc", teamId: null, notarized: null } as const;
    expect(signatureProblem(info({ mac }))).toBe("Auteur non confirmé par Apple");
  });

  it("nomme les navigateurs illisibles, pas Safari dont seul l'historique est protégé", () => {
    const [first, second] = browsers.browsers;
    const report = {
      ...browsers,
      browsers: [
        { ...first, accessLimited: true, profileCount: 0 },
        { ...second, accessLimited: true },
      ],
    };
    expect(unreadableBrowsers(report)).toEqual(["Nav 0"]);
    expect(unreadableBrowsers(null)).toEqual([]);
  });

  it("distingue un navigateur en arrière-plan (Startup Boost) d'un navigateur ouvert", () => {
    const bgBrowsers: BrowserCleanReport = {
      browsers: [
        {
          ...browsers.browsers[0],
          id: "edge",
          name: "Microsoft Edge",
          isRunning: true,
          runningInBackground: true,
        },
      ],
      totalBytes: 60,
      scannedAtMs: 0,
    };
    const items = buildCleanupItems(null, bgBrowsers, null);
    expect(items).toHaveLength(1);
    expect(items[0].blocked).toBe("Microsoft Edge tourne en arrière-plan (Startup Boost).");
    expect(items[0].browserId).toBe("edge");
    expect(items[0].runningInBackground).toBe(true);
  });
});
