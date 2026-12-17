import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { LeftoversPage } from "./LeftoversPage";
import { clearSessionState } from "../hooks/useSessionState";

const mockScanOrphans = vi.fn();
const mockOpenOrphan = vi.fn();
const mockTrashOrphan = vi.fn();

vi.mock("../services/inventoryService", () => ({
  scanOrphanLeftovers: () => mockScanOrphans(),
  openOrphanLocation: (...args: unknown[]) => mockOpenOrphan(...args),
  trashOrphanLeftover: (...args: unknown[]) => mockTrashOrphan(...args),
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  clearSessionState();
});

describe("LeftoversPage", () => {
  it("scans orphan leftovers, filters by confidence, and sends to Recycle Bin after confirmation", async () => {
    const user = userEvent.setup();

    mockScanOrphans.mockResolvedValueOnce({
      items: [
        {
          id: "orphan:aaa111",
          name: "OldRemovedSuite",
          category: "appdata_local",
          path: "C:\\Users\\Alice\\AppData\\Local\\OldRemovedSuite",
          sizeBytes: 45 * 1024 * 1024,
          lastModifiedDate: "2025-06-10",
          inactiveDays: 500,
          confidence: "high",
          reason: "Aucun programme correspondant détecté et inactif depuis 500 jours.",
        },
        {
          id: "orphan:bbb222",
          name: "RecentMysteryTool",
          category: "appdata_roaming",
          path: "C:\\Users\\Alice\\AppData\\Roaming\\RecentMysteryTool",
          sizeBytes: 5 * 1024 * 1024,
          lastModifiedDate: "2026-12-01",
          inactiveDays: 2,
          confidence: "low",
          reason: "Modifié récemment (il y a 2 j) — vérifier qu'il ne s'agit pas d'un outil portable.",
        },
      ],
      totalBytes: 50 * 1024 * 1024,
      highConfidenceCount: 1,
      scannedAtMs: 1_796_300_000_000,
    });
    mockTrashOrphan.mockResolvedValueOnce(undefined);

    render(<LeftoversPage privacyMode={true} />);

    await user.click(screen.getByRole("button", { name: "Analyser les résidus" }));

    expect(await screen.findByText("OldRemovedSuite")).toBeTruthy();
    // En mode confidentialité, le nom d'utilisateur doit être masqué
    expect(screen.getByText("%LOCALAPPDATA%\\OldRemovedSuite")).toBeTruthy();

    // Filtrer sur confiance élevée
    await user.click(screen.getByRole("button", { name: "Élevée" }));
    expect(screen.queryByText("RecentMysteryTool")).toBeNull();

    // Ouvrir la confirmation Corbeille puis confirmer
    await user.click(screen.getByRole("button", { name: "Corbeille…" }));
    expect(screen.getByRole("button", { name: "Confirmer (Corbeille)" })).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Confirmer (Corbeille)" }));
    expect(mockTrashOrphan).toHaveBeenCalledWith("orphan:aaa111");
    expect(screen.queryByText("OldRemovedSuite")).toBeNull();
  });

  it("locks each row on its own while it goes to the Recycle Bin", async () => {
    const user = userEvent.setup();
    const leftover = (id: string, name: string) => ({
      id,
      name,
      category: "appdata_local",
      path: `C:\\Users\\Alice\\AppData\\Local\\${name}`,
      sizeBytes: 1024 * 1024,
      lastModifiedDate: null,
      inactiveDays: null,
      confidence: "high",
      reason: "Aucun programme correspondant.",
    });
    mockScanOrphans.mockResolvedValueOnce({
      items: [leftover("orphan:a", "ToolA"), leftover("orphan:b", "ToolB")],
      totalBytes: 2 * 1024 * 1024,
      highConfidenceCount: 2,
      scannedAtMs: 1,
    });
    const finish: Array<() => void> = [];
    mockTrashOrphan.mockImplementation(
      () => new Promise<void>((resolve) => finish.push(resolve)),
    );

    render(<LeftoversPage />);
    await user.click(screen.getByRole("button", { name: "Analyser les résidus" }));
    await screen.findByText("ToolA");
    const trashButtons = () =>
      screen.getAllByRole<HTMLButtonElement>("button", { name: "Corbeille…" });

    await user.click(trashButtons()[0]);
    await user.dblClick(screen.getByRole("button", { name: "Confirmer (Corbeille)" }));
    expect(mockTrashOrphan).toHaveBeenCalledTimes(1);

    // La seconde ligne reste utilisable et ne déverrouille pas la première.
    await user.click(trashButtons()[1]);
    await user.click(screen.getByRole("button", { name: "Confirmer (Corbeille)" }));
    expect(mockTrashOrphan.mock.calls).toEqual([["orphan:a"], ["orphan:b"]]);
    expect(trashButtons().map((button) => button.disabled)).toEqual([true, true]);

    finish[1]();
    await vi.waitFor(() => expect(screen.queryByText("ToolB")).toBeNull());
    expect(trashButtons().map((button) => button.disabled)).toEqual([true]);
    finish[0]();
    await vi.waitFor(() => expect(screen.queryByText("ToolA")).toBeNull());
  });
});
