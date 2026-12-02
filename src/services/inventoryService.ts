import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { AppInfo, InventorySnapshot, SizeUpdateBatch } from "../types/inventory";

export async function fetchAppInfo(): Promise<AppInfo> {
  return invoke<AppInfo>("get_app_info");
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
