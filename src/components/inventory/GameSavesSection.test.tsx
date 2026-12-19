import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import type { GameSaves } from "../../types/inventory";
import { GameSavesSection } from "./GameSavesSection";

const mockGetGameSaves = vi.fn<(id: string) => Promise<GameSaves>>();
vi.mock("../../services/inventoryService", () => ({
  getGameSaves: (id: string) => mockGetGameSaves(id),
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
});
