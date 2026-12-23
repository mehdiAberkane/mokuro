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
      details: [],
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

  it("summarizes the sensors of a Mac and keeps them all in the details", async () => {
    mockReadTemperatures.mockResolvedValueOnce({
      sensors: [
        { id: "mac:Puce", label: "Puce", kind: "cpu", celsius: 74.7, level: "warm" },
        { id: "mac:Disque", label: "Disque", kind: "disk", celsius: 43, level: "normal" },
      ],
      details: [
        { id: "a", label: "PMU tdie1", kind: "cpu", celsius: 74.7, level: "warm" },
        { id: "b", label: "PMU tdie2", kind: "cpu", celsius: 66.8, level: "normal" },
        { id: "c", label: "NAND CH0 temp", kind: "disk", celsius: 43, level: "normal" },
      ],
      sampledAtMs: 1,
      note: null,
    });

    render(<TemperaturesCard />);
    expect(await screen.findByText("Puce")).toBeTruthy();
    expect(screen.getByText("Le plus chaud de 2 capteurs")).toBeTruthy();
    expect(screen.getByText("1 capteur")).toBeTruthy();
    expect(screen.getByText(/^3 capteur\(s\)/)).toBeTruthy();
    expect(screen.getByText("PMU tdie2").closest("details")?.open).toBe(false);
  });

  it("shows an honest unavailable note when no sensor can be read", async () => {
    mockReadTemperatures.mockResolvedValueOnce({
      sensors: [],
      details: [],
      sampledAtMs: 1,
      note: "Aucun capteur thermique n'est lisible sans droits administrateur.",
    });

    render(<TemperaturesCard />);
    expect(
      await screen.findByText("Aucun capteur thermique n'est lisible sans droits administrateur."),
    ).toBeTruthy();
  });
});
