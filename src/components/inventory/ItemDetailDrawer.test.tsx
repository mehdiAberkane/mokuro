import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { InstalledItem } from "../../types/inventory";
import { ItemDetailDrawer } from "./ItemDetailDrawer";
import { loadUninstallJournal } from "../../utils/uninstallJournal";

const mockOpenItemLocation = vi.fn();
const mockInspectItemUninstall = vi.fn();
const mockExecuteItemUninstall = vi.fn();
const mockGetItemFootprint = vi.fn().mockResolvedValue({
  itemId: "reg:hklm64:MockStudio",
  installBytes: 512 * 1024 * 1024,
  companionDirs: [
    {
      category: "appdata_roaming",
      label: "AppData Roaming",
      path: "C:\\Users\\Alice\\AppData\\Roaming\\MockStudio",
      sizeBytes: 24 * 1024 * 1024,
    },
  ],
  companionTotalBytes: 24 * 1024 * 1024,
  combinedTotalBytes: 536 * 1024 * 1024,
});
const mockVerifyItemSignature = vi.fn().mockResolvedValue({
  itemId: "reg:hklm64:MockStudio",
  binaryPath: "C:\\Program Files\\Mock Studio\\studio.exe",
  status: "valid",
  signer: "MockCorp Inc.",
  detail: "Signature Authenticode valide et approuvée par Windows.",
  revocationChecked: true,
  viaCatalog: false,
});

const mockCancelItemSignature = vi.fn().mockResolvedValue(undefined);
const mockMeasureItemSizeFull = vi.fn();

vi.mock("../../services/inventoryService", () => ({
  measureItemSizeFull: (...args: unknown[]) => mockMeasureItemSizeFull(...args),
  openItemLocation: (...args: unknown[]) => mockOpenItemLocation(...args),
  inspectItemUninstall: (...args: unknown[]) => mockInspectItemUninstall(...args),
  executeItemUninstall: (...args: unknown[]) => mockExecuteItemUninstall(...args),
  getItemFootprint: (...args: unknown[]) => mockGetItemFootprint(...args),
  verifyItemSignature: (...args: unknown[]) => mockVerifyItemSignature(...args),
  cancelItemSignature: (...args: unknown[]) => mockCancelItemSignature(...args),
}));

