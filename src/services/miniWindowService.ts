import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/** Chiffres du dernier scan terminé : ni nom ni chemin (`mini_window.rs`). */
export interface MiniScan {
  scannedAtMs: number;
  programCount: number;
  gameCount: number;
  totalBytes: number;
  updatesAvailable: number | null;
}

export interface MiniSummary {
  scan: MiniScan | null;
  disk: { totalBytes: number; freeBytes: number; alert?: boolean } | null;
}

export async function toggleMiniWindow(): Promise<boolean> {
  return invoke<boolean>("toggle_mini_window");
}

export async function isMiniWindowOpen(): Promise<boolean> {
  return invoke<boolean>("is_mini_window_open");
}

export async function listenMiniWindow(handler: (open: boolean) => void): Promise<UnlistenFn> {
  return listen<boolean>("mini-window-changed", (event) => handler(event.payload));
}

export async function getMiniSummary(): Promise<MiniSummary> {
  return invoke<MiniSummary>("get_mini_summary");
}

export async function listenMiniSummary(handler: () => void): Promise<UnlistenFn> {
  return listen("mini-summary-changed", () => handler());
}

export async function showMainWindow(): Promise<void> {
  return invoke<void>("show_main_window");
}
