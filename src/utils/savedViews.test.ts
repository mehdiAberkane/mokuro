import { afterEach, describe, expect, it } from "vitest";
import { act, renderHook } from "@testing-library/react";
import {
  MAX_SAVED_VIEWS,
  SAVED_VIEWS_STORAGE_SLOT,
  parseSavedView,
  resetSavedViewsCache,
  sameViewState,
  useSavedViews,
  type ViewState,
} from "./savedViews";

const STATE: ViewState = {
  kind: "game",
  source: "all",
  drive: "D:",
  publisher: "all",
  sizeBucket: "gt_10gb",
  activity: "dormant_90d",
  startup: "all",
  sortField: "size",
  sortDirection: "desc",
  searchQuery: "",
};

afterEach(() => {
  localStorage.clear();
  resetSavedViewsCache();
});

describe("savedViews", () => {
  it("rejects damaged or unknown entries", () => {
    const valid = { id: "a", name: " Gros jeux ", scope: "game", state: STATE };
    expect(parseSavedView(valid)?.name).toBe("Gros jeux");
    expect(parseSavedView({ ...valid, scope: "other" })).toBeNull();
    expect(parseSavedView({ ...valid, name: "  " })).toBeNull();
    expect(parseSavedView({ ...valid, state: { ...STATE, sortField: "evil" } })).toBeNull();
    expect(parseSavedView({ ...valid, state: { ...STATE, searchQuery: "x".repeat(500) } })).toBeNull();
    expect(parseSavedView(null)).toBeNull();
  });

  it("saves per list, replaces a view of the same name and survives a reload", () => {
    const games = renderHook(() => useSavedViews("game"));
    const programs = renderHook(() => useSavedViews("program"));

    act(() => {
      games.result.current.save("Gros jeux", { ...STATE, searchQuery: "  forge " });
    });
    act(() => {
      games.result.current.save("gros JEUX", { ...STATE, drive: "C:" });
    });
    expect(games.result.current.views).toHaveLength(1);
    expect(games.result.current.views[0].state.drive).toBe("C:");
    expect(programs.result.current.views).toEqual([]);

    resetSavedViewsCache();
    const reloaded = renderHook(() => useSavedViews("game"));
    expect(reloaded.result.current.views.map((v) => v.name)).toEqual(["gros JEUX"]);

    act(() => reloaded.result.current.remove(reloaded.result.current.views[0].id));
    expect(JSON.parse(localStorage.getItem(SAVED_VIEWS_STORAGE_SLOT)!)).toEqual([]);
  });

  it("ignores an unreadable store and caps the number of views", () => {
    localStorage.setItem(SAVED_VIEWS_STORAGE_SLOT, "{not json");
    const hook = renderHook(() => useSavedViews("all"));
    expect(hook.result.current.views).toEqual([]);
    act(() => {
      for (let i = 0; i < MAX_SAVED_VIEWS + 3; i++) hook.result.current.save(`Vue ${i}`, STATE);
    });
    expect(hook.result.current.views).toHaveLength(MAX_SAVED_VIEWS);
    expect(hook.result.current.full).toBe(true);
  });

  it("compares states, ignoring spaces around the search", () => {
    expect(sameViewState(STATE, { ...STATE, searchQuery: "  " })).toBe(true);
    expect(sameViewState(STATE, { ...STATE, sortDirection: "asc" })).toBe(false);
  });
});
