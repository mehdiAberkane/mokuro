import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { InstalledItem, UninstallFinishedEvent, UninstallPlan } from "../types/inventory";
import { useUninstallQueue } from "../hooks/useUninstallQueue";
import { UninstallQueuePage } from "./UninstallQueuePage";

let uninstallListener: ((event: UninstallFinishedEvent) => void) | null = null;

const mocks = vi.hoisted(() => ({
  inspectItemUninstall: vi.fn<(id: string) => Promise<UninstallPlan>>(),
  executeItemUninstall: vi.fn<(id: string, token: string) => Promise<void>>(),
}));

vi.mock("../services/inventoryService", () => ({
  inspectItemUninstall: mocks.inspectItemUninstall,
  executeItemUninstall: mocks.executeItemUninstall,
  listenUninstallFinished: vi.fn(async (cb: (event: UninstallFinishedEvent) => void) => {
    uninstallListener = cb;
    return () => {
      uninstallListener = null;
    };
  }),
}));

const ITEM_A: InstalledItem = {
  id: "reg:alpha",
  name: "Alpha Tool",
  kind: "program",
  source: "registry_hklm_64",
  publisher: "Alpha Corp",
  version: "1.0.0",
  installLocation: "C:\\Program Files\\Alpha",
  drive: "C:",
  sizeBytes: 200_000_000,
  sizeSource: "disk_exact",
  installDate: "2026-01-10",
  lastUsedAt: null,
  uninstallString: '"C:\\Program Files\\Alpha\\unins000.exe"',
  displayIcon: null,
  iconCachePath: null,
  steamAppId: null,
};

const ITEM_B: InstalledItem = {
  ...ITEM_A,
  id: "reg:beta",
  name: "Beta Studio",
  sizeBytes: 500_000_000,
  uninstallString: '"C:\\Users\\Alice\\AppData\\Local\\Beta\\uninstall.exe"',
};

function makePlan(id: string, executable: string, warnings: string[] = []): UninstallPlan {
  return {
    executable,
    args: [],
    workingDir: "C:\\Program Files",
    method: "executable",
    isMsiexec: false,
    isSteamUri: false,
    token: `token-${id}`,
    signatureStatus: "valid",
    signer: "Alpha Corp",
    warnings,
  };
}

function Harness({
  onOpenLeftovers,
  onQueueCompleted,
  privacyMode = false,
}: {
  onOpenLeftovers: () => void;
  onQueueCompleted: (n: number) => void;
  privacyMode?: boolean;
}) {
  const queue = useUninstallQueue({ onQueueCompleted });
  return (
    <div>
      <button type="button" onClick={() => void queue.prepareBatch([ITEM_A, ITEM_B])}>
        Préparer lot
      </button>
      <UninstallQueuePage
        queue={queue}
        privacyMode={privacyMode}
        isScanning={false}
        onRefreshInventory={vi.fn()}
        onOpenLeftovers={onOpenLeftovers}
      />
    </div>
  );
}

describe("UninstallQueuePage", () => {
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    window.localStorage.clear();
    uninstallListener = null;
    mocks.inspectItemUninstall.mockReset();
    mocks.executeItemUninstall.mockReset();
  });

  it("inspecte les plans avant lancement, exécute un par un, journalise et propose les résidus", async () => {
    mocks.inspectItemUninstall.mockImplementation(async (id) =>
      id === ITEM_A.id
        ? makePlan(id, "C:\\Program Files\\Alpha\\unins000.exe")
        : makePlan(id, "C:\\Users\\Alice\\AppData\\Local\\Beta\\uninstall.exe"),
    );

    mocks.executeItemUninstall.mockImplementation(async (id) => {
      queueMicrotask(() => {
        uninstallListener?.({ itemId: id, itemName: id, exitCode: 0 });
      });
    });

    const onOpenLeftovers = vi.fn();
    const onQueueCompleted = vi.fn();
    render(
      <Harness
        onOpenLeftovers={onOpenLeftovers}
        onQueueCompleted={onQueueCompleted}
        privacyMode
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Préparer lot" }));

    // Les deux commandes doivent être affichées avant tout lancement, et anonymisées en mode confidentialité.
    await waitFor(() => {
      expect(screen.getByText('"C:\\Program Files\\Alpha\\unins000.exe"')).toBeTruthy();
      expect(screen.getByText("%LOCALAPPDATA%\\Beta\\uninstall.exe")).toBeTruthy();
    });
    expect(mocks.executeItemUninstall).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: /Lancer la file \(2/i }));

    await waitFor(() => {
      expect(mocks.executeItemUninstall).toHaveBeenCalledTimes(2);
    });
    expect(mocks.executeItemUninstall).toHaveBeenNthCalledWith(1, ITEM_A.id, "token-reg:alpha");
    expect(mocks.executeItemUninstall).toHaveBeenNthCalledWith(2, ITEM_B.id, "token-reg:beta");

    await waitFor(() => {
      expect(onQueueCompleted).toHaveBeenCalledWith(2);
      expect(screen.getByText(/File terminée : 2 retiré\(s\)/i)).toBeTruthy();
    });

    expect(screen.getAllByText("Terminé").length).toBeGreaterThanOrEqual(2);

    fireEvent.click(screen.getByRole("button", { name: /Traiter les résidus/i }));
    expect(onOpenLeftovers).toHaveBeenCalledTimes(1);
  });

  it("permet d'arrêter la file en cours et marque les éléments restants comme annulés", async () => {
    mocks.inspectItemUninstall.mockImplementation(async (id) => makePlan(id, "C:\\unins.exe"));
    mocks.executeItemUninstall.mockResolvedValue(undefined);

    render(<Harness onOpenLeftovers={vi.fn()} onQueueCompleted={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Préparer lot" }));

    await waitFor(() => {
      const btn = screen.getByRole("button", { name: /Lancer la file \(2/i }) as HTMLButtonElement;
      expect(btn.disabled).toBe(false);
    });

    fireEvent.click(screen.getByRole("button", { name: /Lancer la file \(2/i }));

    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Arrêter la file/i })).toBeTruthy();
    });

    fireEvent.click(screen.getByRole("button", { name: /Arrêter la file/i }));
    fireEvent.click(screen.getByRole("button", { name: /Terminé \/ Suivant/i }));

    await waitFor(() => {
      expect(screen.getByText(/1 retiré\(s\), 1 annulé\(s\)/i)).toBeTruthy();
    });
    expect(mocks.executeItemUninstall).toHaveBeenCalledTimes(1);
  });
});
