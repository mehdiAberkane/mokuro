import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BrowserCleanExecutionReport, BrowserCleanReport } from "../../types/inventory";
import { clearSessionState } from "../../hooks/useSessionState";
import { BrowserCleanSection } from "./BrowserCleanSection";

const mocks = vi.hoisted(() => ({
  scanBrowserClean: vi.fn<() => Promise<BrowserCleanReport>>(),
  executeBrowserClean: vi.fn<
    (ids: string[], domains: string[]) => Promise<BrowserCleanExecutionReport>
  >(),
}));

vi.mock("../../services/inventoryService", () => ({
  scanBrowserClean: mocks.scanBrowserClean,
  executeBrowserClean: mocks.executeBrowserClean,
}));

const SAMPLE_REPORT: BrowserCleanReport = {
  browsers: [
    {
      id: "chrome",
      name: "Google Chrome",
      isRunning: true,
      accessLimited: false,
      accessNote: null,
      profileCount: 2,
      totalBytes: 420_000_000,
      categories: [
        {
          id: "chrome:cache",
          browserId: "chrome",
          kind: "cache",
          label: "Caches HTTP, GPU et Code Cache",
          description: "Fichiers temporaires reconstructibles.",
          sizeBytes: 400_000_000,
          fileCount: 300,
          defaultSelected: true,
          note: null,
        },
        {
          id: "chrome:cookies",
          browserId: "chrome",
          kind: "cookies",
          label: "Cookies et sessions",
          description: "Déconnecte les sites web.",
          sizeBytes: 20_000_000,
          fileCount: 2,
          defaultSelected: false,
          note: null,
        },
      ],
    },
  ],
  totalBytes: 420_000_000,
  scannedAtMs: Date.now(),
};

describe("BrowserCleanSection", () => {
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    clearSessionState();
    window.localStorage.clear();
    window.sessionStorage.clear();
    mocks.scanBrowserClean.mockReset();
    mocks.executeBrowserClean.mockReset();
  });

  it("détecte un navigateur ouvert, pré-coche les caches et transmet les exceptions de cookies", async () => {
    mocks.scanBrowserClean.mockResolvedValue(SAMPLE_REPORT);
    mocks.executeBrowserClean.mockResolvedValue({
      results: [
        {
          id: "chrome:cache",
          label: "Google Chrome — Caches HTTP, GPU et Code Cache",
          freedBytes: 400_000_000,
          removedCount: 295,
          skippedCount: 5,
          protectedDomains: [],
          note: null,
        },
      ],
      totalFreedBytes: 400_000_000,
      totalRemovedCount: 295,
      totalSkippedCount: 5,
    });

    render(<BrowserCleanSection privacyMode={false} />);

    // Ajout d'un domaine d'exception
    fireEvent.change(screen.getByLabelText(/Domaine à protéger pour les cookies/i), {
      target: { value: "https://github.com/profile" },
    });
    fireEvent.click(screen.getByRole("button", { name: /Ajouter/i }));
    expect(screen.getByText("github.com")).toBeTruthy();

    // Analyse
    fireEvent.click(screen.getByRole("button", { name: /Analyser les navigateurs/i }));
    await waitFor(() => {
      expect(screen.getByText("Google Chrome")).toBeTruthy();
    });
    expect(screen.getByText("Navigateur ouvert")).toBeTruthy();

    // Seul le cache est pré-coché ; confirmation obligatoire avant exécution.
    fireEvent.click(screen.getByRole("button", { name: /Nettoyer la sélection/i }));
    expect(mocks.executeBrowserClean).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: /^Confirmer$/i }));
    await waitFor(() => {
      expect(mocks.executeBrowserClean).toHaveBeenCalledWith(["chrome:cache"], ["github.com"]);
      expect(screen.getByText(/Nettoyage navigateurs terminé/i)).toBeTruthy();
    });
  });

  it("garde un navigateur illisible dans la liste, avec l'explication", async () => {
    mocks.scanBrowserClean.mockResolvedValue({
      ...SAMPLE_REPORT,
      browsers: [
        {
          ...SAMPLE_REPORT.browsers[0],
          isRunning: false,
          accessLimited: true,
          accessNote: "Lecture interdite.",
          profileCount: 0,
          totalBytes: 0,
          categories: [],
        },
      ],
    });
    render(<BrowserCleanSection privacyMode={false} />);
    fireEvent.click(screen.getAllByRole("button", { name: /Analyser les navigateurs/ })[0]);
    expect(await screen.findByText("Lecture interdite.")).toBeTruthy();
    expect(screen.getByText("Google Chrome")).toBeTruthy();
    expect(screen.getByText("Taille inconnue")).toBeTruthy();
    expect(screen.queryByRole("checkbox", { name: /Google Chrome/ })).toBeNull();
  });
});
