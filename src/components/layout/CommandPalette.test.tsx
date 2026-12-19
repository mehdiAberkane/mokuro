import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { CommandPalette, type PaletteCommand } from "./CommandPalette";

afterEach(cleanup);

function setup(searchEntries?: (q: string) => PaletteCommand[]) {
  const runs = { storage: vi.fn(), evolution: vi.fn(), rescan: vi.fn() };
  const onClose = vi.fn();
  const commands: PaletteCommand[] = [
    { id: "storage", label: "Stockage", group: "Aller à", run: runs.storage },
    { id: "evolution", label: "Évolution", group: "Aller à", run: runs.evolution },
    { id: "rescan", label: "Rafraîchir l'inventaire", group: "Actions", shortcut: "F5", keywords: "scan", run: runs.rescan },
  ];
  render(<CommandPalette open onClose={onClose} commands={commands} searchEntries={searchEntries} />);
  return { runs, onClose, user: userEvent.setup() };
}

describe("CommandPalette", () => {
  it("filters without accents and runs the highlighted command with Enter", async () => {
    const { runs, onClose, user } = setup();
    expect(screen.getByRole("combobox")).toBe(document.activeElement);
    await user.keyboard("evol");
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Évolution"]);
    await user.keyboard("{Enter}");
    expect(onClose).toHaveBeenCalled();
    expect(runs.evolution).toHaveBeenCalledTimes(1);
  });

  it("moves with the arrows, wraps around and matches keywords", async () => {
    const { runs, user } = setup();
    await user.keyboard("{ArrowUp}");
    expect(screen.getAllByRole("option")[2].getAttribute("aria-selected")).toBe("true");
    await user.keyboard("{ArrowDown}{ArrowDown}{Enter}");
    expect(runs.evolution).toHaveBeenCalledTimes(1);

    cleanup();
    const second = setup();
    await second.user.keyboard("scan{Enter}");
    expect(second.runs.rescan).toHaveBeenCalledTimes(1);
  });

  it("adds inventory entries for the typed text and closes on Escape without bubbling", async () => {
    const openItem = vi.fn();
    const windowEscape = vi.fn();
    window.addEventListener("keydown", windowEscape);
    const { onClose, user } = setup((q) =>
      q === "zz" ? [{ id: "item:1", label: "Zzz Tool", group: "Éléments", run: openItem }] : [],
    );

    await user.keyboard("zz");
    expect(screen.getByText("Éléments")).toBeTruthy();
    await user.click(screen.getByText("Zzz Tool"));
    expect(openItem).toHaveBeenCalledTimes(1);

    cleanup();
    const second = setup();
    await second.user.keyboard("{Escape}");
    expect(second.onClose).toHaveBeenCalledTimes(1);
    expect(windowEscape).not.toHaveBeenCalledWith(expect.objectContaining({ key: "Escape" }));
    window.removeEventListener("keydown", windowEscape);
    expect(onClose).toHaveBeenCalled();
  });
});
