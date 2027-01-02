import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import App from "./App";
import { clearSessionState } from "./hooks/useSessionState";
import type {
  HistorySnapshot,
  HistorySummary,
  InstalledItem,
  InventorySnapshot,
  SizeUpdateBatch,
} from "./types/inventory";

interface PendingScan {
  scanId: number;
  resolve: (snapshot: InventorySnapshot) => void;
  reject: (error: Error) => void;
}

const scans: PendingScan[] = [];
const mockSetPrivacyMode = vi.fn((_enabled: boolean) => Promise.resolve());
const mockListScanHistory = vi.fn(() => Promise.resolve([] as HistorySummary[]));
const mockGetScanHistorySnapshot = vi.fn(
  (_at: number): Promise<HistorySnapshot | null> => Promise.resolve(null),
);
let emitSizes: (batch: SizeUpdateBatch) => void = () => {};
let emitUninstallFinished: () => void = () => {};

vi.mock("./services/inventoryService", () => ({
  fetchAppInfo: () => Promise.reject(new Error("hors Tauri")),
  getSettings: () => Promise.resolve({ customPortableDirs: [], privacyMode: false }),
  getCachedInventory: () => Promise.resolve(null),
  scanInstalledPrograms: (scanId: number) =>
    new Promise((resolve, reject) => scans.push({ scanId, resolve, reject })),
  listenSizeUpdates: (handler: typeof emitSizes) => {
    emitSizes = handler;
    return Promise.resolve(() => {});
  },
  listenIconUpdates: () => Promise.resolve(() => {}),
  listenTrayNavigate: () => Promise.resolve(() => {}),
  listenTrayRescan: () => Promise.resolve(() => {}),
  listenUninstallFinished: (handler: (event: unknown) => void) => {
    emitUninstallFinished = () => handler({ itemId: "x", itemName: "X", exitCode: 0 });
    return Promise.resolve(() => {});
  },
  setPrivacyMode: (enabled: boolean) => mockSetPrivacyMode(enabled),
  listScanHistory: () => mockListScanHistory(),
  getScanHistorySnapshot: (at: number) => mockGetScanHistorySnapshot(at),
}));

vi.mock("./services/updaterService", async (importOriginal) => ({
  ...(await importOriginal<object>()),
  checkForAppUpdate: () => Promise.resolve(null),
}));

function snapshot(name: string): InventorySnapshot {
  const item: InstalledItem = {
    id: "app",
    name,
    kind: "program",
    source: "registry_hklm_64",
    publisher: null,
    version: "1.0",
    installLocation: null,
    drive: null,
    sizeBytes: null,
    sizeSource: "unknown",
    installDate: null,
    lastUsedAt: null,
    uninstallString: null,
    displayIcon: null,
    steamAppId: null,
  };
  return { items: [item], drives: [], scannedAtMs: 1, scanDurationMs: 1 };
}

function sizeBatch(scanId: number, gigabytes: number): SizeUpdateBatch {
  const sizeBytes = gigabytes * 1024 ** 3;
  return {
    scanId,
    updates: [{ id: "app", sizeBytes, sizeSource: "disk_exact" }],
    completed: 1,
    total: 1,
    done: true,
  };
}

beforeEach(async () => {
  scans.length = 0;
  render(<App />);
  await vi.waitFor(() => expect(scans).toHaveLength(1));
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  clearSessionState();
});

describe("App", () => {
  it("ignores the inventory, the sizes and the failure of a replaced scan", async () => {
    act(() => emitUninstallFinished());
    expect(scans).toHaveLength(2);
    const [first, second] = scans;
    expect(second.scanId).toBeGreaterThan(first.scanId);

    await act(async () => second.resolve(snapshot("Inventaire récent")));
    await act(async () => first.resolve(snapshot("Inventaire périmé")));
    expect(screen.getAllByText("Inventaire récent").length).toBeGreaterThan(0);
    expect(screen.queryByText("Inventaire périmé")).toBeNull();

    act(() => emitSizes(sizeBatch(first.scanId, 7)));
    expect(document.body.textContent).not.toMatch(/\b7([.,]0+)? Go/);
    act(() => emitSizes(sizeBatch(second.scanId, 3)));
    expect(document.body.textContent).toMatch(/\b3([.,]0+)? Go/);
  });

  it("keeps the sizes received before the inventory of the same scan", async () => {
    act(() => emitSizes(sizeBatch(scans[0].scanId, 5)));
    await act(async () => scans[0].resolve(snapshot("Outil")));
    expect(document.body.textContent).toMatch(/\b5([.,]0+)? Go/);
  });

  it("does not show the error of a replaced scan", async () => {
    act(() => emitUninstallFinished());
    await act(async () => scans[0].reject(new Error("ancien scan")));
    expect(screen.queryByText(/ancien scan/)).toBeNull();
    await act(async () => scans[1].reject(new Error("scan courant")));
    expect(screen.getByText(/scan courant/)).toBeTruthy();
  });

  it("disables refresh while scanning and saves the privacy mode once per click", async () => {
    const refresh = () =>
      screen.getByRole<HTMLButtonElement>("button", { name: "Rafraîchir l'inventaire" });
    expect(refresh().disabled).toBe(true);
    await act(async () => scans[0].resolve(snapshot("Outil")));
    expect(refresh().disabled).toBe(false);

    await userEvent.setup().click(screen.getByRole("button", { name: /Capture/ }));
    expect(mockSetPrivacyMode.mock.calls).toEqual([[true]]);
  });

  it("marks items absent from the previous recorded scan as new", async () => {
    mockListScanHistory.mockResolvedValue([
      { scannedAtMs: 0, itemCount: 1, totalBytes: 0, bytesByDrive: {}, gamesBytes: 0, programsBytes: 0, storeBytes: 0 },
    ]);
    mockGetScanHistorySnapshot.mockResolvedValue({ scannedAtMs: 0, items: [] });
    await act(async () => scans[0].resolve(snapshot("Outil neuf")));
    const nav = screen.getByRole("navigation", { name: "Navigation principale" });
    await userEvent.setup().click(within(nav).getByRole("button", { name: /Logiciels/ }));

    expect(await screen.findByText("Nouveau")).toBeTruthy();
    expect(mockGetScanHistorySnapshot).toHaveBeenCalledWith(0);
  });

  it("opens the command palette with Ctrl+K and rescans with F5 instead of reloading", async () => {
    await act(async () => scans[0].resolve(snapshot("Outil")));
    const user = userEvent.setup();

    await user.keyboard("{Control>}k{/Control}");
    await user.keyboard("stock{Enter}");
    expect(screen.queryByRole("dialog", { name: "Palette de commandes" })).toBeNull();
    expect(screen.getByRole("heading", { name: "Analyse du stockage" })).toBeTruthy();

    await user.keyboard("{Control>}f{/Control}");
    expect(document.activeElement).toBe(screen.getByLabelText("Recherche globale"));

    const event = new KeyboardEvent("keydown", { key: "F5", cancelable: true });
    act(() => {
      window.dispatchEvent(event);
    });
    expect(event.defaultPrevented).toBe(true);
    expect(scans).toHaveLength(2);
  });
});
