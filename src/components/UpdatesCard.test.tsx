import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { INITIAL_UPDATE_STATE } from "../services/updaterService";
import { UpdatesCard } from "./UpdatesCard";

afterEach(() => {
  cleanup();
});

describe("UpdatesCard", () => {
  it("triggers manual update check when up-to-date", async () => {
    const user = userEvent.setup();
    const onCheck = vi.fn();
    const onInstall = vi.fn();

    render(
      <UpdatesCard
        appVersion="0.1.0"
        updateState={{ ...INITIAL_UPDATE_STATE, status: "up-to-date" }}
        onCheckForUpdates={onCheck}
        onInstallUpdate={onInstall}
      />,
    );

    expect(screen.getByText("Vous utilisez la dernière version de Mokuro.")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Rechercher des mises à jour" }));
    expect(onCheck).toHaveBeenCalledTimes(1);
  });

  it("displays available version notes and triggers installation", async () => {
    const user = userEvent.setup();
    const onCheck = vi.fn();
    const onInstall = vi.fn();

    render(
      <UpdatesCard
        appVersion="0.1.0"
        updateState={{
          ...INITIAL_UPDATE_STATE,
          status: "available",
          availableUpdate: {
            version: "0.2.0",
            currentVersion: "0.1.0",
            body: "- Nouveau scanner Microsoft Store",
          },
        }}
        onCheckForUpdates={onCheck}
        onInstallUpdate={onInstall}
      />,
    );

    expect(screen.getByText("v0.2.0 disponible")).toBeTruthy();
    expect(screen.getByText("- Nouveau scanner Microsoft Store")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Installer et redémarrer" }));
    expect(onInstall).toHaveBeenCalledTimes(1);
  });
});
