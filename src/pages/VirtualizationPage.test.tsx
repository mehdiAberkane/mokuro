import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { VirtualizationPage } from "./VirtualizationPage";
import { clearSessionState } from "../hooks/useSessionState";

const mocks = vi.hoisted(() => ({
  scanVirtualization: vi.fn(),
  cancelVirtualizationScan: vi.fn(),
  openVirtualizationLocation: vi.fn(),
  deleteVirtualizationItem: vi.fn(),
}));

vi.mock("../services/inventoryService", () => mocks);

describe("VirtualizationPage", () => {
  beforeEach(() => {
    clearSessionState();
    window.localStorage.clear();
    vi.resetAllMocks();
  });

  afterEach(() => {
    cleanup();
  });

  it("affiche les VM et images Docker, bloque les éléments actifs et supprime après confirmation", async () => {
    const user = userEvent.setup();

    mocks.scanVirtualization.mockResolvedValueOnce({
      items: [
        {
          id: "vm:1",
          engine: "vmware",
          kind: "vm",
          name: "Ubuntu-Prod",
          subtitle: "Machine virtuelle VMware",
          sizeBytes: 12_000_000_000,
          lastUsedDate: "2026-12-28",
          running: true,
          runningReason: "Verrou actif (.lck) détecté : VM en cours d'exécution.",
          path: "C:\\Users\\Alice\\Documents\\Virtual Machines\\Ubuntu-Prod",
          canOpenLocation: true,
          canDelete: false,
          deleteMode: "trash",
        },
        {
          id: "docker:img:abc",
          engine: "docker",
          kind: "docker_image",
          name: "postgres:16",
          subtitle: "Image Docker (abc123456789)",
          sizeBytes: 420_000_000,
          lastUsedDate: "2026-11-10",
          running: false,
          runningReason: null,
          path: null,
          canOpenLocation: false,
          canDelete: true,
          deleteMode: "docker_rmi",
        },
      ],
      totalBytes: 12_420_000_000,
      docker: {
        installed: true,
        daemonRunning: true,
        diskPath: null,
        diskSizeBytes: null,
        note: null,
      },
      customDirs: [],
      scannedAtMs: 1,
      cancelled: false,
    });
    mocks.deleteVirtualizationItem.mockResolvedValueOnce("Image Docker supprimée.");

    render(<VirtualizationPage privacyMode={true} />);

    await user.click(screen.getByRole("button", { name: "Scanner les VM et Docker" }));

    expect(await screen.findByText("Ubuntu-Prod")).toBeTruthy();
    expect(screen.getByText("postgres:16")).toBeTruthy();
    // Mode confidentialité : nom d'utilisateur masqué
    expect(screen.queryByText(/Alice/)).toBeNull();

    const deleteButtons = screen.getAllByRole<HTMLButtonElement>("button", { name: "Supprimer…" });
    expect(deleteButtons[0].disabled).toBe(true);
    expect(deleteButtons[1].disabled).toBe(false);

    await user.click(deleteButtons[1]);
    expect(mocks.deleteVirtualizationItem).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Confirmer la suppression" }));
    await waitFor(() => {
      expect(mocks.deleteVirtualizationItem).toHaveBeenCalledWith("docker:img:abc");
      expect(screen.queryByText("postgres:16")).toBeNull();
    });
  });
});
