import { invoke } from "@tauri-apps/api/core";
import type { AppInfo, InventorySnapshot } from "../types/inventory";

export async function fetchAppInfo(): Promise<AppInfo> {
  return invoke<AppInfo>("get_app_info");
}

export async function scanInstalledPrograms(): Promise<InventorySnapshot> {
  return invoke<InventorySnapshot>("scan_installed_programs");
}
