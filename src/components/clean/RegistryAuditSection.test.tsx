import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { RegistryAuditSection } from "./RegistryAuditSection";
import type { RegistryAuditReport } from "../../types/inventory";

vi.mock("../../services/inventoryService", () => ({
  scanRegistryAudit: vi.fn(),
  cleanRegistryEntries: vi.fn(),
  openRegistryBackupsDir: vi.fn(),
  restoreRegistryBackup: vi.fn(),
}));

import {
  cleanRegistryEntries,
  restoreRegistryBackup,
  scanRegistryAudit,
} from "../../services/inventoryService";

const MOCK_REPORT: RegistryAuditReport = {
  supported: true,
  scannedKeys: 420,
  durationMs: 35,
  backupsDir: "C:\\Users\\Alice\\AppData\\Roaming\\Mokuro\\registry-backups",
  backups: [
    {
      fileName: "mokuro-registry-backup-1700000000.reg",
      path: "C:\\Users\\Alice\\AppData\\Roaming\\Mokuro\\registry-backups\\mokuro-registry-backup-1700000000.reg",
      sizeBytes: 2048,
      createdAt: "2026-12-28 11:00:00 UTC",
    },
  ],
  entries: [
    {
      id: "reg-1",
      category: "uninstall_orphan",
      categoryLabel: "Entrée Uninstall orpheline",
      hive: "HKCU",
      keyPath: "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\OldApp",
      valueName: null,
      displayName: "OldApp",
      missingTarget: "C:\\Users\\Alice\\AppData\\Local\\OldApp\\unins000.exe",
      reason: "Le programme de désinstallation référencé n'existe plus sur le disque fixe.",
      requiresAdmin: false,
    },
  ],
};

describe("RegistryAuditSection", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    window.sessionStorage.clear();
  });

  it("analyse le registre, masque les chemins en mode confidentialité, exige sélection + confirmation et permet de restaurer", async () => {
    const user = userEvent.setup();
    vi.mocked(scanRegistryAudit).mockResolvedValue(MOCK_REPORT);
    vi.mocked(cleanRegistryEntries).mockResolvedValue({
      backupPath:
        "C:\\Users\\Alice\\AppData\\Roaming\\Mokuro\\registry-backups\\mokuro-registry-backup-1700000100.reg",
      removedCount: 1,
      errors: [],
    });
    vi.mocked(restoreRegistryBackup).mockResolvedValue(undefined);

    render(<RegistryAuditSection privacyMode={true} />);

    await user.click(screen.getByRole("button", { name: /Analyser le Registre/i }));
    await waitFor(() => expect(screen.getByText("OldApp")).toBeTruthy());

    // Anonymisation stricte du nom d'utilisateur
    expect(screen.queryByText(/Alice/)).toBeNull();

    // Rien n'est pré-coché par défaut
    const checkbox = screen.getByRole("checkbox", { name: /Sélectionner OldApp/i });
    expect((checkbox as HTMLInputElement).checked).toBe(false);

    // Sélection + confirmation explicite avant nettoyage
    await user.click(checkbox);
    await user.click(screen.getByRole("button", { name: /Sauvegarder \(\.reg\) et nettoyer/i }));
    expect(cleanRegistryEntries).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: /Confirmer le nettoyage/i }));
    await waitFor(() => expect(cleanRegistryEntries).toHaveBeenCalledWith(["reg-1"]));

    // Restauration d'une sauvegarde .reg
    await user.click(screen.getByRole("button", { name: /Restaurer \(\.reg\)/i }));
    expect(restoreRegistryBackup).toHaveBeenCalledWith("mokuro-registry-backup-1700000000.reg");
  });
});
