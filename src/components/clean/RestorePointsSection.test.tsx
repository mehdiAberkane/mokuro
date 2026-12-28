import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { RestorePointsSection } from "./RestorePointsSection";
import type { RestorePointsReport } from "../../types/inventory";

vi.mock("../../services/inventoryService", () => ({
  listRestorePoints: vi.fn(),
  createRestorePoint: vi.fn(),
  deleteRestorePoint: vi.fn(),
  openSystemProtectionSettings: vi.fn(),
}));

import {
  createRestorePoint,
  deleteRestorePoint,
  listRestorePoints,
} from "../../services/inventoryService";

const MOCK_REPORT: RestorePointsReport = {
  supported: true,
  protectionEnabled: true,
  requiresElevation: false,
  message: null,
  entries: [
    {
      sequenceNumber: 15,
      description: "Windows Update",
      restorePointType: "Mise à jour Windows",
      createdAt: "2026-12-28 10:00",
      locked: true,
      lockedReason: "Le point de restauration le plus récent est verrouillé par sécurité.",
    },
    {
      sequenceNumber: 12,
      description: "Ancien point",
      restorePointType: "Modification des paramètres",
      createdAt: "2026-12-20 09:00",
      locked: false,
      lockedReason: null,
    },
  ],
};

describe("RestorePointsSection", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("verrouille le point le plus récent, exige confirmation pour supprimer un ancien point et permet d'en créer un", async () => {
    const user = userEvent.setup();
    vi.mocked(listRestorePoints).mockResolvedValue(MOCK_REPORT);
    vi.mocked(deleteRestorePoint).mockResolvedValue({
      message: "Point de restauration #12 supprimé.",
    });
    vi.mocked(createRestorePoint).mockResolvedValue({
      message: "Point de restauration « Avant nettoyage Mokuro » créé.",
    });

    render(<RestorePointsSection privacyMode={false} />);

    await waitFor(() => expect(screen.getByText("Windows Update")).toBeTruthy());

    // Un seul bouton Supprimer (celui de l'ancien point #12, le #15 étant verrouillé)
    const deleteBtns = screen.getAllByRole("button", { name: /^Supprimer$/i });
    expect(deleteBtns).toHaveLength(1);

    await user.click(deleteBtns[0]);
    expect(deleteRestorePoint).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: /Confirmer la suppression/i }));
    await waitFor(() => expect(deleteRestorePoint).toHaveBeenCalledWith(12));

    // Création d'un nouveau point
    await user.click(screen.getByRole("button", { name: /Créer un point \(UAC\)/i }));
    await waitFor(() =>
      expect(createRestorePoint).toHaveBeenCalledWith("Avant nettoyage Mokuro"),
    );
  });

  it("affiche un avertissement clair si la Protection du système est désactivée", async () => {
    vi.mocked(listRestorePoints).mockResolvedValue({
      supported: true,
      protectionEnabled: false,
      requiresElevation: false,
      message: null,
      entries: [],
    });

    render(<RestorePointsSection privacyMode={false} />);

    await waitFor(() =>
      expect(screen.getByText(/est désactivée sur ce PC/i)).toBeTruthy(),
    );
  });
});
