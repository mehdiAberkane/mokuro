import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type {
  GameSaves,
  SavesArchiveResult,
  SavesRestorePlan,
  SavesRestoreResult,
} from "../../types/inventory";
import { GameSavesSection } from "./GameSavesSection";

const mockGetGameSaves = vi.fn<(id: string) => Promise<GameSaves>>();
const mockArchive = vi.fn<(id: string) => Promise<SavesArchiveResult | null>>();
const mockPrepareRestore = vi.fn<(id: string) => Promise<SavesRestorePlan | null>>();
const mockExecuteRestore = vi.fn<(id: string, token: string) => Promise<SavesRestoreResult>>();
vi.mock("../../services/inventoryService", () => ({
  getGameSaves: (id: string) => mockGetGameSaves(id),
  archiveGameSaves: (id: string) => mockArchive(id),
  prepareRestoreGameSaves: (id: string) => mockPrepareRestore(id),
  executeRestoreGameSaves: (id: string, token: string) => mockExecuteRestore(id, token),
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const anonymize = (v: string) => v.replace("C:\\Users\\Alice", "%USERPROFILE%");

describe("GameSavesSection", () => {
  it("lists save folders with size, date, confidence, sensitive files and Steam Cloud", async () => {
    mockGetGameSaves.mockResolvedValue({
      itemId: "steam:1",
      totalBytes: 3 * 1024 ** 2,
      steamCloud: true,
      folders: [
        {
          location: "my_games",
          label: "Documents\\My Games",
          path: "C:\\Users\\Alice\\Documents\\My Games\\Nebula",
          sizeBytes: 2 * 1024 ** 2,
          lastModifiedDate: "2026-11-02",
          confidence: "high",
          reason: "Dossier au nom du jeu.",
          containsSensitiveFiles: false,
        },
        {
          location: "saved_games",
          label: "Saved Games",
          path: "C:\\Users\\Alice\\Saved Games\\NebulaRemastered",
          sizeBytes: 1024 ** 2,
          lastModifiedDate: null,
          confidence: "medium",
          reason: "Dossier au nom proche du jeu.",
          containsSensitiveFiles: true,
        },
      ],
    });
    render(<GameSavesSection itemId="steam:1" scanId={null} displayText={anonymize} />);

    expect(screen.getByText("Recherche des sauvegardes…")).toBeTruthy();
    expect(await screen.findByText(/2 dossier\(s\)/)).toBeTruthy();
    expect(screen.getByText("Steam Cloud")).toBeTruthy();
    expect(screen.getByText("%USERPROFILE%\\Documents\\My Games\\Nebula")).toBeTruthy();
    expect(screen.queryByText(/Alice/)).toBeNull();
    expect(screen.getByText("Correspondance sûre")).toBeTruthy();
    expect(screen.getByText("Correspondance probable")).toBeTruthy();
    expect(screen.getByText("Modifié le 2026-11-02")).toBeTruthy();
    expect(screen.getByText("Fichiers sensibles")).toBeTruthy();
  });

  it("says when nothing was found and hides itself when unavailable", async () => {
    mockGetGameSaves.mockResolvedValueOnce({ itemId: "a", folders: [], totalBytes: 0, steamCloud: null });
    render(<GameSavesSection itemId="a" scanId={null} displayText={(v) => v} />);
    expect(await screen.findByText(/Aucun dossier de sauvegardes/)).toBeTruthy();
    expect(screen.queryByText("Steam Cloud")).toBeNull();

    cleanup();
    mockGetGameSaves.mockRejectedValueOnce(new Error("hors Tauri"));
    const { container } = render(<GameSavesSection itemId="b" scanId={null} displayText={(v) => v} />);
    await vi.waitFor(() => expect(container.textContent).toBe(""));
  });

  it("archives, ignores a cancelled dialog, and restores then reloads the folders", async () => {
    const folder = {
      location: "my_games" as const,
      label: "Documents\\My Games",
      path: "C:\\Users\\Alice\\Documents\\My Games\\Nebula",
      sizeBytes: 1024,
      lastModifiedDate: null,
      confidence: "high" as const,
      reason: "",
      containsSensitiveFiles: false,
    };
    mockGetGameSaves.mockResolvedValue({ itemId: "g", folders: [folder], totalBytes: 1024, steamCloud: null });
    const user = userEvent.setup();
    render(<GameSavesSection itemId="g" scanId={null} displayText={anonymize} />);

    mockArchive.mockResolvedValueOnce(null);
    await user.click(await screen.findByRole("button", { name: "Archiver les sauvegardes" }));
    expect(screen.queryByRole("status")).toBeNull();

    mockArchive.mockResolvedValueOnce({
      archivePath: "C:\\Users\\Alice\\Backups\\Nebula-sauvegardes-1.zip",
      foldersArchived: 1,
      filesArchived: 3,
      archiveBytes: 2048,
    });
    await user.click(screen.getByRole("button", { name: "Archiver les sauvegardes" }));
    expect((await screen.findByRole("status")).textContent).toMatch(
      /3 fichier\(s\) de 1 dossier\(s\) copiés dans %USERPROFILE%\\Backups/,
    );
    expect(mockArchive).toHaveBeenCalledWith("g");

    mockPrepareRestore.mockRejectedValueOnce(
      new Error("Cette archive contient les sauvegardes de « Autre »"),
    );
    await user.click(screen.getByRole("button", { name: "Restaurer une archive…" }));
    expect((await screen.findByRole("alert")).textContent).toContain("« Autre »");

    const plan: SavesRestorePlan = {
      token: "deadbeef01234567",
      itemId: "g",
      gameName: "Nebula",
      archivePath: "C:\\Users\\Alice\\Backups\\Nebula-sauvegardes-1.zip",
      totalFiles: 3,
      totalBytes: 2048,
      folders: [
        {
          location: "my_games",
          targetPath: "C:\\Users\\Alice\\Documents\\My Games\\Nebula",
          filesCount: 3,
          sizeBytes: 2048,
          willSetAsideExisting: true,
        },
      ],
    };
    mockPrepareRestore.mockResolvedValueOnce(plan);
    await user.click(screen.getByRole("button", { name: "Restaurer une archive…" }));
    const preview = await screen.findByRole("region", { name: "Aperçu de la restauration" });
    expect(preview.textContent).toContain("3 fichier(s)");
    expect(preview.textContent).toContain("%USERPROFILE%\\Documents\\My Games\\Nebula");
    expect(preview.textContent).not.toContain("Alice");
    expect(preview.textContent).toContain("Existant mis de côté");
    expect(mockExecuteRestore).not.toHaveBeenCalled();

    // Annuler ferme l'aperçu sans rien exécuter.
    await user.click(screen.getByRole("button", { name: "Annuler" }));
    expect(screen.queryByRole("region", { name: "Aperçu de la restauration" })).toBeNull();
    expect(mockExecuteRestore).not.toHaveBeenCalled();

    // Préparer puis confirmer exécute avec le jeton et recharge les sauvegardes.
    mockPrepareRestore.mockResolvedValueOnce(plan);
    mockExecuteRestore.mockResolvedValueOnce({
      foldersRestored: 1,
      filesRestored: 3,
      setAside: ["C:\\Users\\Alice\\Documents\\My Games\\Nebula avant restauration 2026-12-19"],
    });
    const callsBefore = mockGetGameSaves.mock.calls.length;
    await user.click(screen.getByRole("button", { name: "Restaurer une archive…" }));
    await user.click(await screen.findByRole("button", { name: "Confirmer la restauration" }));
    expect(mockExecuteRestore).toHaveBeenCalledWith("g", "deadbeef01234567");
    expect(await screen.findByText(/3 fichier\(s\) restauré\(s\)/)).toBeTruthy();
    expect(screen.getByText(/Nebula avant restauration 2026-12-19/).textContent).not.toContain("Alice");
    expect(mockGetGameSaves.mock.calls.length).toBe(callsBefore + 1);
  });
});
