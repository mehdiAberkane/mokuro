import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { MiniSummary } from "../../services/miniWindowService";
import { MiniWindow } from "./MiniWindow";

const GIB = 1024 ** 3;
const SUMMARY: MiniSummary = {
  scan: {
    scannedAtMs: Date.now(),
    programCount: 42,
    gameCount: 7,
    totalBytes: 120 * GIB,
    updatesAvailable: 3,
  },
  disk: { totalBytes: 500 * GIB, freeBytes: 125 * GIB },
};

const mockGetSummary = vi.fn<() => Promise<MiniSummary>>();
const mockShowMain = vi.fn(() => Promise.resolve());
let emitSummaryChanged: () => void = () => {};

vi.mock("../../services/miniWindowService", () => ({
  getMiniSummary: () => mockGetSummary(),
  listenMiniSummary: (handler: () => void) => {
    emitSummaryChanged = handler;
    return Promise.resolve(() => {});
  },
  showMainWindow: () => mockShowMain(),
}));

describe("MiniWindow", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockGetSummary.mockResolvedValue(SUMMARY);
  });
  afterEach(cleanup);

  it("affiche l'espace libre et les chiffres du dernier scan", async () => {
    render(<MiniWindow />);
    expect(await screen.findByText("125 Go")).toBeTruthy();
    expect(screen.getByText("libres sur 500 Go")).toBeTruthy();
    expect(screen.getByRole("meter").getAttribute("aria-valuenow")).toBe("75");
    expect(screen.getByText("42")).toBeTruthy();
    expect(screen.getByText("7")).toBeTruthy();
    expect(screen.getByText("120 Go")).toBeTruthy();
    expect(screen.getByText("3")).toBeTruthy();
  });

  it("distingue « non vérifiées » de zéro mise à jour", async () => {
    mockGetSummary.mockResolvedValue({
      ...SUMMARY,
      scan: { ...SUMMARY.scan!, updatesAvailable: null },
    });
    render(<MiniWindow />);
    expect(await screen.findByText("Non vérifiées")).toBeTruthy();
  });

  it("sans scan terminé, garde l'espace disque et invite à scanner", async () => {
    mockGetSummary.mockResolvedValue({ ...SUMMARY, scan: null });
    render(<MiniWindow />);
    expect(await screen.findByText("Lancez un scan complet dans Mokuro")).toBeTruthy();
    expect(screen.getByText("125 Go")).toBeTruthy();
  });

  it("se met à jour quand un nouveau résumé est écrit", async () => {
    render(<MiniWindow />);
    await screen.findByText("42");
    mockGetSummary.mockResolvedValue({
      ...SUMMARY,
      scan: { ...SUMMARY.scan!, programCount: 43 },
    });
    await act(async () => emitSummaryChanged());
    expect(await screen.findByText("43")).toBeTruthy();
  });

  it("ouvre la fenêtre principale", async () => {
    render(<MiniWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Ouvrir Mokuro" }));
    expect(mockShowMain).toHaveBeenCalledOnce();
  });
});
