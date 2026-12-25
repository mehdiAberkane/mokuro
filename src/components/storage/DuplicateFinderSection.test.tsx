import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import type { DuplicateReport } from "../../types/inventory";
import { DuplicateFinderSection } from "./DuplicateFinderSection";

const mocks = vi.hoisted(() => ({
  findDuplicateFiles: vi.fn(),
  cancelDuplicateSearch: vi.fn(),
  openDuplicateLocation: vi.fn(),
  trashDuplicateFiles: vi.fn(),
  pickDiskAnalyzerFolder: vi.fn(),
  listenDuplicateProgress: vi.fn(() => Promise.resolve(() => {})),
}));
vi.mock("../../services/inventoryService", () => mocks);

afterEach(cleanup);

const REPORT: DuplicateReport = {
  roots: ["C:\\Users\\Alice\\Downloads"],
  groups: [
    {
      id: "g",
      sizeBytes: 1024 * 1024,
      reclaimableBytes: 1024 * 1024,
      files: ["a.jpg", "b.jpg"].map((name, index) => ({
        id: `f${index}`,
        name,
        path: `C:\\Users\\Alice\\Downloads\\${name}`,
        storageId: index,
        modifiedDate: "2026-12-20",
      })),
    },
  ],
  totalGroups: 1,
  scannedFiles: 10,
  skippedCount: 0,
  truncated: false,
  cancelled: false,
  durationMs: 5,
};

it("cherche, protège le dernier exemplaire et n'envoie à la Corbeille qu'après confirmation", async () => {
  mocks.findDuplicateFiles.mockResolvedValue(REPORT);
  mocks.trashDuplicateFiles.mockResolvedValue({ trashedIds: ["f0"], failures: [] });
  const user = userEvent.setup();
  render(<DuplicateFinderSection privacyMode />);

  const start = screen.getByRole("button", { name: "Rechercher les doublons" });
  expect(start).toHaveProperty("disabled", true);
  await user.click(screen.getByRole("button", { name: "Téléchargements" }));
  await user.type(screen.getByLabelText("Extensions"), "jpg");
  await user.click(start);
  expect(mocks.findDuplicateFiles).toHaveBeenCalledWith(["downloads"], {
    minSizeBytes: 1024 * 1024,
    extensions: ["jpg"],
    includeHidden: false,
  });

  const first = await screen.findByRole("checkbox", { name: /Sélectionner .*a\.jpg/ });
  const second = screen.getByRole("checkbox", { name: /Sélectionner .*b\.jpg/ });
  expect(screen.queryByText(/Alice/)).toBeNull();
  await user.click(first);
  expect(second).toHaveProperty("disabled", true);

  await user.click(screen.getByRole("button", { name: "Mettre à la Corbeille" }));
  expect(mocks.trashDuplicateFiles).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: /Confirmer/ }));
  expect(mocks.trashDuplicateFiles).toHaveBeenCalledWith(["f0"]);
  expect(await screen.findByText(/1 fichier\(s\) envoyé\(s\)/)).toBeTruthy();
  expect(screen.getByText("Aucun fichier en double")).toBeTruthy();
});
