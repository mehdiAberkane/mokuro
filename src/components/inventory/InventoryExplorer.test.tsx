import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { InstalledItem } from "../../types/inventory";
import { InventoryExplorer } from "./InventoryExplorer";
import { resetSavedViewsCache } from "../../utils/savedViews";
import { resetItemAnnotationsCache } from "../../utils/itemAnnotations";
import { ItemDetailDrawer } from "./ItemDetailDrawer";

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetSavedViewsCache();
  resetItemAnnotationsCache();
});

const ITEMS: InstalledItem[] = [
  {
    id: "reg:hklm64:Editor",
    name: "Mock Studio",
    kind: "program",
    source: "registry_hklm_64",
    publisher: "MockCorp",
    version: "3.2.0",
    installLocation: "C:\\Program Files\\Mock Studio",
    drive: "C:",
    sizeBytes: 512 * 1024 * 1024,
    sizeSource: "disk_exact",
    installDate: "2026-08-01",
    lastUsedAt: null,
    uninstallString: "C:\\Program Files\\Mock Studio\\unins000.exe",
    displayIcon: null,
    steamAppId: null,
  },
  {
    id: "steam:900200",
    name: "Star Forge",
    kind: "game",
    source: "steam",
    publisher: "IndieLab",
    version: "build 778899",
    installLocation: "D:\\SteamLibrary\\steamapps\\common\\Star Forge",
    drive: "D:",
    sizeBytes: 18 * 1024 * 1024 * 1024,
    sizeSource: "steam_manifest",
    installDate: "2026-11-10",
    lastUsedAt: "2026-11-28",
    uninstallString: "steam://uninstall/900200",
    displayIcon: null,
    steamAppId: 900200,
  },
];

