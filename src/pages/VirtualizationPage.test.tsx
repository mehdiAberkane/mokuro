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
  openFullDiskAccessSettings: vi.fn(),
}));

vi.mock("../services/inventoryService", () => ({
  scanVirtualization: mocks.scanVirtualization,
  cancelVirtualizationScan: mocks.cancelVirtualizationScan,
  openVirtualizationLocation: mocks.openVirtualizationLocation,
  deleteVirtualizationItem: mocks.deleteVirtualizationItem,
}));
vi.mock("../services/fullDiskAccessService", () => ({
  openFullDiskAccessSettings: mocks.openFullDiskAccessSettings,
}));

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

  it("nomme les sources non lues sans accès complet au disque et distingue CLI Docker introuvable", async () => {
    const user = userEvent.setup();

    mocks.scanVirtualization.mockResolvedValueOnce({
      items: [],
      totalBytes: 0,
      docker: {
        installed: true,
        cliAvailable: false,
        daemonRunning: false,
        diskPath: null,
        diskSizeBytes: null,
        note: "Disque virtuel Docker Desktop détecté, mais le binaire `docker` est introuvable.",
      },
      customDirs: [],
      skippedSources: [
        {
          label: "UTM",
          path: "/Users/Alice/Library/Containers/com.utmapp.UTM/Data/Documents",
          reason: "full_disk_access_required",
          detail: "Non lu sans l'accès complet au disque.",
        },
        {
          label: "Dossier personnalisé",
          path: "/Volumes/Private/VMs",
          reason: "permission_denied",
          detail: "Accès refusé à ce dossier par le système.",
        },
      ],
      scannedAtMs: 2,
      cancelled: false,
    });
    mocks.openFullDiskAccessSettings.mockResolvedValueOnce(undefined);

    render(<VirtualizationPage privacyMode={true} />);

    await user.click(screen.getByRole("button", { name: "Scanner les VM et Docker" }));

    expect(await screen.findByText("Sources non lues (2)")).toBeTruthy();
    expect(screen.getByText("UTM", { selector: "span" })).toBeTruthy();
    expect(screen.getByText(/Non lu sans l'accès complet au disque/)).toBeTruthy();
    expect(screen.getByText(/Accès refusé à ce dossier par le système/)).toBeTruthy();
    expect(screen.getByText("CLI introuvable")).toBeTruthy();
    expect(screen.queryByText(/Alice/)).toBeNull();

    await user.click(screen.getByRole("button", { name: "Ouvrir Réglages Système" }));
    expect(mocks.openFullDiskAccessSettings).toHaveBeenCalledOnce();
  });
});
