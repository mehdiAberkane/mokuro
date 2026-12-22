import { invoke } from "@tauri-apps/api/core";
import type { FullDiskAccess } from "../types/inventory";

export async function getFullDiskAccess(): Promise<FullDiskAccess> {
  return invoke<FullDiskAccess>("get_full_disk_access");
}

/** Ouvre la page de Réglages Système : seul l'utilisateur peut accorder ce droit. */
export async function openFullDiskAccessSettings(): Promise<void> {
  return invoke<void>("open_full_disk_access_settings");
}
