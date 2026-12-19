import { afterEach, describe, expect, it } from "vitest";
import { act, renderHook } from "@testing-library/react";
import {
  ITEM_ANNOTATIONS_STORAGE_SLOT,
  MAX_TAGS_PER_ITEM,
  normalizeAnnotation,
  parseAnnotations,
  resetItemAnnotationsCache,
  setItemNote,
  toggleItemTag,
  useItemAnnotation,
} from "./itemAnnotations";

afterEach(() => {
  localStorage.clear();
  resetItemAnnotationsCache();
});

describe("itemAnnotations", () => {
  it("cleans tags: spaces, duplicates whatever the case, count", () => {
    const many = Array.from({ length: MAX_TAGS_PER_ITEM + 4 }, (_, i) => `t${i}`);
    expect(normalizeAnnotation({ note: "", tags: ["  À   garder ", "à garder", 3, ""] })).toEqual({
      note: "",
      tags: ["À garder"],
    });
    expect(normalizeAnnotation({ note: "x", tags: many })?.tags).toHaveLength(MAX_TAGS_PER_ITEM);
    expect(normalizeAnnotation({ note: "   ", tags: [] })).toBeNull();
  });

  it("drops unreadable stores and entries", () => {
    expect(parseAnnotations("oops")).toEqual({});
    expect(parseAnnotations([{ note: "a" }])).toEqual({});
    expect(parseAnnotations({ a: { note: "ok", tags: [] }, b: { note: 5 } })).toEqual({
      a: { note: "ok", tags: [] },
    });
  });

  it("toggles tags, keeps notes and forgets an item once empty", () => {
    const { result } = renderHook(() => useItemAnnotation("steam:1"));
    act(() => toggleItemTag("steam:1", "Licence payée"));
    act(() => setItemNote("steam:1", "Clé dans le coffre"));
    expect(result.current.annotation).toEqual({ note: "Clé dans le coffre", tags: ["Licence payée"] });

    resetItemAnnotationsCache();
    expect(result.current.annotation?.tags).toEqual(["Licence payée"]);

    act(() => toggleItemTag("steam:1", "licence PAYÉE"));
    act(() => setItemNote("steam:1", ""));
    expect(result.current.annotation).toBeUndefined();
    expect(JSON.parse(localStorage.getItem(ITEM_ANNOTATIONS_STORAGE_SLOT)!)).toEqual({});
  });
});
