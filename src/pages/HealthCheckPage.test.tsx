import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { clearSessionState } from "../hooks/useSessionState";
import type { InstalledItem } from "../types/inventory";
import { HealthCheckPage } from "./HealthCheckPage";

const mocks = vi.hoisted(() => ({
  cancelItemSignature: vi.fn(),
  cancelOrphanScan: vi.fn(),
  checkPackageUpdates: vi.fn(),
  closeBrowser: vi.fn(),
  executeBrowserClean: vi.fn(),
  executeSystemClean: vi.fn(),
  listStartupEntries: vi.fn(),
  scanBrowserClean: vi.fn(),
  scanOrphanLeftovers: vi.fn(),
  scanSystemClean: vi.fn(),
  trashOrphanLeftover: vi.fn(),
  verifyItemSignature: vi.fn(),
}));
vi.mock("../services/inventoryService", () => mocks);

const ITEM: InstalledItem = {
  id: "old",
  name: "Vieux Logiciel",
  kind: "program",
  source: "registry_hklm_64",
  publisher: null,
  version: null,
  installLocation: null,
  drive: null,
  sizeBytes: null,
  sizeSource: "unknown",
  installDate: "2020-01-01",
  lastUsedAt: null,
  uninstallString: null,
  displayIcon: null,
  steamAppId: null,
};

beforeEach(() => {
  clearSessionState();
  vi.resetAllMocks();
  mocks.scanSystemClean.mockResolvedValue({
    categories: [
      {
        id: "user_temp",
        group: "system",
        label: "Fichiers temporaires",
        description: "Temporaires",
        path: "C:\\Users\\Alice\\Temp",
        sizeBytes: 5000,
        fileCount: 1,
        available: true,
        requiresAdmin: false,
        defaultSelected: true,
        sampleEntries: [],
      },
    ],
    totalBytes: 5000,
    totalFiles: 1,
    scannedAtMs: 0,
  });
  mocks.scanBrowserClean.mockResolvedValue({ browsers: [], totalBytes: 0, scannedAtMs: 0 });
  mocks.scanOrphanLeftovers.mockResolvedValue({
    items: ["Garde", "Retire"].map((name) => ({
      id: name,
      name,
      category: "appdata_local",
      path: `C:\\Users\\Alice\\${name}`,
      sizeBytes: 100,
      lastModifiedDate: null,
      inactiveDays: null,
      confidence: "high",
      reason: "Programme absent",
    })),
    totalBytes: 200,
    highConfidenceCount: 2,
    scannedAtMs: 0,
  });
  mocks.checkPackageUpdates.mockRejectedValue(new Error("Réseau absent"));
  mocks.listStartupEntries.mockResolvedValue({ entries: [], platform: "windows", notes: [] });
  mocks.executeSystemClean.mockResolvedValue({
    results: [],
    totalFreedBytes: 5000,
    totalRemovedCount: 1,
    totalSkippedCount: 0,
  });
  mocks.trashOrphanLeftover.mockResolvedValue(undefined);
});
afterEach(cleanup);

function renderPage() {
  const onNavigate = vi.fn();
  render(
    <HealthCheckPage items={[ITEM]} privacyMode onNavigate={onNavigate} onSelectItem={vi.fn()} />,
  );
  return { user: userEvent.setup(), onNavigate };
}

it("réunit les résultats, puis nettoie seulement la sélection après confirmation", async () => {
  const { user, onNavigate } = renderPage();
  expect(mocks.scanSystemClean).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Lancer le bilan" }));
  await screen.findByRole("button", { name: "Refaire le bilan" });

  // Une étape en échec n'empêche pas les autres.
  expect(screen.getByText("Réseau absent")).toBeTruthy();
  expect(screen.getByText("Vieux Logiciel")).toBeTruthy();
  expect(screen.queryByText(/Alice/)).toBeNull();

  await user.click(screen.getByRole("checkbox", { name: "Nettoyer Garde" }));
  await user.click(screen.getByRole("button", { name: /Nettoyer la sélection/ }));
  expect(mocks.executeSystemClean).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Confirmer le nettoyage" }));

  await waitFor(() => expect(mocks.scanSystemClean).toHaveBeenCalledTimes(2));
  expect(mocks.executeSystemClean).toHaveBeenCalledWith(["user_temp"]);
  expect(mocks.executeBrowserClean).not.toHaveBeenCalled();
  expect(mocks.trashOrphanLeftover.mock.calls).toEqual([["Retire"]]);
  expect(await screen.findByText(/1 résidu\(s\) dans la Corbeille/)).toBeTruthy();
  expect(screen.queryByRole("checkbox", { name: "Nettoyer Retire" })).toBeNull();

  await user.click(screen.getByRole("button", { name: "Gérer le démarrage" }));
  expect(onNavigate).toHaveBeenCalledWith("startup");
});

it("vérifie les signatures à la demande", async () => {
  mocks.verifyItemSignature.mockResolvedValue({ itemId: "old", status: "unsigned" });
  const { user } = renderPage();
  await user.click(screen.getByRole("button", { name: "Lancer le bilan" }));
  await screen.findByRole("button", { name: "Refaire le bilan" });
  expect(mocks.verifyItemSignature).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Vérifier les signatures" }));
  expect(await screen.findByText("Non signé")).toBeTruthy();
  expect(screen.getByText(/1 logiciel\(s\) vérifié\(s\) sur 1, 1 à regarder/)).toBeTruthy();
});
