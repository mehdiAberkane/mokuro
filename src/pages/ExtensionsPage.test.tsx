import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ExtensionsPage } from "./ExtensionsPage";
import { clearSessionState } from "../hooks/useSessionState";
import type { BrowserExtension, BrowserExtensionsReport } from "../types/inventory";

vi.mock("../services/inventoryService", () => ({
  listBrowserExtensions: vi.fn(),
  openBrowser: vi.fn(),
}));

import { listBrowserExtensions, openBrowser } from "../services/inventoryService";

const ID = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

function extension(over: Partial<BrowserExtension>): BrowserExtension {
  return {
    key: "chrome:Default:x",
    extensionId: ID,
    name: "Exemple",
    version: "1.0",
    description: null,
    browserId: "chrome",
    profileId: "Default",
    enabled: true,
    source: "store",
    provider: null,
    unsigned: false,
    permissions: [],
    allSites: false,
    hosts: [],
    hostCount: 0,
    permissionsKnown: true,
    ...over,
  };
}

const REPORT: BrowserExtensionsReport = {
  browsers: [
    {
      id: "chrome",
      name: "Google Chrome",
      accessDenied: false,
      profiles: [
        { id: "Default", name: "Alice" },
        { id: "Profile 1", name: "Travail" },
      ],
      extensionsPage: "chrome://extensions",
    },
    { id: "edge", name: "Microsoft Edge", accessDenied: true, profiles: [], extensionsPage: "edge://extensions" },
  ],
  extensions: [
    extension({ key: "a", name: "Bloqueur", allSites: true, permissions: ["cookies", "storage"] }),
    extension({ key: "b", name: "Inconnue", source: "external", profileId: "Profile 1" }),
  ],
};

describe("ExtensionsPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    clearSessionState();
    vi.mocked(listBrowserExtensions).mockResolvedValue(REPORT);
    vi.mocked(openBrowser).mockResolvedValue(undefined);
  });

  it("filtre les extensions et signale un navigateur illisible", async () => {
    const user = userEvent.setup();
    render(<ExtensionsPage privacyMode={false} />);
    expect(await screen.findByText("Bloqueur")).toBeTruthy();
    expect(screen.getByText("Lit et modifie tous les sites")).toBeTruthy();
    expect(screen.getByText("Alice")).toBeTruthy();
    expect(screen.getByText(/interdit à Mokuro de lire/)).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "À vérifier (1)" }));
    expect(screen.queryByText("Bloqueur")).toBeNull();
    expect(screen.getByText("Inconnue")).toBeTruthy();
  });

  it("ouvre le navigateur, copie l'adresse et masque le nom du profil", async () => {
    const user = userEvent.setup();
    render(<ExtensionsPage privacyMode />);
    await user.click(await screen.findByRole("button", { name: "Gérer Bloqueur" }));

    expect(openBrowser).toHaveBeenCalledWith("chrome");
    expect(await navigator.clipboard.readText()).toBe(`chrome://extensions/?id=${ID}`);
    expect(screen.getByRole("status").textContent).toContain("Profil 1");
    expect(document.body.textContent).not.toContain("Alice");
  });
});