describe("InventoryExplorer & ItemDetailDrawer", () => {
  it("filters items, switches between table and grid view, and triggers item selection", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();

    render(
      <InventoryExplorer
        items={ITEMS}
        searchQuery=""
        selectedItemId={null}
        onSelectItem={onSelect}
      />,
    );

    expect(screen.getByText("Mock Studio")).toBeTruthy();
    expect(screen.getByText("Star Forge")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Jeux" }));
    expect(screen.queryByText("Mock Studio")).toBeNull();
    expect(screen.getByText("Star Forge")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Vue grille" }));
    await user.click(screen.getByText("Star Forge"));
    expect(onSelect).toHaveBeenCalledWith(ITEMS[1]);
  });

  it("moves between rows with the arrow keys and opens one with Enter", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    render(
      <InventoryExplorer items={ITEMS} searchQuery="" selectedItemId={null} onSelectItem={onSelect} />,
    );

    const rows = screen.getAllByRole("row").slice(1);
    rows[0].focus();
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(rows[1]);
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(rows[1]);
    await user.keyboard("{ArrowUp}{Enter}");
    expect(onSelect).toHaveBeenCalledWith(ITEMS[1]);

    await user.click(screen.getByRole("button", { name: "Vue grille" }));
    const card = screen.getByText("Mock Studio").closest<HTMLElement>("[data-nav-index]")!;
    card.focus();
    await user.keyboard(" ");
    expect(onSelect).toHaveBeenLastCalledWith(ITEMS[0]);
  });

  it("saves the filters, sort and search as a view and brings them back", async () => {
    const user = userEvent.setup();
    const onSearchChange = vi.fn();
    const { rerender } = render(
      <InventoryExplorer
        items={ITEMS}
        searchQuery="star"
        onSearchChange={onSearchChange}
        selectedItemId={null}
        onSelectItem={() => {}}
      />,
    );

    await user.click(screen.getByRole("button", { name: "Jeux" }));
    await user.click(screen.getByRole("button", { name: /Enregistrer la vue/ }));
    await user.type(screen.getByLabelText("Nom de la vue"), "Jeux star{Enter}");
    const select = () => screen.getByLabelText<HTMLSelectElement>("Vue enregistrée");
    expect(select().selectedOptions[0].textContent).toBe("Jeux star");

    await user.click(screen.getByRole("button", { name: "Tous" }));
    rerender(
      <InventoryExplorer
        items={ITEMS}
        searchQuery=""
        onSearchChange={onSearchChange}
        selectedItemId={null}
        onSelectItem={() => {}}
      />,
    );
    expect(select().value).toBe("");
    expect(screen.getByText("Mock Studio")).toBeTruthy();

    await user.selectOptions(select(), "Jeux star");
    expect(onSearchChange).toHaveBeenLastCalledWith("star");
    expect(screen.queryByText("Mock Studio")).toBeNull();

    rerender(
      <InventoryExplorer
        items={ITEMS}
        searchQuery="star"
        onSearchChange={onSearchChange}
        selectedItemId={null}
        onSelectItem={() => {}}
      />,
    );
    await user.click(screen.getByRole("button", { name: "Supprimer la vue Jeux star" }));
    expect(select().disabled).toBe(true);
  });

  it("edits tags and the note in the drawer and shows them in the list", async () => {
    const user = userEvent.setup();
    const drawer = render(<ItemDetailDrawer item={ITEMS[1]} onClose={() => {}} />);

    await user.click(screen.getByRole("button", { name: "À garder" }));
    expect(screen.getByRole("button", { name: "À garder" }).getAttribute("aria-pressed")).toBe("true");
    await user.type(screen.getByLabelText("Nouvelle étiquette"), "Coop{Enter}");
    await user.type(screen.getByLabelText("Note personnelle"), "Sauvegardes sur le NAS");
    drawer.unmount();

    render(
      <InventoryExplorer items={ITEMS} searchQuery="" selectedItemId={null} onSelectItem={() => {}} />,
    );
    const row = screen.getByText("Star Forge").closest("tr")!;
    expect(row.textContent).toContain("À garder");
    expect(row.textContent).toContain("Coop");
    expect(screen.getByRole("img", { name: "Note personnelle" }).textContent).toBe(
      "Sauvegardes sur le NAS",
    );
  });

  it("renders item details in drawer and closes on Escape", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();

    render(<ItemDetailDrawer item={ITEMS[1]} onClose={onClose} />);

    expect(screen.getByRole("dialog")).toBeTruthy();
    expect(screen.getByText("900200")).toBeTruthy();
    expect(screen.getByText("D:\\SteamLibrary\\steamapps\\common\\Star Forge")).toBeTruthy();

    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("triggers quick uninstall callback without opening generic row click", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    const onRequestUninstall = vi.fn();

    render(
      <InventoryExplorer
        items={ITEMS}
        searchQuery=""
        selectedItemId={null}
        onSelectItem={onSelect}
        onRequestUninstall={onRequestUninstall}
      />,
    );

    await user.click(screen.getByRole("button", { name: "Désinstaller Mock Studio" }));
    expect(onRequestUninstall).toHaveBeenCalledWith(ITEMS[0]);
    expect(onSelect).not.toHaveBeenCalled();
  });

  it("displays startup impact badge and filters active startup items", async () => {
    const user = userEvent.setup();
    const withStartup: InstalledItem[] = [
      { ...ITEMS[0], startupImpact: "active" },
      { ...ITEMS[1], startupImpact: "none" },
    ];

    render(
      <InventoryExplorer
        items={withStartup}
        searchQuery=""
        selectedItemId={null}
        onSelectItem={vi.fn()}
      />,
    );

    expect(screen.getAllByText("Actif au démarrage").length).toBeGreaterThanOrEqual(1);

    await user.selectOptions(
      screen.getByLabelText("Filtrer par démarrage Windows"),
      "active",
    );
    expect(screen.getByText("Mock Studio")).toBeTruthy();
    expect(screen.queryByText("Star Forge")).toBeNull();
  });
});
