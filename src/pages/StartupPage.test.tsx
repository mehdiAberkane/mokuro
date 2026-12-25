import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StartupPage } from "./StartupPage";
import type { StartupManagerReport } from "../types/inventory";

vi.mock("../services/inventoryService", () => ({
  listStartupEntries: vi.fn(),
  toggleStartupEntry: vi.fn(),
  openMacosLoginItemsSettings: vi.fn(),
}));

import {
  listStartupEntries,
  openMacosLoginItemsSettings,
  toggleStartupEntry,
} from "../services/inventoryService";

const MOCK_REPORT: StartupManagerReport = {
  platform: "windows",
  supportsLoginItemsShortcut: false,
  notes: ["Synchronisé avec StartupApproved."],
  entries: [
    {
      id: "su-1",
      name: "Discord",
      source: "registry_run_hkcu",
      scope: "user",
      command: "C:\\Users\\Alice\\AppData\\Local\\Discord\\Update.exe",
      executablePath: "C:\\Users\\Alice\\AppData\\Local\\Discord\\Update.exe",
      enabled: true,
      onDemand: false,
      canToggle: true,
      requiresAdmin: false,
      protected: false,
      protectedReason: null,
      readonlyReason: null,
    },
    {
      id: "su-2",
      name: "SecurityHealth",
      source: "registry_run_hklm",
      scope: "system",
      command: "C:\\Windows\\system32\\SecurityHealthSystray.exe",
      executablePath: "C:\\Windows\\system32\\SecurityHealthSystray.exe",
      enabled: true,
      onDemand: false,
      canToggle: false,
      requiresAdmin: true,
      protected: true,
      protectedReason: "Composant de sécurité ou antivirus protégé contre la désactivation.",
      readonlyReason: null,
    },
  ],
};

describe("StartupPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    window.localStorage.clear();
  });

  it("désactive un élément réversible, l'enregistre dans le journal et masque les chemins en mode confidentialité", async () => {
    const user = userEvent.setup();
    vi.mocked(listStartupEntries).mockResolvedValue(MOCK_REPORT);
    vi.mocked(toggleStartupEntry)
      .mockResolvedValueOnce({
        id: "su-1",
        name: "Discord",
        enabled: false,
        message: "« Discord » a été désactivé au démarrage (modification réversible).",
      })
      .mockResolvedValueOnce({
        id: "su-1",
        name: "Discord",
        enabled: true,
        message: "« Discord » a été réactivé au démarrage (modification réversible).",
      });

    render(<StartupPage privacyMode={true} />);

    await waitFor(() => expect(screen.getByText("Discord")).toBeTruthy());

    // Le nom d'utilisateur doit être masqué en mode confidentialité
    expect(screen.queryByText(/Alice/)).toBeNull();

    // L'élément protégé ne propose pas de bouton Désactiver
    expect(screen.getAllByRole("button", { name: /Désactiver/i })).toHaveLength(1);

    // Désactivation de Discord
    await user.click(screen.getByRole("button", { name: /Désactiver/i }));
    await waitFor(() =>
      expect(toggleStartupEntry).toHaveBeenCalledWith("su-1", false),
    );
    expect(screen.getByText(/Journal des modifications \(1\)/)).toBeTruthy();

    // Rétablissement depuis le journal
    await user.click(screen.getByRole("button", { name: /Rétablir/i }));
    await waitFor(() =>
      expect(toggleStartupEntry).toHaveBeenCalledWith("su-1", true),
    );
  });

  it("affiche le raccourci Réglages Système → Ouverture sous macOS", async () => {
    const user = userEvent.setup();
    vi.mocked(listStartupEntries).mockResolvedValue({
      platform: "macos",
      supportsLoginItemsShortcut: true,
      notes: ["Agents utilisateur via launchctl."],
      entries: [],
    });
    vi.mocked(openMacosLoginItemsSettings).mockResolvedValue(undefined);

    render(<StartupPage privacyMode={false} />);

    const btn = await screen.findByRole("button", {
      name: /Réglages Système → Ouverture/i,
    });
    await user.click(btn);
    expect(openMacosLoginItemsSettings).toHaveBeenCalledTimes(1);
  });
});
