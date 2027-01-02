import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type {
  InstalledItem,
  OrphanArchiveInfo,
  OrphanRestoreResult,
  RegistryBackupInfo,
  StartupManagerReport,
} from "../types/inventory";
import { appendGameSaveArchive } from "../utils/gameSavesJournal";
import { appendStartupJournalEntry, clearStartupJournal } from "../utils/startupJournal";
import { RestoreCenterPage } from "./RestoreCenterPage";

const mockListRegistryBackups = vi.fn<() => Promise<RegistryBackupInfo[]>>();
const mockListOrphanArchives = vi.fn<() => Promise<OrphanArchiveInfo[]>>();
const mockListStartupEntries = vi.fn<() => Promise<StartupManagerReport>>();
const mockRestoreRegistry = vi.fn<(fileName: string) => Promise<void>>();
const mockRestoreOrphan = vi.fn<(fileName: string) => Promise<OrphanRestoreResult>>();
const mockOpenOrphanDir = vi.fn<() => Promise<void>>();
const mockOpenRegistryDir = vi.fn<() => Promise<void>>();
const mockToggleStartup = vi.fn();

vi.mock("../services/inventoryService", () => ({
  listRegistryBackups: () => mockListRegistryBackups(),
  listOrphanArchives: () => mockListOrphanArchives(),
  listStartupEntries: () => mockListStartupEntries(),
  restoreRegistryBackup: (f: string) => mockRestoreRegistry(f),
  restoreOrphanArchive: (f: string) => mockRestoreOrphan(f),
  openOrphanBackupsDir: () => mockOpenOrphanDir(),
  openRegistryBackupsDir: () => mockOpenRegistryDir(),
  toggleStartupEntry: (...args: unknown[]) => mockToggleStartup(...args),
  prepareRestoreGameSaves: vi.fn(),
  executeRestoreGameSaves: vi.fn(),
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  window.localStorage.clear();
  clearStartupJournal();
});

const sampleGame: InstalledItem = {
  id: "steam:900100",
  name: "Nebula Drift",
  kind: "game",
  source: "steam",
  publisher: "Starlight",
  version: null,
  installLocation: "C:\\Games\\Nebula",
  drive: "C:",
  sizeBytes: 1024,
  sizeSource: "disk_exact",
  installDate: null,
  versionDate: null,
  lastUsedAt: null,
  uninstallString: null,
  displayIcon: null,
  iconCachePath: null,
  steamAppId: 900100,
  startupImpact: "none",
  startupEntries: [],
};

describe("RestoreCenterPage", () => {
  it("lists all four safety nets, explains what cannot be restored, and restores an orphan archive", async () => {
    mockListRegistryBackups.mockResolvedValue([
      {
        fileName: "mokuro-registry-backup-100.reg",
        path: "C:\\Users\\Alice\\AppData\\Roaming\\Mokuro\\registry-backups\\mokuro-registry-backup-100.reg",
        sizeBytes: 4096,
        createdAt: "2026-12-30 10:00:00 UTC",
      },
    ]);
    mockListOrphanArchives.mockResolvedValue([
      {
        fileName: "OldApp-100.zip",
        path: "C:\\Users\\Alice\\Documents\\Mokuro-Backups\\OldApp-100.zip",
        sizeBytes: 8192,
        createdAt: "2026-12-31 12:00:00 UTC",
        name: "OldApp",
        originalPath: "C:\\Users\\Alice\\AppData\\Local\\OldApp",
        filesArchived: 4,
        canRestore: true,
      },
      {
        fileName: "Legacy-50.zip",
        path: "C:\\Users\\Alice\\Documents\\Mokuro-Backups\\Legacy-50.zip",
        sizeBytes: 2048,
        createdAt: "2026-12-20 08:00:00 UTC",
        name: "Legacy",
        originalPath: null,
        filesArchived: null,
        canRestore: false,
      },
    ]);
    mockListStartupEntries.mockResolvedValue({
      entries: [],
      platform: "windows",
      supportsLoginItemsShortcut: false,
      notes: [],
    });

    appendGameSaveArchive({
      id: "gsave-1",
      timestamp: "2027-01-01T10:00:00.000Z",
      itemId: sampleGame.id,
      gameName: sampleGame.name,
      archivePath: "C:\\Users\\Alice\\Backups\\Nebula.zip",
      foldersArchived: 2,
      filesArchived: 5,
      archiveBytes: 12000,
    });
    appendStartupJournalEntry({
      id: "st-1",
      timestamp: "2027-01-01T09:00:00.000Z",
      entryName: "AutoUpdater",
      source: "registry_run_hkcu",
      previousEnabled: true,
      newEnabled: false,
      command: "C:\\Users\\Alice\\App\\updater.exe",
    });

    mockRestoreOrphan.mockResolvedValue({
      restoredPath: "C:\\Users\\Alice\\AppData\\Local\\OldApp",
      filesRestored: 4,
      setAside: "C:\\Users\\Alice\\AppData\\Local\\OldApp avant restauration 2027-01-02",
    });

    const user = userEvent.setup();
    render(
      <RestoreCenterPage
        items={[sampleGame]}
        privacyMode={true}
        highlightedRef={{ kind: "orphan", targetId: "OldApp-100.zip" }}
        onSelectItem={vi.fn()}
        onOpenStartup={vi.fn()}
        onOpenSystemClean={vi.fn()}
      />,
    );

    // Tous les filets apparaissent
    expect(await screen.findByText("mokuro-registry-backup-100.reg")).toBeTruthy();
    expect(screen.getByText("OldApp")).toBeTruthy();
    expect(screen.getByText("Legacy")).toBeTruthy();
    expect(screen.getByText("Nebula Drift")).toBeTruthy();
    expect(screen.getByText("AutoUpdater")).toBeTruthy();

    // Mention explicite de ce qui ne se restaure pas
    expect(screen.getByText(/Ce qui ne se restaure pas/)).toBeTruthy();
    expect(screen.getByText(/Corbeille vidée/)).toBeTruthy();

    // Ligne ciblée présente et mise en avant
    const highlighted = document.querySelector('[data-restore-key="orphan:OldApp-100.zip"]');
    expect(highlighted).not.toBeNull();

    // Restauration d'une archive de résidu avec confirmation
    const restoreButtons = screen.getAllByRole("button", { name: "Restaurer" });
    // OldApp est plus récent que mokuro-registry-backup-100.reg
    await user.click(restoreButtons[0]);
    await user.click(await screen.findByRole("button", { name: "Confirmer la restauration" }));
    expect(mockRestoreOrphan).toHaveBeenCalledWith("OldApp-100.zip");
    expect((await screen.findByRole("status")).textContent).toContain("4 fichier(s) restauré(s)");
    expect(screen.getByRole("status").textContent).toContain("avant restauration 2027-01-02");
  });
});
