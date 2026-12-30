import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { DriversSection } from "./DriversSection";
import { clearSessionState } from "../../hooks/useSessionState";

const mocks = vi.hoisted(() => ({
  listInstalledDrivers: vi.fn(),
  checkDriverUpdates: vi.fn(),
  openWindowsUpdateOptional: vi.fn(),
  createRestorePoint: vi.fn(),
}));

vi.mock("../../services/inventoryService", () => mocks);

describe("DriversSection", () => {
  beforeEach(() => {
    clearSessionState();
    window.localStorage.clear();
    vi.resetAllMocks();
  });

  afterEach(() => {
    cleanup();
  });

  it("affiche l'inventaire des pilotes, recherche les mises à jour Windows Update et permet de créer un point de restauration", async () => {
    const user = userEvent.setup();

    mocks.checkDriverUpdates.mockResolvedValueOnce({
      supported: true,
      updates: [
        {
          updateId: "drv-1",
          title: "Intel - Net - 23.60.1.2",
          driverClass: "Net",
          driverManufacturer: "Intel",
          driverModel: "Wi-Fi 6E",
          driverVerDate: "2026-09-01",
          isMandatory: false,
          maxDownloadBytes: 15_000_000,
        },
      ],
      checkedAtMs: 1,
      error: null,
    });
    mocks.listInstalledDrivers.mockResolvedValueOnce({
      supported: true,
      drivers: [
        {
          deviceName: "NVIDIA GeForce RTX",
          deviceClass: "Display",
          manufacturer: "NVIDIA",
          driverVersion: "32.0.15.6603",
          driverDate: "2026-10-15",
          isSigned: true,
          signer: "Microsoft",
        },
        {
          deviceName: "Legacy Audio",
          deviceClass: "MEDIA",
          manufacturer: "Acme",
          driverVersion: "1.0.0",
          driverDate: "2024-01-01",
          isSigned: false,
          signer: null,
        },
      ],
      totalCount: 2,
      unsignedCount: 1,
      scannedAtMs: 2,
      error: null,
    });
    mocks.createRestorePoint.mockResolvedValueOnce({
      created: true,
      message: "Point de restauration créé avec succès.",
    });
    mocks.openWindowsUpdateOptional.mockResolvedValueOnce(undefined);

    render(<DriversSection privacyMode={false} />);

    await user.click(screen.getByRole("button", { name: /Vérifier les pilotes \(Windows Update\)/i }));
    expect(await screen.findByText("Intel - Net - 23.60.1.2")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: /Installer via Windows Update/i }));
    expect(mocks.openWindowsUpdateOptional).toHaveBeenCalledTimes(1);

    await user.click(screen.getByRole("button", { name: /Créer un point de restauration/i }));
    await waitFor(() => {
      expect(mocks.createRestorePoint).toHaveBeenCalledWith("Avant mise à jour pilotes (Mokuro)");
      expect(screen.getByText("Point de restauration créé avec succès.")).toBeTruthy();
    });

    await user.click(screen.getByRole("button", { name: /Scanner les pilotes installés/i }));
    expect(await screen.findByText("NVIDIA GeForce RTX")).toBeTruthy();
    expect(screen.getByText("Legacy Audio")).toBeTruthy();

    await user.selectOptions(screen.getByLabelText("Filtrer par classe matérielle"), "Display");
    expect(screen.getByText("NVIDIA GeForce RTX")).toBeTruthy();
    expect(screen.queryByText("Legacy Audio")).toBeNull();
  });
});
