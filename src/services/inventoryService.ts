import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AppInfo,
  IconUpdateBatch,
  InventorySnapshot,
  MokuroSettings,
  SizeUpdateBatch,
  UninstallPlan,
} from "../types/inventory";

export async function fetchAppInfo(): Promise<AppInfo> {
  return invoke<AppInfo>("get_app_info");
}

export async function getSettings(): Promise<MokuroSettings> {
  return invoke<MokuroSettings>("get_settings");
}

export async function addPortableDir(path: string): Promise<MokuroSettings> {
  return invoke<MokuroSettings>("add_portable_dir", { path });
}

export async function removePortableDir(path: string): Promise<MokuroSettings> {
  return invoke<MokuroSettings>("remove_portable_dir", { path });
}

export async function setPrivacyMode(enabled: boolean): Promise<MokuroSettings> {
  return invoke<MokuroSettings>("set_privacy_mode", { enabled });
}

export async function exportAnonymizedInventory(): Promise<string> {
  return invoke<string>("export_anonymized_inventory");
}

export async function openItemLocation(itemId: string): Promise<void> {
  return invoke<void>("open_item_location", { itemId });
}

export async function inspectItemUninstall(itemId: string): Promise<UninstallPlan> {
  return invoke<UninstallPlan>("inspect_item_uninstall", { itemId });
}

export async function executeItemUninstall(itemId: string): Promise<void> {
  return invoke<void>("execute_item_uninstall", { itemId });
}

export async function getCachedInventory(): Promise<InventorySnapshot | null> {
  return invoke<InventorySnapshot | null>("get_cached_inventory");
}

export async function scanInstalledPrograms(): Promise<InventorySnapshot> {
  return invoke<InventorySnapshot>("scan_installed_programs");
}

export async function listenSizeUpdates(
  handler: (batch: SizeUpdateBatch) => void,
): Promise<UnlistenFn> {
  return listen<SizeUpdateBatch>("inventory:sizes-updated", (event) => {
    handler(event.payload);
  });
}

export async function listenIconUpdates(
  handler: (batch: IconUpdateBatch) => void,
): Promise<UnlistenFn> {
  return listen<IconUpdateBatch>("inventory:icons-updated", (event) => {
    handler(event.payload);
  });
}
