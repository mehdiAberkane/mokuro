import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createUpdateBatcher } from "./updateBatcher";

describe("createUpdateBatcher", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("applies bursts once per interval and keeps the last value per id", () => {
    const apply = vi.fn();
    const batcher = createUpdateBatcher<{ id: string; v: number }>(apply, 250);

    batcher.push([{ id: "a", v: 1 }]);
    vi.advanceTimersByTime(100);
    batcher.push([{ id: "a", v: 2 }, { id: "b", v: 3 }]);
    expect(apply).not.toHaveBeenCalled();

    vi.advanceTimersByTime(150);
    expect(apply).toHaveBeenCalledTimes(1);
    expect([...apply.mock.calls[0][0].values()]).toEqual([
      { id: "a", v: 2 },
      { id: "b", v: 3 },
    ]);
  });

  it("flushes immediately without a second call, and drops pending updates on cancel", () => {
    const apply = vi.fn();
    const batcher = createUpdateBatcher<{ id: string }>(apply, 250);

    batcher.push([{ id: "a" }]);
    batcher.flush();
    vi.advanceTimersByTime(500);
    expect(apply).toHaveBeenCalledTimes(1);

    batcher.push([{ id: "b" }]);
    batcher.cancel();
    vi.advanceTimersByTime(500);
    expect(apply).toHaveBeenCalledTimes(1);
  });
});
