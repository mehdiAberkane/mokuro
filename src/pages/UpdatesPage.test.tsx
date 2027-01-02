import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { InstalledItem } from "../types/inventory";
import { UpdatesPage } from "./UpdatesPage";
import { clearSessionState } from "../hooks/useSessionState";

const mockCheckWinget = vi.fn();
const mockUpgradeWinget = vi.fn();
const mockCancelUpgrade = vi.fn();
const mockOpenUpgradeLog = vi.fn();

vi.mock("../services/inventoryService", () => ({
  checkPackageUpdates: () => mockCheckWinget(),
  upgradePackage: (...args: unknown[]) => mockUpgradeWinget(...args),
  cancelPackageUpgrade: () => mockCancelUpgrade(),
  openPackageUpgradeLog: (...args: unknown[]) => mockOpenUpgradeLog(...args),
}));

const ITEMS: InstalledItem[] = [
  {
    id: "reg:hklm64:7-Zip",
    name: "7-Zip",
    kind: "program",
    source: "registry_hklm_64",
    publisher: "Igor Pavlov",
    version: "24.08",
    installLocation: "C:\\Program Files\\7-Zip",
    drive: "C:",
    sizeBytes: 6 * 1024 * 1024,
    sizeSource: "disk_exact",
    installDate: "2022-01-15", // > 2 ans -> obsolète
    lastUsedAt: null,
    uninstallString: "C:\\Program Files\\7-Zip\\Uninstall.exe",
    displayIcon: null,
    steamAppId: null,
  },
];

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  clearSessionState();
});

