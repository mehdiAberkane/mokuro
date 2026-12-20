import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { TemperaturesCard } from "./TemperaturesCard";

const mockReadTemperatures = vi.fn();

vi.mock("../../services/inventoryService", () => ({
  readTemperatures: () => mockReadTemperatures(),
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("TemperaturesCard", () => {
  it("renders sensors with thermal levels and stops polling on unmount", async () => {
    const clearSpy = vi.spyOn(window, "clearInterval");
    mockReadTemperatures.mockResolvedValueOnce({
      sensors: [
        { id: "gpu:0", label: "RTX 4070", kind: "gpu", celsius: 64.2, level: "normal" },
        { id: "disk:0", label: "Samsung 990 Pro", kind: "disk", celsius: 54.0, level: "warm" },
        { id: "cpu:0", label: "Apple M3", kind: "cpu", celsius: 88.4, level: "critical" },
      ],
      sampledAtMs: 1_700_000_000_000,
      note: null,
    });

    const { unmount } = render(<TemperaturesCard />);
    expect(await screen.findByText("RTX 4070")).toBeTruthy();
    expect(screen.getByText("64 °C")).toBeTruthy();
    expect(screen.getByText("Normal")).toBeTruthy();
    expect(screen.getByText("Samsung 990 Pro")).toBeTruthy();
    expect(screen.getByText("54 °C")).toBeTruthy();
    expect(screen.getByText("Chaud")).toBeTruthy();
    expect(screen.getByText("88 °C")).toBeTruthy();
    expect(screen.getByText("Critique")).toBeTruthy();

    unmount();
    expect(clearSpy).toHaveBeenCalled();
  });

  it("shows an honest unavailable note when no sensor can be read", async () => {
    mockReadTemperatures.mockResolvedValueOnce({
      sensors: [],
      sampledAtMs: 1,
      note: "Aucun capteur thermique n'est lisible sans droits administrateur.",
    });

    render(<TemperaturesCard />);
    expect(
      await screen.findByText("Aucun capteur thermique n'est lisible sans droits administrateur."),
    ).toBeTruthy();
  });
});
