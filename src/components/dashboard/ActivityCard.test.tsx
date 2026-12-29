import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, act } from "@testing-library/react";
import { ActivityCard } from "./ActivityCard";
import type { SystemActivitySnapshot } from "../../types/inventory";

vi.mock("../../services/inventoryService", () => ({
  readSystemActivity: vi.fn(),
}));

import { readSystemActivity } from "../../services/inventoryService";

const FIRST_SAMPLE: SystemActivitySnapshot = {
  ramUsedBytes: 8 * 1024 ** 3,
  ramTotalBytes: 16 * 1024 ** 3,
  ramPercent: 50,
  cpuPercent: null,
  swapUsedBytes: 1024 ** 3,
  swapTotalBytes: 4 * 1024 ** 3,
  topRam: [
    { name: "Visual Studio Code", memoryBytes: 2 * 1024 ** 3, cpuPercent: null, processCount: 4 },
  ],
  topCpu: [],
  cpuReady: false,
  sampledAtMs: 1_000,
};

const SECOND_SAMPLE: SystemActivitySnapshot = {
  ...FIRST_SAMPLE,
  cpuPercent: 31.4,
  topCpu: [
    { name: "Microsoft Edge", memoryBytes: 1024 ** 3, cpuPercent: 12.3, processCount: 6 },
  ],
  cpuReady: true,
  sampledAtMs: 5_000,
};

describe("ActivityCard", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("affiche RAM, swap, attend la 2e lecture pour le CPU et arrête le polling au démontage", async () => {
    vi.mocked(readSystemActivity)
      .mockResolvedValueOnce(FIRST_SAMPLE)
      .mockResolvedValueOnce(SECOND_SAMPLE);

    const { unmount } = render(<ActivityCard />);

    await act(async () => {
      await Promise.resolve();
    });

    expect(screen.getByText("50 %")).toBeTruthy();
    expect(screen.getByText("Calcul…")).toBeTruthy();
    expect(screen.getByText("Visual Studio Code")).toBeTruthy();

    await act(async () => {
      vi.advanceTimersByTime(4000);
      await Promise.resolve();
    });

    expect(screen.getByText("31 %")).toBeTruthy();
    expect(screen.getByText("Microsoft Edge")).toBeTruthy();
    expect(screen.getByText("12.3 %")).toBeTruthy();

    unmount();
    const callsAfterUnmount = vi.mocked(readSystemActivity).mock.calls.length;
    await act(async () => {
      vi.advanceTimersByTime(12000);
      await Promise.resolve();
    });
    expect(vi.mocked(readSystemActivity).mock.calls.length).toBe(callsAfterUnmount);
  });

  it("affiche Indisponible si une mesure échoue sans planter la carte", async () => {
    vi.mocked(readSystemActivity).mockRejectedValueOnce(new Error("hors Tauri"));

    render(<ActivityCard />);

    await act(async () => {
      await Promise.resolve();
    });

    expect(screen.getByText(/Mesures indisponibles/i)).toBeTruthy();
  });
});
