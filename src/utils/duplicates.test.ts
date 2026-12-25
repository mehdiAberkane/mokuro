import { describe, expect, it } from "vitest";
import type { DuplicateGroup } from "../types/inventory";
import {
  isLastKept,
  parseExtensions,
  reclaimedBytes,
  selectAllBut,
  withoutFiles,
} from "./duplicates";

function group(storageIds: number[]): DuplicateGroup {
  return {
    id: "g",
    sizeBytes: 100,
    reclaimableBytes: (new Set(storageIds).size - 1) * 100,
    files: storageIds.map((storageId, index) => ({
      id: `f${index}`,
      name: `f${index}`,
      path: `/f${index}`,
      storageId,
      modifiedDate: null,
    })),
  };
}

describe("duplicates", () => {
  it("ne compte pas l'espace d'un clone tant qu'une copie partagée reste", () => {
    const clones = group([0, 0, 1]);
    expect(reclaimedBytes(clones, new Set(["f0"]))).toBe(0);
    expect(reclaimedBytes(clones, new Set(["f0", "f1"]))).toBe(100);
    expect(reclaimedBytes(clones, new Set(["f1", "f2"]))).toBe(100);
  });

  it("protège le dernier exemplaire non sélectionné", () => {
    const pair = group([0, 1]);
    expect(isLastKept(pair, "f0", new Set())).toBe(false);
    expect(isLastKept(pair, "f1", new Set(["f0"]))).toBe(true);
    expect(isLastKept(pair, "f0", new Set(["f0"]))).toBe(false);
  });

  it("garde le plus ancien ou le plus récent", () => {
    const three = group([0, 1, 2]);
    expect([...selectAllBut([three], "oldest")]).toEqual(["f1", "f2"]);
    expect([...selectAllBut([three], "newest")]).toEqual(["f0", "f1"]);
    expect(selectAllBut([group([0, 0])], "oldest").size).toBe(0);
  });

  it("met à jour les groupes après l'envoi vers la Corbeille", () => {
    const [left] = withoutFiles([group([0, 1, 2])], new Set(["f0"]));
    expect(left.files).toHaveLength(2);
    expect(left.reclaimableBytes).toBe(100);
    expect(withoutFiles([group([0, 1])], new Set(["f0"]))).toEqual([]);
  });

  it("lit une liste d'extensions", () => {
    expect(parseExtensions(" .JPG, png;*.gif jpg ")).toEqual(["jpg", "png", "gif"]);
    expect(parseExtensions("  ")).toEqual([]);
  });
});
