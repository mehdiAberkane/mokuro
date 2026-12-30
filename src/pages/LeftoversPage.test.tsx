import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { LeftoversPage } from "./LeftoversPage";
import { clearSessionState } from "../hooks/useSessionState";

const mockScanOrphans = vi.fn();
const mockCancelOrphanScan = vi.fn();
const mockOpenOrphan = vi.fn();
const mockArchiveOrphan = vi.fn();
const mockTrashOrphan = vi.fn();

vi.mock("../services/inventoryService", () => ({
  scanOrphanLeftovers: () => mockScanOrphans(),
  cancelOrphanScan: () => mockCancelOrphanScan(),
  openOrphanLocation: (...args: unknown[]) => mockOpenOrphan(...args),
  archiveOrphanLeftover: (...args: unknown[]) => mockArchiveOrphan(...args),
  trashOrphanLeftover: (...args: unknown[]) => mockTrashOrphan(...args),
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  clearSessionState();
});

describe("LeftoversPage", () => {
  it("scans orphan leftovers, filters by confidence, and sends to Recycle Bin after confirmation", async () => {
    const user = userEvent.setup();

    mockScanOrphans.mockResolvedValueOnce({
      items: [
        {
          id: "orphan:aaa111",
          name: "OldRemovedSuite",
          category: "appdata_local",
          path: "C:\\Users\\Alice\\AppData\\Local\\OldRemovedSuite",
          sizeBytes: 45 * 1024 * 1024,
          lastModifiedDate: "2025-06-10",
          inactiveDays: 500,
          confidence: "high",
          reason: "Aucun programme correspondant détecté et inactif depuis 500 jours.",
        },
        {
          id: "orphan:bbb222",
          name: "RecentMysteryTool",
          category: "appdata_roaming",
          path: "C:\\Users\\Alice\\AppData\\Roaming\\RecentMysteryTool",
          sizeBytes: 5 * 1024 * 1024,
          lastModifiedDate: "2026-12-01",
          inactiveDays: 2,
          confidence: "low",
          reason: "Modifié récemment (il y a 2 j) — vérifier qu'il ne s'agit pas d'un outil portable.",
        },
      ],
      totalBytes: 50 * 1024 * 1024,
      highConfidenceCount: 1,
      scannedAtMs: 1_796_300_000_000,
    });
    mockTrashOrphan.mockResolvedValueOnce(undefined);

    render(<LeftoversPage privacyMode={true} />);

    await user.click(screen.getByRole("button", { name: "Analyser les résidus" }));

    expect(await screen.findByText("OldRemovedSuite")).toBeTruthy();
    // En mode confidentialité, le nom d'utilisateur doit être masqué
    expect(screen.getByText("%LOCALAPPDATA%\\OldRemovedSuite")).toBeTruthy();

    // Filtrer sur confiance élevée
    await user.click(screen.getByRole("button", { name: "Élevée" }));
    expect(screen.queryByText("RecentMysteryTool")).toBeNull();

    // Ouvrir la confirmation Corbeille puis confirmer
    await user.click(screen.getByRole("button", { name: "Corbeille…" }));
    expect(screen.getByRole("button", { name: "Confirmer (Corbeille)" })).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Confirmer (Corbeille)" }));
    expect(mockTrashOrphan).toHaveBeenCalledWith("orphan:aaa111");
    expect(screen.queryByText("OldRemovedSuite")).toBeNull();
  });

  it("locks each row on its own while it goes to the Recycle Bin", async () => {
    const user = userEvent.setup();
    const leftover = (id: string, name: string) => ({
      id,
      name,
      category: "appdata_local",
      path: `C:\\Users\\Alice\\AppData\\Local\\${name}`,
      sizeBytes: 1024 * 1024,
      lastModifiedDate: null,
      inactiveDays: null,
      confidence: "high",
      reason: "Aucun programme correspondant.",
    });
    mockScanOrphans.mockResolvedValueOnce({
      items: [leftover("orphan:a", "ToolA"), leftover("orphan:b", "ToolB")],
      totalBytes: 2 * 1024 * 1024,
      highConfidenceCount: 2,
      scannedAtMs: 1,
    });
    const finish: Array<() => void> = [];
    mockTrashOrphan.mockImplementation(
      () => new Promise<void>((resolve) => finish.push(resolve)),
    );

    render(<LeftoversPage />);
    await user.click(screen.getByRole("button", { name: "Analyser les résidus" }));
    await screen.findByText("ToolA");
    const trashButtons = () =>
      screen.getAllByRole<HTMLButtonElement>("button", { name: "Corbeille…" });

    await user.click(trashButtons()[0]);
    await user.dblClick(screen.getByRole("button", { name: "Confirmer (Corbeille)" }));
    expect(mockTrashOrphan).toHaveBeenCalledTimes(1);

    // La seconde ligne reste utilisable et ne déverrouille pas la première.
    await user.click(trashButtons()[1]);
    await user.click(screen.getByRole("button", { name: "Confirmer (Corbeille)" }));
    expect(mockTrashOrphan.mock.calls).toEqual([["orphan:a"], ["orphan:b"]]);
    expect(trashButtons().map((button) => button.disabled)).toEqual([true, true]);

    finish[1]();
    await vi.waitFor(() => expect(screen.queryByText("ToolB")).toBeNull());
    expect(trashButtons().map((button) => button.disabled)).toEqual([true]);
    finish[0]();
    await vi.waitFor(() => expect(screen.queryByText("ToolA")).toBeNull());
  });

  it("displays probable saves & sensitive badges, supports zip archiving and scan cancellation", async () => {
    const user = userEvent.setup();
    let resolveScan!: (val: unknown) => void;
    mockScanOrphans.mockImplementationOnce(
      () => new Promise((resolve) => { resolveScan = resolve; }),
    );
    mockCancelOrphanScan.mockResolvedValueOnce(undefined);

    render(<LeftoversPage />);
    await user.click(screen.getByRole("button", { name: "Analyser les résidus" }));

    const cancelBtn = await screen.findByRole("button", { name: "Annuler" });
    await user.click(cancelBtn);
    expect(mockCancelOrphanScan).toHaveBeenCalledTimes(1);

    resolveScan({
      items: [],
      totalBytes: 0,
      highConfidenceCount: 0,
      scannedAtMs: 1,
      cancelled: true,
    });
    expect(await screen.findByText("Analyse des résidus annulée.")).toBeTruthy();

    mockScanOrphans.mockResolvedValueOnce({
      items: [
        {
          id: "orphan:saves",
          name: "AncientRPG",
          category: "my_games",
          path: "C:\\Users\\Alice\\Documents\\My Games\\AncientRPG",
          sizeBytes: 25 * 1024 * 1024,
          lastModifiedDate: "2025-01-01",
          inactiveDays: 300,
          confidence: "medium",
          reason: "Sauvegardes probables d'un jeu désinstallé — archivez en .zip avant nettoyage.",
          probableSaves: true,
          containsSensitiveFiles: false,
        },
        {
          id: "orphan:wallet",
          name: "CryptoVault",
          category: "appdata_roaming",
          path: "C:\\Users\\Alice\\AppData\\Roaming\\CryptoVault",
          sizeBytes: 2 * 1024 * 1024,
          lastModifiedDate: "2024-01-01",
          inactiveDays: 600,
          confidence: "low",
          reason: "Contient des fichiers sensibles — vérification manuelle requise.",
          probableSaves: false,
          containsSensitiveFiles: true,
        },
      ],
      totalBytes: 27 * 1024 * 1024,
      highConfidenceCount: 0,
      scannedAtMs: 2,
      cancelled: false,
    });
    mockArchiveOrphan.mockResolvedValueOnce({
      archivePath: "C:\\Users\\Alice\\Documents\\Mokuro-Backups\\AncientRPG-123.zip",
      filesArchived: 4,
      archiveBytes: 512_000,
    });

    await user.click(screen.getByRole("button", { name: "Analyser les résidus" }));
    expect(await screen.findByText("Sauvegardes probables")).toBeTruthy();
    expect(screen.getByText("Fichiers sensibles")).toBeTruthy();

    const archiveButtons = screen.getAllByRole("button", { name: "Archiver (.zip)" });
    await user.click(archiveButtons[0]);
    expect(mockArchiveOrphan).toHaveBeenCalledWith("orphan:saves");
    expect(await screen.findByText(/Archive \.zip créée pour « AncientRPG »/i)).toBeTruthy();
  });

  it("uses macOS wording and reports unreadable folders instead of hiding them", async () => {
    const user = userEvent.setup();
    const agent = vi
      .spyOn(navigator, "userAgent", "get")
      .mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 15_2)");
    mockScanOrphans.mockResolvedValueOnce({
      items: [
        {
          id: "orphan:mac1",
          name: "org.gone.player",
          category: "mac_containers",
          path: "/Users/alice/Library/Containers/org.gone.player",
          sizeBytes: 5_000_000,
          lastModifiedDate: "2026-01-10",
          inactiveDays: 300,
          confidence: "high",
          reason: "Aucune application de ce Mac ne porte cet identifiant.",
        },
      ],
      totalBytes: 5_000_000,
      highConfidenceCount: 1,
      unreadablePaths: ["/Users/alice/Library/Containers/org.locked.app"],
      scannedAtMs: 1_796_300_000_000,
    });

    render(<LeftoversPage />);
    expect(screen.getByText("~/Library")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Analyser les résidus" }));

    expect(await screen.findByText("org.gone.player")).toBeTruthy();
    expect(screen.getByText(/1 dossier\(s\) illisible\(s\)/).textContent).toContain(
      "Accès complet au disque",
    );
    expect(screen.queryByText(/AppData/)).toBeNull();
    agent.mockRestore();
  });

  it("supports multi-select on filtered view and bulk trash with confirmation and safety warnings", async () => {
    const user = userEvent.setup();
    mockScanOrphans.mockResolvedValueOnce({
      items: [
        {
          id: "orphan:1",
          name: "OldSuite",
          category: "appdata_local",
          path: "C:\\Users\\Alice\\AppData\\Local\\OldSuite",
          sizeBytes: 10 * 1024 * 1024,
          lastModifiedDate: "2025-01-01",
          inactiveDays: 300,
          confidence: "high",
          reason: "Aucun programme correspondant.",
        },
        {
          id: "orphan:2",
          name: "OldGameSaves",
          category: "my_games",
          path: "C:\\Users\\Alice\\Documents\\My Games\\OldGameSaves",
          sizeBytes: 20 * 1024 * 1024,
          lastModifiedDate: "2025-02-01",
          inactiveDays: 250,
          confidence: "high",
          reason: "Sauvegardes probables.",
          probableSaves: true,
        },
        {
          id: "orphan:3",
          name: "SensitiveWallet",
          category: "appdata_roaming",
          path: "C:\\Users\\Alice\\AppData\\Roaming\\SensitiveWallet",
          sizeBytes: 5 * 1024 * 1024,
          lastModifiedDate: "2026-11-01",
          inactiveDays: 10,
          confidence: "low",
          reason: "Fichiers sensibles.",
          containsSensitiveFiles: true,
        },
      ],
      totalBytes: 35 * 1024 * 1024,
      highConfidenceCount: 2,
      scannedAtMs: 1_796_300_000_000,
    });
    mockTrashOrphan.mockResolvedValue(undefined);

    render(<LeftoversPage />);
    await user.click(screen.getByRole("button", { name: "Analyser les résidus" }));
    await screen.findByText("OldSuite");

    // Filtrer sur confiance élevée puis « Tout sélectionner » sur la vue filtrée
    await user.click(screen.getByRole("button", { name: "Élevée" }));
    await user.click(screen.getByRole("button", { name: "Tout sélectionner" }));

    expect(screen.getByText(/2 dossier\(s\) sélectionné\(s\)/)).toBeTruthy();
    expect(screen.getByText(/1 avec sauvegardes probables/)).toBeTruthy();

    // Tout désélectionner sur la vue filtrée vide la sélection
    await user.click(screen.getByRole("button", { name: "Tout désélectionner" }));
    expect(screen.queryByText(/dossier\(s\) sélectionné\(s\)/)).toBeNull();

    // Revenir sur « Tous » et sélectionner 2 éléments manuellement (dont le dossier sensible)
    await user.click(screen.getByRole("button", { name: "Tous" }));
    await user.click(screen.getByRole("checkbox", { name: "Sélectionner OldSuite" }));
    await user.click(screen.getByRole("checkbox", { name: "Sélectionner SensitiveWallet" }));

    expect(screen.getByText(/2 dossier\(s\) sélectionné\(s\)/)).toBeTruthy();
    expect(screen.getByText(/1 avec fichiers sensibles/)).toBeTruthy();

    // Ouvrir la confirmation groupée puis confirmer
    await user.click(screen.getByRole("button", { name: "Envoyer la sélection à la Corbeille" }));
    expect(screen.getByText(/1 dossier\(s\) contiennent des fichiers sensibles/)).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Confirmer l'envoi groupé (Corbeille)" }));

    expect(mockTrashOrphan.mock.calls).toEqual([["orphan:1"], ["orphan:3"]]);
    expect(await screen.findByText(/2 dossier\(s\) envoyé\(s\) vers la Corbeille/)).toBeTruthy();
    expect(screen.queryByText("OldSuite")).toBeNull();
    expect(screen.queryByText("SensitiveWallet")).toBeNull();
    expect(screen.getByText("OldGameSaves")).toBeTruthy();
  });
});
