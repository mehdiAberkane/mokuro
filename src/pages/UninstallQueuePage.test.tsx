import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { UninstallQueuePage } from "./UninstallQueuePage";
import type { UninstallQueueController } from "../hooks/useUninstallQueue";
import { appendActivityEntry } from "../utils/activityJournal";

function makeQueueController(
  overrides: Partial<UninstallQueueController> = {},
): UninstallQueueController {
  return {
    entries: [],
    running: false,
    stopRequested: false,
    lastRunSummary: null,
    journal: [
      {
        id: "u1",
        timestamp: "2026-12-30T08:00:00.000Z",
        itemId: "app:1",
        itemName: "Hermes Agent",
        publisher: "Nous",
        source: "ms_store",
        command: "Remove-AppxPackage Hermes",
        status: "done",
        estimatedFreedBytes: 2_000_000,
        origin: "single",
      },
    ],
    prepareBatch: vi.fn(),
    removeEntry: vi.fn(),
    clearQueue: vi.fn(),
    startQueue: vi.fn(),
    stopQueue: vi.fn(),
    markCurrentDone: vi.fn(),
    clearJournal: vi.fn(),
    recordSingleUninstall: vi.fn(),
    ...overrides,
  };
}

describe("UninstallQueuePage — Journal global d'activité", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  afterEach(() => {
    cleanup();
  });

  it("affiche les actions globales et filtre par catégorie, statut et recherche", async () => {
    const user = userEvent.setup();
    appendActivityEntry({
      category: "update",
      title: "Git",
      subtitle: "2.55 → 2.56 (winget)",
      detail: "Git.Git",
      status: "failed",
      error: "Processus bloquants : bash.exe, sleep.exe",
      timestamp: "2026-12-30T08:10:00.000Z",
    });
    appendActivityEntry({
      category: "clean_system",
      title: "Nettoyage système (2 catégorie(s))",
      status: "done",
      freedBytes: 50_000_000,
      timestamp: "2026-12-30T08:05:00.000Z",
    });

    const queue = makeQueueController();
    render(
      <UninstallQueuePage
        queue={queue}
        privacyMode={false}
        isScanning={false}
        onRefreshInventory={vi.fn()}
        onOpenLeftovers={vi.fn()}
      />,
    );

    expect(screen.getByText("Journal global d'activité")).toBeTruthy();
    expect(screen.getByText("Git")).toBeTruthy();
    expect(screen.getByText("Hermes Agent")).toBeTruthy();
    expect(screen.getByText(/Nettoyage système \(2 catégorie\(s\)\)/)).toBeTruthy();

    // Filtrer sur statut Erreur
    await user.click(screen.getByRole("button", { name: "Erreur" }));
    expect(screen.getByText("Git")).toBeTruthy();
    expect(screen.queryByText("Hermes Agent")).toBeNull();

    // Revenir à Tous et filtrer par catégorie Désinstallation
    await user.click(screen.getByRole("button", { name: "Tous" }));
    await user.selectOptions(screen.getByLabelText("Filtrer par catégorie"), "uninstall");
    expect(screen.getByText("Hermes Agent")).toBeTruthy();
    expect(screen.queryByText("Git")).toBeNull();

    // Revenir à Toutes les catégories et rechercher « bash.exe »
    await user.selectOptions(screen.getByLabelText("Filtrer par catégorie"), "all");
    await user.type(screen.getByLabelText("Rechercher dans le journal"), "bash.exe");
    expect(screen.getByText("Git")).toBeTruthy();
    expect(screen.queryByText("Hermes Agent")).toBeNull();
  });
});