describe("UpdatesPage", () => {
  it("lists obsolete programs, fetches winget updates, and upgrades on demand", async () => {
    const user = userEvent.setup();
    const onSelectItem = vi.fn();
    const onRefresh = vi.fn();

    mockCheckWinget.mockResolvedValueOnce({
      manager: "winget",
      managerAvailable: true,
      updates: [
        {
          name: "7-Zip 24.08",
          packageId: "7zip.7zip",
          currentVersion: "24.08",
          availableVersion: "24.09",
          source: "winget",
          matchedItemId: "reg:hklm64:7-Zip",
        },
      ],
      checkedAtMs: 1_796_300_000_000,
      error: null,
    });
    mockUpgradeWinget.mockResolvedValueOnce({
      packageId: "7zip.7zip",
      success: true,
      message: "7zip.7zip a été mis à jour avec succès.",
    });

    render(
      <UpdatesPage
        items={ITEMS}
        onSelectItem={onSelectItem}
        onRefreshInventory={onRefresh}
      />,
    );

    // 7-Zip installé en 2022 apparaît d'emblée comme obsolète (> 2 ans)
    expect(screen.getByText("7-Zip")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Rechercher les mises à jour" }));
    expect(await screen.findByText("7zip.7zip")).toBeTruthy();
    expect(screen.getByText("24.09")).toBeTruthy();

    await user.click(screen.getByRole("checkbox"));
    await user.click(screen.getByRole("button", { name: "Mettre à jour" }));
    expect(mockUpgradeWinget).toHaveBeenCalledWith("7zip.7zip", true);
    expect(await screen.findByText("7zip.7zip a été mis à jour avec succès.")).toBeTruthy();
  });

  it("keeps the winget report, even one that arrives while another page is shown", async () => {
    const user = userEvent.setup();
    let resolveReport: (report: unknown) => void = () => undefined;
    mockCheckWinget.mockReturnValueOnce(new Promise((resolve) => (resolveReport = resolve)));
    const page = <UpdatesPage items={[]} onSelectItem={vi.fn()} onRefreshInventory={vi.fn()} />;

    const { unmount } = render(page);
    await user.click(screen.getByRole("button", { name: "Rechercher les mises à jour" }));
    unmount();
    resolveReport({
      manager: "winget",
      managerAvailable: true,
      updates: [
        {
          name: "Paquet fictif",
          packageId: "Demo.Paquet",
          currentVersion: "1.0",
          availableVersion: "2.0",
          source: "winget",
          matchedItemId: null,
        },
      ],
      checkedAtMs: 1,
      error: null,
    });

    render(page);
    expect(await screen.findByText("Demo.Paquet")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Revérifier (winget)" })).toBeTruthy();
    expect(mockCheckWinget).toHaveBeenCalledTimes(1);
  });

  it("names the package manager sent by the backend instead of a hard-coded one", async () => {
    const user = userEvent.setup();
    mockCheckWinget.mockResolvedValueOnce({
      manager: "homebrew",
      managerAvailable: true,
      updates: [],
      checkedAtMs: 1,
      error: null,
    });
    render(<UpdatesPage items={[]} onSelectItem={vi.fn()} onRefreshInventory={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Rechercher les mises à jour" }));

    expect(await screen.findByRole("button", { name: "Revérifier (Homebrew)" })).toBeTruthy();
    expect(screen.getByText("Mises à jour détectées par Homebrew")).toBeTruthy();
    expect(screen.getByText("Aucune mise à jour en attente n'a été remontée par Homebrew.")).toBeTruthy();
    expect(screen.queryByText(/winget/)).toBeNull();
  });

  it("shows a neutral note, not an error, when no package manager is installed", async () => {
    const user = userEvent.setup();
    mockCheckWinget.mockResolvedValueOnce({
      manager: "homebrew",
      managerAvailable: false,
      updates: [],
      checkedAtMs: 1,
      error: null,
    });
    render(<UpdatesPage items={[]} onSelectItem={vi.fn()} onRefreshInventory={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Rechercher les mises à jour" }));

    expect(await screen.findByText("Aucun gestionnaire de paquets détecté")).toBeTruthy();
    expect(screen.queryByText("Tous vos paquets sont à jour")).toBeNull();
  });

  it("shows skipped truncated packages notice and lets the user cancel an ongoing upgrade", async () => {
    const user = userEvent.setup();
    let resolveUpgrade: (res: unknown) => void = () => undefined;
    mockCheckWinget.mockResolvedValueOnce({
      manager: "winget",
      managerAvailable: true,
      updates: [
        {
          name: "7-Zip 24.08",
          packageId: "7zip.7zip",
          currentVersion: "24.08",
          availableVersion: "24.09",
          source: "winget",
          matchedItemId: null,
        },
      ],
      skippedCount: 2,
      checkedAtMs: 1,
      error: null,
    });
    mockUpgradeWinget.mockReturnValueOnce(new Promise((resolve) => (resolveUpgrade = resolve)));
    mockCancelUpgrade.mockResolvedValueOnce(undefined);

    render(<UpdatesPage items={[]} onSelectItem={vi.fn()} onRefreshInventory={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Rechercher les mises à jour" }));

    expect(await screen.findByText(/2 paquet\(s\) n'ont pas pu être listés/)).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Mettre à jour" }));
    expect(mockUpgradeWinget).toHaveBeenCalledWith("7zip.7zip", false);

    await user.click(await screen.findByRole("button", { name: "Annuler" }));
    expect(mockCancelUpgrade).toHaveBeenCalledTimes(1);

    resolveUpgrade({
      packageId: "7zip.7zip",
      success: false,
      message:
        "Mise à jour annulée car des processus utilisent encore l'application (bash.exe, ssh.exe). Fermez-les puis réessayez.",
      logPath:
        "C:\\Users\\Alice\\AppData\\Local\\Packages\\Microsoft.DesktopAppInstaller_8wekyb3d8bbwe\\LocalState\\DiagOutputDir\\Git.log",
    });
    expect(await screen.findByText(/bash\.exe, ssh\.exe/)).toBeTruthy();

    mockOpenUpgradeLog.mockResolvedValueOnce(undefined);
    await user.click(screen.getByRole("button", { name: "Ouvrir le journal" }));
    expect(mockOpenUpgradeLog).toHaveBeenCalledWith(
      "C:\\Users\\Alice\\AppData\\Local\\Packages\\Microsoft.DesktopAppInstaller_8wekyb3d8bbwe\\LocalState\\DiagOutputDir\\Git.log",
    );
  });

  it("displays Homebrew index date and warns instead of claiming up-to-date when index is stale", async () => {
    const user = userEvent.setup();
    const now = Date.now();
    const tenDaysAgo = now - 10 * 86_400_000;

    mockCheckWinget.mockResolvedValueOnce({
      manager: "homebrew",
      managerAvailable: true,
      updates: [],
      checkedAtMs: now,
      indexUpdatedAtMs: tenDaysAgo,
      indexWarning: "Impossible de rafraîchir l'index Homebrew (hors ligne) : résultats basés sur l'index local.",
      error: null,
    });

    render(<UpdatesPage items={[]} onSelectItem={vi.fn()} onRefreshInventory={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Rechercher les mises à jour" }));

    expect(await screen.findByText(/Index Homebrew :/)).toBeTruthy();
    expect(screen.getByText(/date de 10 jour\(s\)/)).toBeTruthy();
    expect(screen.getByText(/hors ligne/)).toBeTruthy();
    expect(screen.getByText("Aucune mise à jour dans l'index local (non confirmé)")).toBeTruthy();
    expect(screen.queryByText("Tous vos paquets sont à jour")).toBeNull();
  });
});
