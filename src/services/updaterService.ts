import { relaunch } from "@tauri-apps/plugin-process";
import { check, type DownloadEvent, type Update } from "@tauri-apps/plugin-updater";

export interface UpdateMetadata {
  version: string;
  currentVersion: string;
  date?: string;
  body?: string;
}

export type UpdateStatus =
  | "idle"
  | "checking"
  | "available"
  | "up-to-date"
  | "downloading"
  | "installing"
  | "error";

export interface UpdateState {
  status: UpdateStatus;
  availableUpdate: UpdateMetadata | null;
  downloadedBytes: number;
  totalBytes: number | null;
  progressPercent: number | null;
  error: string | null;
  bannerDismissed: boolean;
}

export const INITIAL_UPDATE_STATE: UpdateState = {
  status: "idle",
  availableUpdate: null,
  downloadedBytes: 0,
  totalBytes: null,
  progressPercent: null,
  error: null,
  bannerDismissed: false,
};

export type PendingUpdateHandle = Update;

export async function checkForAppUpdate(): Promise<PendingUpdateHandle | null> {
  return check();
}

export async function downloadAndInstallAppUpdate(
  handle: PendingUpdateHandle,
  onEvent: (event: DownloadEvent) => void,
): Promise<void> {
  await handle.downloadAndInstall(onEvent);
}

export async function relaunchApp(): Promise<void> {
  await relaunch();
}
