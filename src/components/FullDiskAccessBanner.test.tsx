// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { FullDiskAccessBanner, bannerDismissed } from "./FullDiskAccessBanner";

const getAccess = vi.fn();
const openSettings = vi.fn();
vi.mock("../services/fullDiskAccessService", () => ({
  getFullDiskAccess: () => getAccess(),
  openFullDiskAccessSettings: () => openSettings(),
}));

const TITLE = "Mokuro n'a pas l'accès complet au disque";

describe("FullDiskAccessBanner", () => {
  beforeEach(() => {
    getAccess.mockReset();
    openSettings.mockReset().mockResolvedValue(undefined);
    bannerDismissed.set(false);
  });
  afterEach(cleanup);

  it("s'affiche sans le droit, ouvre les Réglages, et disparaît une fois le droit accordé", async () => {
    getAccess.mockResolvedValue("denied");
    render(<FullDiskAccessBanner />);
    expect(await screen.findByText(TITLE)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Ouvrir Réglages Système" }));
    expect(openSettings).toHaveBeenCalledOnce();

    getAccess.mockResolvedValue("granted");
    fireEvent.focus(window);
    await waitFor(() => expect(screen.queryByText(TITLE)).toBeNull());
  });

  it.each(["granted", "unknown", "not_applicable"])("reste absent si l'état est %s", async (state) => {
    getAccess.mockResolvedValue(state);
    render(<FullDiskAccessBanner />);
    await waitFor(() => expect(getAccess).toHaveBeenCalled());
    await Promise.resolve();
    expect(screen.queryByText(TITLE)).toBeNull();
  });

  it("reste masqué après fermeture, jusqu'à ce que le droit soit accordé puis perdu", async () => {
    getAccess.mockResolvedValue("denied");
    render(<FullDiskAccessBanner />);
    await screen.findByText(TITLE);
    fireEvent.click(screen.getByRole("button", { name: /Masquer/ }));
    expect(screen.queryByText(TITLE)).toBeNull();

    getAccess.mockResolvedValue("granted");
    fireEvent.focus(window);
    await waitFor(() => expect(bannerDismissed.get()).toBe(false));
    getAccess.mockResolvedValue("denied");
    fireEvent.focus(window);
    expect(await screen.findByText(TITLE)).toBeTruthy();
  });
});
