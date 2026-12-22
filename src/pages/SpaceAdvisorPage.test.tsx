import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { InstalledItem, OrphanScanReport } from "../types/inventory";
import { SpaceAdvisorPage } from "./SpaceAdvisorPage";

const mocks = vi.hoisted(() => ({
  scanOrphanLeftovers: vi.fn<() => Promise<OrphanScanReport>>(),
  trashOrphanLeftover: vi.fn<(id: string) => Promise<void>>(),
}));

vi.mock("../services/inventoryService", () => ({
  scanOrphanLeftovers: mocks.scanOrphanLeftovers,
  trashOrphanLeftover: mocks.trashOrphanLeftover,
}));

const GB = 1024 * 1024 * 1024;

const DORMANT_GAME: InstalledItem = {
  id: "steam:old",
  name: "Ancient Odyssey",
  kind: "game",
  source: "steam",
  publisher: "Studio",
  version: "1.0",
  installLocation: "D:\\Games\\Ancient",
  drive: "D:",
  sizeBytes: 30 * GB,
  sizeSource: "disk_exact",
  installDate: "2024-01-01",
  lastUsedAt: "2025-01-01",
  uninstallString: "steam://uninstall/999",
  displayIcon: null,
  iconCachePath: null,
  steamAppId: 999,
};

const UNKNOWN_USAGE: InstalledItem = {
  ...DORMANT_GAME,
  id: "reg:unknown",
  name: "Unknown Usage App",
  kind: "program",
  source: "registry_hklm_64",
  lastUsedAt: null,
  sizeBytes: 40 * GB,
};

describe("SpaceAdvisorPage", () => {
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    window.sessionStorage.clear();
    mocks.scanOrphanLeftovers.mockReset();
    mocks.trashOrphanLeftover.mockReset();
  });

  it("affiche les suggestions dormantes sans les usages inconnus et envoie vers la file ou la Corbeille", async () => {
    mocks.scanOrphanLeftovers.mockResolvedValue({
      items: [
        {
          id: "shader-1",
          name: "999",
          category: "steam_shadercache",
          path: "D:\\Steam\\steamapps\\shadercache\\999",
          sizeBytes: 4 * GB,
          lastModifiedDate: "2025-01-01",
          inactiveDays: 300,
          confidence: "high",
          reason: "Cache de shaders",
        },
      ],
      totalBytes: 4 * GB,
      highConfidenceCount: 1,
      scannedAtMs: Date.now(),
    });
    mocks.trashOrphanLeftover.mockResolvedValue(undefined);

    const onBatchUninstall = vi.fn();
    render(
      <SpaceAdvisorPage
        items={[DORMANT_GAME, UNKNOWN_USAGE]}
        drives={[{ drive: "D:", totalBytes: 500 * GB, freeBytes: 100 * GB, usedBytes: 400 * GB }]}
        privacyMode={false}
        onSelectItem={vi.fn()}
        onBatchUninstall={onBatchUninstall}
      />,
    );

    expect(screen.getByText("Ancient Odyssey")).toBeTruthy();
    expect(screen.queryByText("Unknown Usage App")).toBeNull();

    // Inclure caches & résidus
    fireEvent.click(screen.getByRole("button", { name: /Inclure caches & résidus/i }));
    await waitFor(() => {
      expect(screen.getByText("Cache reconstructible")).toBeTruthy();
    });

    // Pré-sélectionner pour l'objectif (25 Go par défaut -> prend 4 Go shader + 30 Go jeu)
    fireEvent.click(screen.getByRole("button", { name: /Pré-sélectionner pour l'objectif/i }));

    // Envoi vers la Corbeille avec confirmation
    fireEvent.click(screen.getByRole("button", { name: /Mettre à la Corbeille \(1\)/i }));
    fireEvent.click(screen.getByRole("button", { name: /Confirmer Corbeille/i }));
    await waitFor(() => {
      expect(mocks.trashOrphanLeftover).toHaveBeenCalledWith("shader-1");
    });

    // Envoi vers la file de désinstallation (MOK-39)
    fireEvent.click(
      screen.getByRole("button", { name: /Envoyer vers la file de désinstallation \(1\)/i }),
    );
    expect(onBatchUninstall).toHaveBeenCalledWith([DORMANT_GAME]);
  });
});
