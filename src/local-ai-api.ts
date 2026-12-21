import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
export { available } from "./api";

/** Matches local_ai.rs, including its omitted error field when there is no error. */
export interface AiStatus {
  enabled: boolean;
  runtimeAvailable: boolean;
  modelReady: boolean;
  downloading: boolean;
  downloadedBytes: number;
  totalBytes: number;
  modelName: string;
  error?: string | null;
}

export const status = () => invoke<AiStatus>("local_ai_status");
export const setEnabled = (enabled: boolean) =>
  invoke<AiStatus>("set_local_ai_enabled", { enabled });
export const download = () => invoke<AiStatus>("download_local_ai");
export const cancelDownload = () => invoke<AiStatus>("cancel_local_ai_download");
export const remove = () => invoke<AiStatus>("remove_local_ai");
export const onProgress = (handler: (status: AiStatus) => void) =>
  getCurrentWebviewWindow().listen<AiStatus>("local-ai-progress", (event) =>
    handler(event.payload),
  );
