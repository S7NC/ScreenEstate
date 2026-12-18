import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import type {
  AppState,
  Listing,
  Profile,
  ScanProgress,
  Settings,
} from "./types";

export const available = () => isTauri();
export const state = () => invoke<AppState>("client_state");
export const createIdentity = () => invoke<AppState>("create_identity");
export const login = (secret: string, passphrase: string) =>
  invoke<AppState>("login_identity", { secret, passphrase });
export const unlock = () => invoke<AppState>("unlock_identity");
export const exportKey = () => invoke<boolean>("export_key");
export const saveProfile = (profile: Profile, acceptTerms: boolean) =>
  invoke<AppState>("save_profile", { profile, acceptTerms });
export const saveSettings = (settings: Settings) =>
  invoke<AppState>("save_settings", { settings });
export const scan = (url: string, scanId: string) =>
  invoke<AppState>("scan_website", { url, scanId });
export const onScanProgress = (handler: (progress: ScanProgress) => void) =>
  getCurrentWebviewWindow().listen<ScanProgress>("scan-progress", (event) =>
    handler(event.payload),
  );
export const load = () => invoke<AppState>("load_listings");
export const edit = (listing: Listing) =>
  invoke<AppState>("edit_listing", { listing });
export const discard = (changeIds: string[]) =>
  invoke<AppState>("discard_changes", { changeIds });
export const publish = (approvals: { id: string; revision: string }[]) =>
  invoke<AppState>("publish_changes", { approvals });
export const retry = (ids: string[]) =>
  invoke<AppState>("retry_deliveries", { ids });
export const logout = () => invoke<AppState>("logout");
export const openExternal = (url: string) =>
  invoke<void>("open_external", { url });
