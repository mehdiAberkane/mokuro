import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { InstalledItem } from "../types/inventory";
import { StoragePage } from "./StoragePage";

const GB = 1024 * 1024 * 1024;

const ITEMS: InstalledItem[] = [
  {
    id: "steam:100",
    name: "Dormant Titan",
    kind: "game",
    source: "steam",
    publisher: "GameCorp",
    version: "build 10",
    installLocation: "D:\\SteamLibrary\\steamapps\\common\\DormantTitan",
    drive: "D:",
    sizeBytes: 50 * GB,
    sizeSource: "steam_manifest",
    installDate: "2023-01-10",
    lastUsedAt: "2024-02-01",
    uninstallString: "steam://uninstall/100",
    displayIcon: null,
    steamAppId: 100,
  },
  {
    id: "reg:hklm64:CreativeSuite",
    name: "Creative Suite",
    kind: "program",
    source: "registry_hklm_64",
    publisher: "DesignCo",
    version: "2026.1",
    installLocation: "C:\\Program Files\\CreativeSuite",
    drive: "C:",
    sizeBytes: 12 * GB,
    sizeSource: "disk_exact",
    installDate: "2024-05-01",
    lastUsedAt: null,
    uninstallString: "C:\\Program Files\\CreativeSuite\\uninst.exe",
    displayIcon: null,
    steamAppId: null,
  },
];

afterEach(() => {
  cleanup();
});

describe("StoragePage", () => {
  it("renders interactive drive & category charts, dormant programs and filters by drive", async () => {
    const user = userEvent.setup();
    const onSelectItem = vi.fn();

    render(<StoragePage items={ITEMS} onSelectItem={onSelectItem} />);

    expect(screen.getByText("Logiciels vs Jeux vidéo")).toBeTruthy();
    expect(screen.getByText("Espace occupé par volume")).toBeTruthy();
    expect(screen.getByText("Programmes dormants les plus lourds")).toBeTruthy();

    // Seul l'élément à date d'utilisation ancienne est dormant ; l'autre est à part
    expect(screen.getByText("1 élément(s) potentiellement récupérable(s)")).toBeTruthy();
    expect(screen.getByText("Usage inconnu (1)")).toBeTruthy();
    expect(screen.getAllByText("Dormant Titan").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("Creative Suite").length).toBeGreaterThanOrEqual(1);

    // Filtrer sur le disque C: via le selecteur
    await user.selectOptions(
      screen.getByLabelText("Filtrer l'analyse par volume"),
      "C:",
    );

    expect(screen.queryByText("Dormant Titan")).toBeNull();
    expect(screen.getAllByText("Creative Suite").length).toBeGreaterThanOrEqual(1);

    // Cliquer sur Creative Suite ouvre la fiche détaillée
    await user.click(screen.getAllByText("Creative Suite")[0]);
    expect(onSelectItem).toHaveBeenCalledWith(ITEMS[1]);
  });

  it("explique l'espace libre et les clones APFS sur Mac seulement", () => {
    const note = /clones APFS/;
    const { unmount } = render(<StoragePage items={ITEMS} onSelectItem={vi.fn()} />);
    expect(screen.queryByText(note)).toBeNull();
    unmount();

    vi.stubGlobal("navigator", { userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)" });
    try {
      const drives = [
        { drive: "/", totalBytes: 1000e9, freeBytes: 400e9, usedBytes: 600e9 },
        { drive: "/Volumes/Externe", totalBytes: 500e9, freeBytes: 100e9, usedBytes: 400e9 },
      ];
      render(<StoragePage items={ITEMS} drives={drives} onSelectItem={vi.fn()} />);
      expect(screen.getByText(note)).toBeTruthy();
      expect(screen.getByText("Disque de démarrage")).toBeTruthy();
      expect(screen.getByText("Externe")).toBeTruthy();
      expect(screen.getByText("400 Go libres")).toBeTruthy();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
