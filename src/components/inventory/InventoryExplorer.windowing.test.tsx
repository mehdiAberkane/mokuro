import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { InstalledItem } from "../../types/inventory";
import { InventoryExplorer } from "./InventoryExplorer";

const ROW_HEIGHT = 63;

function makeItems(count: number): InstalledItem[] {
  return Array.from({ length: count }, (_, i) => ({
    id: `fake:${i}`,
    name: `Fictif ${String(i).padStart(4, "0")}`,
    kind: "program",
    source: "ms_store",
    publisher: null,
    version: null,
    installLocation: null,
    drive: null,
    sizeBytes: (count - i) * 1_000_000,
    sizeSource: "disk_exact",
    installDate: null,
    lastUsedAt: null,
    uninstallString: null,
    displayIcon: null,
    steamAppId: null,
  }));
}

const onSelect = vi.fn();
const explorer = (items: InstalledItem[], freezeOrder = false) => (
  <main data-scroll-container>
    <InventoryExplorer
      items={items}
      searchQuery=""
      selectedItemId={null}
      onSelectItem={onSelect}
      freezeOrder={freezeOrder}
    />
  </main>
);
const names = () => screen.getAllByText(/^Fictif \d+$/).map((el) => el.textContent);

beforeEach(() => {
  // jsdom ne calcule pas de mise en page : hauteur fixe pour la zone défilante et les lignes.
  vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(650);
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(ROW_HEIGHT);
  vi.spyOn(Element.prototype, "scrollHeight", "get").mockReturnValue(1000 * ROW_HEIGHT);
  // Le contenu remonte quand la zone défile.
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const scroller = this.parentElement?.closest("[data-scroll-container]");
    return new DOMRect(0, scroller ? -scroller.scrollTop : 0, 1000, ROW_HEIGHT);
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("InventoryExplorer sur un gros inventaire", () => {
  it("renders only the visible rows of 1000 items and follows scrolling", () => {
    render(explorer(makeItems(1000)));

    expect(names().length).toBeLessThan(40);
    expect(screen.getByText("Fictif 0000")).toBeTruthy();
    expect(screen.queryByText("Fictif 0500")).toBeNull();

    const main = screen.getByRole("main");
    main.scrollTop = 500 * ROW_HEIGHT;
    fireEvent.scroll(main);
    expect(screen.getByText("Fictif 0500")).toBeTruthy();
    expect(screen.queryByText("Fictif 0000")).toBeNull();
  });

  it("keeps the row order while sizes are coming in, then sorts again", () => {
    const items = makeItems(3);
    const updated = items.map((item, i) => (i === 2 ? { ...item, sizeBytes: 9e12 } : item));
    const { rerender } = render(explorer(items, true));
    expect(names()).toEqual(["Fictif 0000", "Fictif 0001", "Fictif 0002"]);

    rerender(explorer(updated, true));
    expect(names()).toEqual(["Fictif 0000", "Fictif 0001", "Fictif 0002"]);

    rerender(explorer(updated, false));
    expect(names()).toEqual(["Fictif 0002", "Fictif 0000", "Fictif 0001"]);
  });

  it("still applies a sort chosen by the user, and shows new items, during a scan", () => {
    const items = makeItems(2);
    const { rerender } = render(explorer(items, true));
    fireEvent.change(screen.getByLabelText("Trier par"), { target: { value: "name" } });
    expect(names()).toEqual(["Fictif 0001", "Fictif 0000"]);

    rerender(explorer(makeItems(3), true));
    expect(names()).toEqual(["Fictif 0002", "Fictif 0001", "Fictif 0000"]);
  });
});