const ITEM: InstalledItem = {
  id: "reg:hklm64:MockStudio",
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
  uninstallString: "\"C:\\Program Files\\Mock Studio\\unins000.exe\" /SILENT",
  displayIcon: null,
  steamAppId: null,
};

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("ItemDetailDrawer secure quick actions", () => {
  it("opens install folder by ItemId and walks through verified uninstall confirmation", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    const onRefresh = vi.fn();
    const onUninstallStarted = vi.fn();

    mockOpenItemLocation.mockResolvedValueOnce(undefined);
    mockInspectItemUninstall.mockResolvedValueOnce({
      executable: "C:\\Program Files\\Mock Studio\\unins000.exe",
      args: ["/SILENT"],
      workingDir: "C:\\Program Files\\Mock Studio",
      method: "executable",
      isMsiexec: false,
      isSteamUri: false,
      token: "jeton-du-plan-a",
      signatureStatus: "unsigned",
      signer: null,
      warnings: ["Le désinstalleur n'est pas signé : son éditeur ne peut pas être vérifié."],
    });
    mockExecuteItemUninstall.mockResolvedValueOnce(undefined);

    render(
      <ItemDetailDrawer
        item={ITEM}
        onRefreshInventory={onRefresh}
        onUninstallStarted={onUninstallStarted}
        onClose={onClose}
      />,
    );

    await user.click(screen.getByRole("button", { name: "Ouvrir le dossier" }));
    expect(mockOpenItemLocation).toHaveBeenCalledWith("reg:hklm64:MockStudio");

    await user.click(screen.getByRole("button", { name: "Désinstaller…" }));
    expect(mockInspectItemUninstall).toHaveBeenCalledWith("reg:hklm64:MockStudio");
    expect(await screen.findByText("Confirmation de désinstallation (vérifiée)")).toBeTruthy();
    expect(screen.getByText("C:\\Program Files\\Mock Studio\\unins000.exe")).toBeTruthy();
    expect(screen.getByText("/SILENT")).toBeTruthy();
    expect(screen.getByText("Non signé")).toBeTruthy();
    expect(screen.getByText(/n'est pas signé : son éditeur/)).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Confirmer et lancer" }));
    expect(mockExecuteItemUninstall).toHaveBeenCalledWith(
      "reg:hklm64:MockStudio",
      "jeton-du-plan-a",
    );
    expect(onUninstallStarted).toHaveBeenCalledWith(ITEM);

    const refreshBtn = await screen.findByRole("button", { name: "Actualiser" });
    await user.click(refreshBtn);
    expect(onRefresh).toHaveBeenCalledTimes(1);
  });

  it("never shows an inspection answer that arrives after another item was opened", async () => {
    const user = userEvent.setup();
    let resolveInspection: (plan: unknown) => void = () => {};
    mockInspectItemUninstall.mockReturnValueOnce(
      new Promise((resolve) => {
        resolveInspection = resolve;
      }),
    );
    const other: InstalledItem = { ...ITEM, id: "reg:hklm64:Other", name: "Other App" };

    const { rerender } = render(<ItemDetailDrawer item={ITEM} onClose={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Désinstaller…" }));
    rerender(<ItemDetailDrawer item={other} onClose={vi.fn()} />);

    resolveInspection({
      executable: "C:\\Program Files\\Mock Studio\\unins000.exe",
      args: [],
      workingDir: "C:\\Program Files\\Mock Studio",
      method: "executable",
      isMsiexec: false,
      isSteamUri: false,
      token: "jeton-du-plan-b",
      signatureStatus: "valid",
      signer: "Mock Studio",
      warnings: [],
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(screen.queryByText("Confirmation de désinstallation (vérifiée)")).toBeNull();
    expect(screen.queryByRole("button", { name: "Confirmer et lancer" })).toBeNull();
    expect(mockExecuteItemUninstall).not.toHaveBeenCalled();
  });

  it("displays security rejection error returned by Rust when uninstall is blocked", async () => {
    const user = userEvent.setup();
    mockInspectItemUninstall.mockRejectedValueOnce(
      new Error("Exécution bloquée : l'interpréteur cmd.exe est interdit."),
    );

    render(<ItemDetailDrawer item={ITEM} onClose={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: "Désinstaller…" }));
    expect(
      await screen.findByText("Exécution bloquée : l'interpréteur cmd.exe est interdit."),
    ).toBeTruthy();
  });

  it("offers a full measurement for a partial size and reports the result by ItemId", async () => {
    const user = userEvent.setup();
    const onItemSizeUpdated = vi.fn();
    const partialItem: InstalledItem = {
      ...ITEM,
      sizeBytes: 40 * 1024 * 1024 * 1024,
      sizeSource: "disk_partial",
    };
    const update = {
      id: ITEM.id,
      sizeBytes: 55 * 1024 * 1024 * 1024,
      sizeSource: "disk_exact" as const,
    };
    mockMeasureItemSizeFull.mockResolvedValueOnce(update);

    render(
      <ItemDetailDrawer
        item={partialItem}
        onItemSizeUpdated={onItemSizeUpdated}
        onClose={() => undefined}
      />,
    );

    expect(screen.getByText("≥ 40,0 Go")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Mesurer en entier" }));

    expect(mockMeasureItemSizeFull).toHaveBeenCalledWith(ITEM.id);
    expect(onItemSizeUpdated).toHaveBeenCalledWith(update);
  });

  it("does not offer a full measurement when the size is exact", () => {
    render(<ItemDetailDrawer item={ITEM} onClose={() => undefined} />);
    expect(screen.queryByRole("button", { name: "Mesurer en entier" })).toBeNull();
  });

  it("says when revocation was not checked and verifies online only on request", async () => {
    const user = userEvent.setup();
    const base = {
      itemId: ITEM.id,
      binaryPath: "C:\\Windows\\System32\\studio.exe",
      status: "valid",
      signer: "Microsoft Windows",
      detail: "Signature Authenticode de ce fichier valide et approuvée par Windows.",
      viaCatalog: true,
    };
    mockVerifyItemSignature.mockResolvedValueOnce({ ...base, revocationChecked: false });
    render(<ItemDetailDrawer item={ITEM} scanId={77} onClose={vi.fn()} />);

    expect(await screen.findByText("Signé, révocation non vérifiée")).toBeTruthy();
    expect(screen.getByText("Signé par un catalogue de Windows.")).toBeTruthy();
    expect(screen.getByText(/porte sur ce fichier seulement/)).toBeTruthy();
    expect(mockVerifyItemSignature).toHaveBeenCalledWith(ITEM.id);

    mockVerifyItemSignature.mockResolvedValueOnce({ ...base, revocationChecked: true });
    await user.click(screen.getByRole("button", { name: "Vérifier en ligne" }));
    expect(mockVerifyItemSignature).toHaveBeenLastCalledWith(ITEM.id, true);
    expect(await screen.findByText("Signé & vérifié")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Vérifier en ligne" })).toBeNull();
  });

  it("reuses footprint and signature for the same scan and reloads them after a new one", () => {
    const open = (scanId: number) => {
      render(<ItemDetailDrawer item={ITEM} scanId={scanId} onClose={() => undefined} />);
      cleanup();
    };

    open(1);
    open(1);
    expect(mockGetItemFootprint).toHaveBeenCalledTimes(1);
    expect(mockVerifyItemSignature).toHaveBeenCalledTimes(1);

    open(2);
    expect(mockGetItemFootprint).toHaveBeenCalledTimes(2);
    expect(mockVerifyItemSignature).toHaveBeenCalledTimes(2);
  });

  it("supports Microsoft Store AppX uninstall confirmation and explains when uninstall is unavailable", async () => {
    const user = userEvent.setup();
    const storeItem: InstalledItem = {
      ...ITEM,
      id: "msstore:nousresearchinc.hermesagent",
      name: "Hermes Agent",
      source: "ms_store",
      uninstallString:
        "appx:NousResearchInc.HermesAgent_2026.8340.2061.0_x64__sznbd6dv1j3v4",
    };

    mockInspectItemUninstall.mockResolvedValueOnce({
      executable: "Windows.Management.Deployment.PackageManager",
      args: ["NousResearchInc.HermesAgent_2026.8340.2061.0_x64__sznbd6dv1j3v4"],
      workingDir: "C:\\Windows\\System32",
      method: "appx",
      isMsiexec: false,
      isSteamUri: false,
      token: "jeton-appx-1",
      signatureStatus: null,
      signer: null,
      warnings: [],
    });
    mockExecuteItemUninstall.mockResolvedValueOnce(undefined);

    const { rerender } = render(<ItemDetailDrawer item={storeItem} onClose={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: "Désinstaller…" }));
    expect(await screen.findByText("Microsoft Store (Windows PackageManager)")).toBeTruthy();
    expect(
      screen.getByText("NousResearchInc.HermesAgent_2026.8340.2061.0_x64__sznbd6dv1j3v4"),
    ).toBeTruthy();
    expect(screen.getByText("Windows AppX (API native Microsoft)")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Confirmer et lancer" }));
    expect(mockExecuteItemUninstall).toHaveBeenCalledWith(
      "msstore:nousresearchinc.hermesagent",
      "jeton-appx-1",
    );
    expect(
      await screen.findByText(
        "Application Microsoft Store désinstallée. La liste s'actualise automatiquement.",
      ),
    ).toBeTruthy();

    // Élément sans désinstalleur pris en charge : indication explicite affichée
    const protectedStoreItem: InstalledItem = {
      ...storeItem,
      id: "msstore:microsoft.windowsstore",
      name: "Microsoft Store",
      uninstallString: null,
    };
    rerender(<ItemDetailDrawer item={protectedStoreItem} onClose={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Désinstaller…" })).toBeNull();
    expect(screen.getByText(/protégée par Windows/i)).toBeTruthy();
  });

  it("confirms a macOS app removal as a restorable move to the Trash", async () => {
    const user = userEvent.setup();
    const macItem: InstalledItem = {
      ...ITEM,
      id: "mac:io.nebula.editor",
      name: "Nebula Editor",
      source: "mac_app",
      installLocation: "/Applications/Nebula Editor.app",
      uninstallString: "trash:/Applications/Nebula Editor.app",
    };
    mockInspectItemUninstall.mockResolvedValueOnce({
      executable: "NSFileManager.trashItem",
      args: ["/Applications/Nebula Editor.app"],
      workingDir: "/",
      method: "trash",
      isMsiexec: false,
      isSteamUri: false,
      token: "jeton-mac-1",
      signatureStatus: null,
      signer: null,
      warnings: [],
    });
    mockExecuteItemUninstall.mockResolvedValueOnce(undefined);

    render(<ItemDetailDrawer item={macItem} onClose={vi.fn()} />);
    expect(screen.queryByText("Commande de désinstallation")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Désinstaller…" }));
    expect(await screen.findByText(/Mise à la Corbeille/)).toBeTruthy();
    expect(screen.queryByText(/Windows Installer/)).toBeNull();

    await user.click(screen.getByRole("button", { name: "Mettre à la Corbeille" }));
    expect(mockExecuteItemUninstall).toHaveBeenCalledWith("mac:io.nebula.editor", "jeton-mac-1");
    expect(await screen.findByText(/Application mise à la Corbeille/)).toBeTruthy();
  });

  it("shows macOS agents with their state and what cannot be read without an administrator", () => {
    const userAgent = vi
      .spyOn(window.navigator, "userAgent", "get")
      .mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 15_2)");
    const macItem: InstalledItem = {
      ...ITEM,
      id: "mac:io.nebula.editor",
      source: "mac_app",
      installLocation: "/Applications/Nebula Editor.app",
      startupImpact: "none",
      startupEntries: [
        {
          name: "io.nebula.updater",
          source: "launch_daemon",
          command: "/Library/PrivilegedHelperTools/io.nebula.updater",
          enabled: true,
          onDemand: true,
          shared: true,
        },
      ],
    };

    const { rerender } = render(<ItemDetailDrawer item={macItem} onClose={vi.fn()} />);
    expect(screen.getByText("io.nebula.updater")).toBeTruthy();
    expect(screen.getByText("Démon système")).toBeTruthy();
    expect(screen.getByText("À la demande")).toBeTruthy();
    expect(screen.getByText("Commun à l'éditeur")).toBeTruthy();
    expect(screen.getByText("Pas à l'ouverture de session")).toBeTruthy();

    rerender(<ItemDetailDrawer item={{ ...macItem, startupEntries: [] }} onClose={vi.fn()} />);
    expect(screen.getByText(/Aucun agent de démarrage trouvé/)).toBeTruthy();
    expect(screen.getByText(/mot de passe administrateur/)).toBeTruthy();
    userAgent.mockRestore();
  });

  it("shows who signed a macOS app and cancels a check that is still running", async () => {
    const userAgent = vi
      .spyOn(window.navigator, "userAgent", "get")
      .mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 15_2)");
    const user = userEvent.setup();
    const macItem: InstalledItem = {
      ...ITEM,
      id: "mac:io.nebula.editor",
      source: "mac_app",
      installLocation: "/Applications/Nebula Editor.app",
    };
    const result = {
      itemId: macItem.id,
      binaryPath: "/Applications/Nebula Editor.app",
      status: "valid",
      signer: "Nebula Inc.",
      detail: "Application intacte.",
      revocationChecked: false,
      viaCatalog: false,
      mac: { distribution: "developer_id", teamId: "ABCDE12345", notarized: false },
    };
    mockVerifyItemSignature.mockResolvedValueOnce(result);
    const { rerender } = render(<ItemDetailDrawer item={macItem} onClose={vi.fn()} />);
    expect(await screen.findByText("Developer ID, non notarisée")).toBeTruthy();
    expect(screen.getByText("ABCDE12345")).toBeTruthy();
    expect(screen.queryByText(/pas sur tout le programme/)).toBeNull();

    mockVerifyItemSignature.mockResolvedValueOnce({
      ...result,
      mac: { ...result.mac, notarized: true },
    });
    await user.click(screen.getByRole("button", { name: "Demander à Apple" }));
    expect(await screen.findByText("Developer ID, notarisée")).toBeTruthy();
    expect(mockVerifyItemSignature).toHaveBeenLastCalledWith(macItem.id, true);

    mockVerifyItemSignature.mockReturnValueOnce(new Promise(() => {}));
    rerender(<ItemDetailDrawer item={{ ...macItem, id: "mac:io.lent" }} onClose={vi.fn()} />);
    expect(mockCancelItemSignature).not.toHaveBeenCalled();
    rerender(<ItemDetailDrawer item={null} onClose={vi.fn()} />);
    expect(mockCancelItemSignature).toHaveBeenCalledExactlyOnceWith("mac:io.lent");
    userAgent.mockRestore();
  });

  it("calls onUninstallStarted before executeItemUninstall and onUninstallCompleted for direct AppX removal (MOK-88)", async () => {
    const user = userEvent.setup();
    const order: string[] = [];
    const storeItem: InstalledItem = {
      ...ITEM,
      id: "msstore:acme.app",
      name: "Acme Store App",
      source: "ms_store",
      uninstallString: "appx:Acme.App_1.0.0.0_x64__abc",
    };

    mockInspectItemUninstall.mockResolvedValueOnce({
      method: "appx",
      executable: "Windows.Management.Deployment.PackageManager",
      args: ["Acme.App_1.0.0.0_x64__abc"],
      workingDir: "",
      isMsiexec: false,
      isSteamUri: false,
      token: "tok-appx",
      signatureStatus: null,
      signer: null,
      warnings: [],
    });
    mockExecuteItemUninstall.mockImplementationOnce(async () => {
      order.push("execute");
    });

    render(
      <ItemDetailDrawer
        item={storeItem}
        onClose={vi.fn()}
        onUninstallStarted={() => order.push("started")}
        onUninstallCompleted={() => order.push("completed")}
        onUninstallFailed={() => order.push("failed")}
      />,
    );

    await user.click(screen.getByRole("button", { name: "Désinstaller…" }));
    await user.click(
      await screen.findByRole("button", { name: /Désinstaller l'application|Confirmer/i }),
    );

    expect(order).toEqual(["started", "execute", "completed"]);
    const entries = loadUninstallJournal();
    expect(entries.length).toBeGreaterThanOrEqual(1);
    expect(entries[0].origin).toBe("single");
    expect(entries[0].itemId).toBe(storeItem.id);
    expect(entries[0].status).toBe("done");
  });
});
