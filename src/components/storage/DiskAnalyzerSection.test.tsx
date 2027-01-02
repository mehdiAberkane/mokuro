import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DiskAnalysisReport } from "../../types/inventory";
import { DiskAnalyzerSection } from "./DiskAnalyzerSection";

const mocks = vi.hoisted(() => ({
  analyzeDiskSpace: vi.fn<(target: string) => Promise<DiskAnalysisReport>>(),
  pickDiskAnalyzerFolder: vi.fn<() => Promise<string | null>>(),
  cancelDiskAnalysis: vi.fn<() => Promise<void>>(),
  openAnalyzedFileLocation: vi.fn<(id: string) => Promise<void>>(),
  trashAnalyzedFile: vi.fn<(id: string) => Promise<void>>(),
}));

vi.mock("../../services/inventoryService", () => ({
  analyzeDiskSpace: mocks.analyzeDiskSpace,
  pickDiskAnalyzerFolder: mocks.pickDiskAnalyzerFolder,
  cancelDiskAnalysis: mocks.cancelDiskAnalysis,
  openAnalyzedFileLocation: mocks.openAnalyzedFileLocation,
  trashAnalyzedFile: mocks.trashAnalyzedFile,
}));

const GB = 1024 * 1024 * 1024;

const SAMPLE_REPORT: DiskAnalysisReport = {
  rootPath: "C:\\Users\\Alice\\Downloads",
  totalBytes: 5 * GB,
  totalFiles: 12,
  skippedCount: 0,
  truncated: false,
  cancelled: false,
  durationMs: 250,
  categories: [
    { category: "video", label: "Vidéos", totalBytes: 4 * GB, fileCount: 2, percent: 80 },
    {
      category: "archive",
      label: "Archives & installateurs",
      totalBytes: 1 * GB,
      fileCount: 10,
      percent: 20,
    },
  ],
  largestFiles: [
    {
      id: "file-1",
      name: "capture.mkv",
      path: "C:\\Users\\Alice\\Downloads\\capture.mkv",
      sizeBytes: 3 * GB,
      category: "video",
      modifiedDate: "2026-12-20",
    },
    {
      id: "file-2",
      name: "setup.iso",
      path: "C:\\Users\\Alice\\Downloads\\setup.iso",
      sizeBytes: 1 * GB,
      category: "archive",
      modifiedDate: "2026-12-18",
    },
  ],
  largestDirs: [
    {
      name: "Captures",
      path: "C:\\Users\\Alice\\Downloads\\Captures",
      totalBytes: 3 * GB,
      fileCount: 2,
    },
  ],
};

describe("DiskAnalyzerSection", () => {
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    window.sessionStorage.clear();
    mocks.analyzeDiskSpace.mockReset();
    mocks.openAnalyzedFileLocation.mockReset();
    mocks.trashAnalyzedFile.mockReset();
  });

  it("analyse un raccourci, anonymise les chemins et envoie un fichier à la Corbeille après confirmation", async () => {
    mocks.analyzeDiskSpace.mockResolvedValue(SAMPLE_REPORT);
    mocks.trashAnalyzedFile.mockResolvedValue(undefined);

    render(<DiskAnalyzerSection drives={[]} privacyMode />);

    fireEvent.click(screen.getByRole("button", { name: "Téléchargements" }));

    await waitFor(() => {
      expect(screen.getByText("capture.mkv")).toBeTruthy();
    });

    // Chemins anonymisés en mode confidentialité
    expect(screen.getByText("%USERPROFILE%\\Downloads\\capture.mkv")).toBeTruthy();
    expect(screen.queryByText(/Alice/)).toBeNull();

    // Filtre par catégorie Archives
    fireEvent.click(screen.getByRole("button", { name: /Archives & installateurs/i }));
    expect(screen.queryByText("capture.mkv")).toBeNull();
    expect(screen.getByText("setup.iso")).toBeTruthy();

    // Envoi vers la Corbeille avec confirmation
    fireEvent.click(screen.getByRole("button", { name: /Mettre setup\.iso à la Corbeille/i }));
    expect(mocks.trashAnalyzedFile).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: /Confirmer Corbeille/i }));
    await waitFor(() => {
      expect(mocks.trashAnalyzedFile).toHaveBeenCalledWith("file-2");
    });
    expect(screen.queryByText("setup.iso")).toBeNull();
  });

  it("conserve la cohérence du rapport précédent après une seconde analyse annulée", async () => {
    const reportA: DiskAnalysisReport = {
      ...SAMPLE_REPORT,
      largestFiles: [
        {
          id: "file-1-1",
          name: "capture.mkv",
          path: "C:\\Users\\Alice\\Downloads\\capture.mkv",
          sizeBytes: 3 * GB,
          category: "video",
          modifiedDate: "2026-12-20",
        },
      ],
    };
    const cancelledB: DiskAnalysisReport = {
      ...SAMPLE_REPORT,
      rootPath: "C:\\Users\\Alice\\Documents",
      cancelled: true,
      largestFiles: [
        {
          id: "file-1",
          name: "autre-fichier.iso",
          path: "C:\\Users\\Alice\\Documents\\autre-fichier.iso",
          sizeBytes: 2 * GB,
          category: "archive",
          modifiedDate: "2026-12-21",
        },
      ],
    };

    mocks.analyzeDiskSpace
      .mockResolvedValueOnce(reportA)
      .mockResolvedValueOnce(cancelledB);
    mocks.trashAnalyzedFile.mockResolvedValueOnce(undefined);

    render(<DiskAnalyzerSection drives={[]} privacyMode={false} />);

    fireEvent.click(screen.getByRole("button", { name: "Téléchargements" }));
    expect(await screen.findByText("capture.mkv")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Documents" }));
    expect(await screen.findByText("Analyse interrompue.")).toBeTruthy();

    // L'ancien rapport reste affiché et son bouton Corbeille vise toujours `file-1-1`
    expect(screen.getByText("capture.mkv")).toBeTruthy();
    expect(screen.queryByText("autre-fichier.iso")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: /Mettre capture\.mkv à la Corbeille/i }));
    fireEvent.click(screen.getByRole("button", { name: /Confirmer Corbeille/i }));
    await waitFor(() => {
      expect(mocks.trashAnalyzedFile).toHaveBeenCalledWith("file-1-1");
    });
  });

  it("affiche un paquet macOS avec son badge et masque la Corbeille quand canTrash vaut false", async () => {
    mocks.analyzeDiskSpace.mockResolvedValueOnce({
      ...SAMPLE_REPORT,
      largestFiles: [
        {
          id: "file-pkg-1",
          name: "Photos Library.photoslibrary",
          path: "/Users/Alice/Pictures/Photos Library.photoslibrary",
          sizeBytes: 12 * GB,
          category: "other",
          modifiedDate: "2026-12-28",
          isPackage: true,
          canTrash: false,
        },
      ],
    });

    render(<DiskAnalyzerSection drives={[]} privacyMode={false} />);
    fireEvent.click(screen.getByRole("button", { name: "Téléchargements" }));

    expect(await screen.findByText("Photos Library.photoslibrary")).toBeTruthy();
    expect(screen.getByText("Paquet")).toBeTruthy();
    expect(
      screen.getByRole("button", { name: /Ouvrir l'emplacement de Photos Library\.photoslibrary/i }),
    ).toBeTruthy();
    expect(
      screen.queryByRole("button", { name: /Mettre Photos Library\.photoslibrary à la Corbeille/i }),
    ).toBeNull();
  });
});
