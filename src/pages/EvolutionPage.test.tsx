import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { HistoryItem, HistorySnapshot, HistorySummary } from "../types/inventory";
import { EvolutionPage } from "./EvolutionPage";

const GB = 1024 ** 3;
const DAY = 24 * 60 * 60 * 1000;
const T = [10 * DAY, 30 * DAY, 45 * DAY];

const mockList = vi.fn<() => Promise<HistorySummary[]>>();
const mockSnapshot = vi.fn<(at: number) => Promise<HistorySnapshot | null>>();

vi.mock("../services/inventoryService", () => ({
  listScanHistory: () => mockList(),
  getScanHistorySnapshot: (at: number) => mockSnapshot(at),
}));

const item = (id: string, version: string, sizeBytes: number, drive = "C:"): HistoryItem => ({
  id,
  name: id,
  version,
  kind: "program",
  source: "registry_hklm_64",
  drive,
  sizeBytes,
  sizeSource: "disk_exact",
});

const SNAPSHOTS: Record<number, HistorySnapshot> = {
  [T[0]]: { scannedAtMs: T[0], items: [item("Editor", "1.0", 1 * GB), item("OldGame", "1", 20 * GB, "D:")] },
  [T[1]]: { scannedAtMs: T[1], items: [item("Editor", "1.0", 2 * GB)] },
  [T[2]]: {
    scannedAtMs: T[2],
    items: [item("Editor", "1.1", 6 * GB), item("NewTool", "3", 1 * GB)],
  },
};

const summaryOf = (s: HistorySnapshot): HistorySummary => {
  const bytesByDrive: Record<string, number> = {};
  for (const i of s.items) bytesByDrive[i.drive ?? "?"] = (bytesByDrive[i.drive ?? "?"] ?? 0) + (i.sizeBytes ?? 0);
  const total = s.items.reduce((sum, i) => sum + (i.sizeBytes ?? 0), 0);
  return {
    scannedAtMs: s.scannedAtMs,
    itemCount: s.items.length,
    totalBytes: total,
    bytesByDrive,
    gamesBytes: 0,
    programsBytes: total,
    storeBytes: 0,
  };
};

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("EvolutionPage", () => {
  it("explains that history starts when fewer than two scans are recorded", async () => {
    mockList.mockResolvedValue([summaryOf(SNAPSHOTS[T[2]])]);
    render(<EvolutionPage scannedAtMs={T[2]} />);
    expect(await screen.findByText("L'historique commence")).toBeTruthy();
  });

  it("compares the latest scan with one a month back, then with a chosen scan", async () => {
    mockList.mockResolvedValue(T.map((t) => summaryOf(SNAPSHOTS[t])));
    mockSnapshot.mockImplementation((at) => Promise.resolve(SNAPSHOTS[at] ?? null));
    render(<EvolutionPage scannedAtMs={T[2]} />);

    // Par défaut : du scan d'il y a au moins 30 jours (T0) au dernier (T2).
    const grown = (await screen.findByText("Ont le plus grossi")).closest("div")!;
    expect(within(grown).getByText("Editor")).toBeTruthy();
    expect(within(grown).getByText(/\+5(,0)? Go/)).toBeTruthy();
    expect(screen.getByText("NewTool")).toBeTruthy();
    expect(screen.getByText("OldGame")).toBeTruthy();
    expect(screen.getByText("1.0 → 1.1")).toBeTruthy();
    expect(screen.getByRole("img", { name: /par lecteur/ })).toBeTruthy();

    await userEvent.setup().selectOptions(screen.getByLabelText("Scan de départ"), String(T[1]));
    expect(await screen.findByText(/\+4(,0)? Go/)).toBeTruthy();
    expect(screen.queryByText("OldGame")).toBeNull();
    expect(mockSnapshot).toHaveBeenCalledWith(T[1]);
  });
});
