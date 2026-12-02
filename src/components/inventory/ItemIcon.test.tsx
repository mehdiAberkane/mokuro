import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render } from "@testing-library/react";
import { ItemIcon } from "./ItemIcon";

vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string) => `asset://localhost/${encodeURIComponent(path)}`,
}));

afterEach(() => {
  cleanup();
});

describe("ItemIcon", () => {
  it("renders a cached asset image and falls back gracefully on load error", () => {
    const { container } = render(
      <ItemIcon
        item={{
          name: "Star Forge",
          kind: "game",
          steamAppId: 900200,
          iconCachePath: "C:\\AppData\\Local\\Mokuro\\icon-cache\\abc123.jpg",
        }}
        size="md"
      />,
    );

    const img = container.querySelector("img");
    expect(img).not.toBeNull();
    expect(img?.getAttribute("src")).toContain("asset://localhost/");
    expect(img?.className).toContain("object-cover");

    // Simuler un échec de chargement d'image -> doit basculer sur l'icône SVG de repli
    fireEvent.error(img!);
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("svg")).not.toBeNull();
  });

  it("renders fallback SVG icon when iconCachePath is missing", () => {
    const { container } = render(
      <ItemIcon
        item={{
          name: "Mock Studio",
          kind: "program",
          steamAppId: null,
          iconCachePath: null,
        }}
        size="lg"
      />,
    );

    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("svg")).not.toBeNull();
  });
});
