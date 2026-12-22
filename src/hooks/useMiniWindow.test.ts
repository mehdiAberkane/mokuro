import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { useMiniWindow } from "./useMiniWindow";

const mockToggle = vi.fn(() => Promise.resolve(true));
const mockListen = vi.fn();
let emitOpen: (open: boolean) => void = () => {};

vi.mock("../services/miniWindowService", () => ({
  toggleMiniWindow: () => mockToggle(),
  isMiniWindowOpen: () => Promise.resolve(false),
  listenMiniWindow: (handler: (open: boolean) => void) => {
    mockListen();
    emitOpen = handler;
    return Promise.resolve(() => {});
  },
}));

describe("useMiniWindow", () => {
  beforeEach(() => vi.clearAllMocks());
  afterEach(cleanup);

  it("n'expose rien et n'écoute rien là où la mini-fenêtre n'est pas proposée", () => {
    const { result } = renderHook(() => useMiniWindow(false));
    expect(result.current).toBeUndefined();
    expect(mockListen).not.toHaveBeenCalled();
  });

  it("suit l'ouverture par le bouton et la fermeture par la mini-fenêtre", async () => {
    const { result } = renderHook(() => useMiniWindow(true));
    await act(async () => {});
    expect(result.current?.open).toBe(false);

    act(() => result.current?.onToggle());
    await waitFor(() => expect(result.current?.open).toBe(true));

    act(() => emitOpen(false));
    expect(result.current?.open).toBe(false);
  });
});
