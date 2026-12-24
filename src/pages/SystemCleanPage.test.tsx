import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SystemCleanExecutionReport, SystemCleanReport } from "../types/inventory";
import { SystemCleanPage } from "./SystemCleanPage";

const mocks = vi.hoisted(() => ({
  scanSystemClean: vi.fn<() => Promise<SystemCleanReport>>(),
  executeSystemClean: vi.fn<(ids: string[]) => Promise<SystemCleanExecutionReport>>(),
}));

vi.mock("../services/inventoryService", () => ({
  scanSystemClean: mocks.scanSystemClean,
  executeSystemClean: mocks.executeSystemClean,
}));

const SAMPLE_REPORT: SystemCleanReport = {
  categories: [
    {
      id: "user_temp",
      group: "system",
      label: "Fichiers temporaires utilisateur",
      description: "Fichiers temporaires %TEMP%",
      path: "C:\\Users\\Alice\\AppData\\Local\\Temp",
      sizeBytes: 500_000_000,
      fileCount: 42,
      available: true,
      requiresAdmin: false,
      defaultSelected: true,
      sampleEntries: [{ name: "big.tmp", sizeBytes: 300_000_000, isDir: false }],
    },
    {
      id: "recycle_bin",
      group: "system",
      label: "Corbeille Windows",
      description: "Vide la Corbeille",
      path: "Corbeille Windows",
      sizeBytes: 100_000_000,
      fileCount: 5,
      available: true,
      requiresAdmin: false,
      defaultSelected: false,
      sampleEntries: [],
    },
  ],
  totalBytes: 600_000_000,
  totalFiles: 47,
  scannedAtMs: Date.now(),
};

describe("SystemCleanPage", () => {
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    window.sessionStorage.clear();
    mocks.scanSystemClean.mockReset();
    mocks.executeSystemClean.mockReset();
  });

  it("analyse les catégories, anonymise les chemins en mode confidentialité et exige une confirmation", async () => {
    mocks.scanSystemClean
      .mockResolvedValueOnce(SAMPLE_REPORT)
      .mockResolvedValueOnce({
        ...SAMPLE_REPORT,
        categories: SAMPLE_REPORT.categories.map((c) =>
          c.id === "user_temp" ? { ...c, sizeBytes: 0, fileCount: 0, sampleEntries: [] } : c,
        ),
        totalBytes: 100_000_000,
        totalFiles: 5,
      });

    mocks.executeSystemClean.mockResolvedValue({
      results: [
        {
          id: "user_temp",
          label: "Fichiers temporaires utilisateur",
          freedBytes: 500_000_000,
          removedCount: 40,
          skippedCount: 2,
          error: null,
        },
      ],
      totalFreedBytes: 500_000_000,
      totalRemovedCount: 40,
      totalSkippedCount: 2,
    });

    render(<SystemCleanPage privacyMode />);

    fireEvent.click(screen.getByRole("button", { name: /Analyser les caches/i }));

    await waitFor(() => {
      expect(screen.getByText("Fichiers temporaires utilisateur")).toBeTruthy();
    });

    // Chemin anonymisé en mode confidentialité
    expect(screen.getByText("%LOCALAPPDATA%\\Temp")).toBeTruthy();
    expect(screen.queryByText(/Alice/)).toBeNull();

    // Aperçu des plus gros éléments
    fireEvent.click(screen.getByRole("button", { name: /Aperçu des 1 plus gros/i }));
    expect(screen.getByText("big.tmp")).toBeTruthy();

    // Seul user_temp est pré-coché (Corbeille décochée par défaut)
    fireEvent.click(screen.getByRole("button", { name: /Nettoyer la sélection/i }));
    expect(mocks.executeSystemClean).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: /Confirmer le nettoyage/i }));

    await waitFor(() => {
      expect(mocks.executeSystemClean).toHaveBeenCalledWith(["user_temp"]);
      expect(screen.getByText(/Nettoyage terminé/i)).toBeTruthy();
      expect(screen.getByText(/2 ignoré\(s\)/i)).toBeTruthy();
    });
  });
});
