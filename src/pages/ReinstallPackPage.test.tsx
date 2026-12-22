import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { InstalledItem } from "../types/inventory";
import { ReinstallPackPage } from "./ReinstallPackPage";
import { clearSessionState } from "../hooks/useSessionState";

const mockDiscoverWinget = vi.fn();

vi.mock("../services/inventoryService", () => ({
  discoverInstalledPackages: () => mockDiscoverWinget(),
}));

const ITEMS: InstalledItem[] = [
  {
    id: "reg:hklm64:7-Zip",
    name: "7-Zip 24.08 (x64)",
    kind: "program",
    source: "registry_hklm_64",
    publisher: "Igor Pavlov",
    version: "24.08",
    installLocation: "C:\\Program Files\\7-Zip",
    drive: "C:",
    sizeBytes: 6_000_000,
    sizeSource: "disk_exact",
    installDate: "2025-03-01",
    lastUsedAt: null,
    uninstallString: null,
    displayIcon: null,
    steamAppId: null,
  },
];

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  clearSessionState();
});

describe("ReinstallPackPage", () => {
  it("détecte les IDs winget et compare un manifeste distant dans PC Diff", async () => {
    mockDiscoverWinget.mockResolvedValue({
      manager: "winget",
      managerAvailable: true,
      packages: [
        {
          packageIdentifier: "7zip.7zip",
          source: "winget",
          matchedItemId: "reg:hklm64:7-Zip",
        },
      ],
      matchedByItemId: {
        "reg:hklm64:7-Zip": "7zip.7zip",
      },
      checkedAtMs: 1_700_000_000_000,
      error: null,
    });

    const user = userEvent.setup();
    render(<ReinstallPackPage items={ITEMS} onSelectItem={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: /Détecter les IDs winget/i }));
    expect(await screen.findByText("7zip.7zip")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: /Comparateur PC Diff/i }));

    const remoteJson = JSON.stringify({
      format: "mokuro-reinstall-pack",
      schemaVersion: 1,
      exportedAt: "2026-12-01T10:00:00.000Z",
      label: "PC Secondaire",
      itemCount: 2,
      items: [
        {
          name: "7-Zip 24.09 (x64)",
          publisher: "Igor Pavlov",
          version: "24.09",
          kind: "program",
          source: "registry_hklm_64",
          wingetId: "7zip.7zip",
          steamAppId: null,
        },
        {
          name: "Git",
          publisher: "The Git Development Community",
          version: "2.47.1",
          kind: "program",
          source: "registry_hklm_64",
          wingetId: "Git.Git",
          steamAppId: null,
        },
      ],
    });

    const textarea = screen.getByLabelText(/Coller un manifeste JSON/i);
    fireEvent.change(textarea, { target: { value: remoteJson } });
    await user.click(screen.getByRole("button", { name: /Comparer avec ce PC/i }));

    expect(screen.getByText(/Comparaison avec « PC Secondaire »/i)).toBeTruthy();
    expect(screen.getByText("Git.Git")).toBeTruthy();
    expect(screen.getByText(/Absent de ce PC/i)).toBeTruthy();

    await user.click(screen.getByRole("button", { name: /Écarts de version/i }));
    expect(screen.getByText(/Ce PC : 24\.08/i)).toBeTruthy();
    expect(screen.getByText(/Autre PC : 24\.09/i)).toBeTruthy();
  });

  it("refuse un fichier trop volumineux sans le lire", async () => {
    const user = userEvent.setup();
    const { container } = render(<ReinstallPackPage items={ITEMS} onSelectItem={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: /Comparateur PC Diff/i }));

    const text = vi.fn(() => Promise.resolve("{}"));
    const file = new File(["{}"], "pack.json", { type: "application/json" });
    Object.defineProperties(file, { size: { value: 3 * 1024 ** 3 }, text: { value: text } });
    const input = container.querySelector<HTMLInputElement>('input[type="file"]');
    await user.upload(input!, file);

    expect(await screen.findByText(/taille maximale autorisée/)).toBeTruthy();
    expect(text).not.toHaveBeenCalled();
  });

  it("signale un refus du presse-papiers", async () => {
    const user = userEvent.setup();
    vi.spyOn(navigator.clipboard, "writeText").mockRejectedValue(new Error("refusé"));
    render(<ReinstallPackPage items={ITEMS} onSelectItem={vi.fn()} />);

    const copyButtons = screen
      .getAllByRole<HTMLButtonElement>("button", { name: /Copier/ })
      .filter((button) => !button.disabled);
    await user.click(copyButtons[0]);
    expect((await screen.findByRole("alert")).textContent).toMatch(/presse-papiers/);
  });

  it("prépare un Brewfile sur Mac et n'ajoute un cask proposé que sur demande", async () => {
    const userAgent = vi
      .spyOn(window.navigator, "userAgent", "get")
      .mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 15_2)");
    const macItems = [
      { ...ITEMS[0], id: "brew:formula:wget", name: "wget", source: "homebrew_formula" as const },
      { ...ITEMS[0], id: "mac:io.comet", name: "Comet", source: "mac_app" as const },
    ];
    mockDiscoverWinget.mockResolvedValue({
      manager: "homebrew",
      managerAvailable: true,
      packages: [
        { packageIdentifier: "wget", source: "homebrew/core", matchedItemId: "brew:formula:wget" },
      ],
      matchedByItemId: { "brew:formula:wget": "wget" },
      brewfile: {
        entries: { "brew:formula:wget": { kind: "brew", name: "wget", masId: null } },
        suggestions: { "mac:io.comet": { token: "comet", homepage: null } },
      },
      checkedAtMs: 1_700_000_000_000,
      error: null,
    });

    const user = userEvent.setup();
    render(<ReinstallPackPage items={macItems} onSelectItem={vi.fn()} />);
    expect(screen.queryByText(/winget import/)).toBeNull();
    await user.click(screen.getByRole("button", { name: "Détecter les paquets Homebrew" }));
    expect(await screen.findByText(/retirer le premier # pour les installer # cask "comet" # Comet/)).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Ajouter le cask comet au Brewfile" }));
    expect(screen.getByText(/# Applications cask "comet"/)).toBeTruthy();
    expect(screen.getAllByRole<HTMLInputElement>("checkbox").every((box) => box.checked)).toBe(true);

    await user.click(screen.getByRole("button", { name: /Comparateur PC Diff/i }));
    fireEvent.change(screen.getByLabelText(/Coller un manifeste JSON/i), {
      target: { value: 'brew "wget"\nbrew "nmap"\nsystem "id"\n' },
    });
    await user.click(screen.getByRole("button", { name: /Comparer avec ce PC/i }));
    expect(screen.getByText("Brewfile importé")).toBeTruthy();
    expect(screen.getByText(/1 ligne\(s\) non reconnue/)).toBeTruthy();
    expect(screen.getByRole("button", { name: /Exporter les manquants \(1 Homebrew\)/ })).toBeTruthy();
    userAgent.mockRestore();
  });
});
