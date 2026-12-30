import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { SettingsPage } from "./SettingsPage";
import { INITIAL_UPDATE_STATE } from "../services/updaterService";
import type { AutostartStatus } from "../types/inventory";

const mocks = vi.hoisted(() => ({
  getAutostartStatus: vi.fn<() => Promise<AutostartStatus>>(),
  setAutostartEnabled: vi.fn<(enable: boolean) => Promise<AutostartStatus>>(),
}));

vi.mock("../services/inventoryService", () => ({
  getAutostartStatus: mocks.getAutostartStatus,
  setAutostartEnabled: mocks.setAutostartEnabled,
}));

describe("SettingsPage — Démarrage automatique", () => {
  beforeEach(() => {
    window.localStorage.clear();
    mocks.getAutostartStatus.mockReset();
    mocks.setAutostartEnabled.mockReset();
  });

  afterEach(() => {
    cleanup();
  });

  it("lit l'état réel du démarrage automatique et permet de l'activer puis de le désactiver", async () => {
    const user = userEvent.setup();
    mocks.getAutostartStatus.mockResolvedValueOnce({
      enabled: false,
      supported: true,
      scope: "user",
      note: null,
    });
    mocks.setAutostartEnabled
      .mockResolvedValueOnce({
        enabled: true,
        supported: true,
        scope: "user",
        note: null,
      })
      .mockResolvedValueOnce({
        enabled: false,
        supported: true,
        scope: "user",
        note: null,
      });

    render(
      <SettingsPage
        appInfo={{ name: "mokuro", version: "0.9.0", platform: "windows" }}
        portableDirs={[]}
        onAddPortableDir={vi.fn()}
        onRemovePortableDir={vi.fn()}
        privacyMode={false}
        onTogglePrivacyMode={vi.fn()}
        onExportAnonymizedJson={vi.fn().mockResolvedValue("{}")}
        updateState={INITIAL_UPDATE_STATE}
        onCheckForUpdates={vi.fn()}
        onInstallUpdate={vi.fn()}
      />,
    );

    const toggle = await screen.findByRole("switch", {
      name: "Lancer Mokuro au démarrage du système",
    });
    await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("false"));

    await user.click(toggle);
    await waitFor(() => {
      expect(mocks.setAutostartEnabled).toHaveBeenCalledWith(true);
      expect(toggle.getAttribute("aria-checked")).toBe("true");
    });

    await user.click(toggle);
    await waitFor(() => {
      expect(mocks.setAutostartEnabled).toHaveBeenCalledWith(false);
      expect(toggle.getAttribute("aria-checked")).toBe("false");
    });
  });

  it("permet de changer l'apparence visuelle et persiste le thème choisi", async () => {
    const user = userEvent.setup();
    mocks.getAutostartStatus.mockResolvedValueOnce({
      enabled: false,
      supported: true,
      scope: "user",
      note: null,
    });

    render(
      <SettingsPage
        appInfo={{ name: "mokuro", version: "0.9.0", platform: "windows" }}
        portableDirs={[]}
        onAddPortableDir={vi.fn()}
        onRemovePortableDir={vi.fn()}
        privacyMode={false}
        onTogglePrivacyMode={vi.fn()}
        onExportAnonymizedJson={vi.fn().mockResolvedValue("{}")}
        updateState={INITIAL_UPDATE_STATE}
        onCheckForUpdates={vi.fn()}
        onInstallUpdate={vi.fn()}
      />,
    );

    const nordOption = screen.getByRole("radio", { name: /Ardoise Nord/i });
    await user.click(nordOption);
    expect(nordOption.getAttribute("aria-checked")).toBe("true");
    expect(document.documentElement.dataset.theme).toBe("nord");

    const lightOption = screen.getByRole("radio", { name: /Clair/i });
    await user.click(lightOption);
    expect(lightOption.getAttribute("aria-checked")).toBe("true");
    expect(document.documentElement.dataset.theme).toBe("light");
  });
});
