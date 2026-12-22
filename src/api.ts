import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import type {
  AppState,
  Listing,
  Profile,
  ScanProgress,
  Settings,
  PictureAttachment,
  Nip05Document,
  UpdateCheck,
  PublishProgress,
  PublishResponse,
  IdentityReveal,
} from "./types";

export const available = () => isTauri();
export const checkForUpdates = () => invoke<UpdateCheck>("check_for_updates");
export const state = () => invoke<AppState>("client_state");
export const createIdentity = () => invoke<AppState>("create_identity");
export const abandonPendingIdentity = () => invoke<AppState>("abandon_pending_identity");
export const revealIdentity = (publicKey: string) =>
  invoke<IdentityReveal>("reveal_identity", { publicKey });
export const login = (secret: string, passphrase: string) =>
  invoke<AppState>("login_identity", { secret, passphrase });
export const unlock = () => invoke<AppState>("unlock_identity");
export const exportKey = () => invoke<boolean>("export_key");
export const saveProfile = (profile: Profile, acceptTerms: boolean, pictureAttachment: string | null = null) =>
  invoke<AppState>("save_profile", { profile, acceptTerms, pictureAttachment });
export const selectProfilePicture = () =>
  invoke<PictureAttachment | null>("select_profile_picture");
export const prepareNip05 = (identifier: string) =>
  invoke<Nip05Document>("prepare_nip05", { identifier });
export const exportNip05 = (identifier: string) =>
  invoke<boolean>("export_nip05", { identifier });
export const checkNip05 = (identifier: string) =>
  invoke<AppState>("check_nip05", { identifier });
export const skipNip05 = () => invoke<AppState>("skip_nip05");
export const publishNip05 = (identifier: string) =>
  invoke<AppState>("publish_nip05", { identifier });
export const saveSettings = (settings: Settings) =>
  invoke<AppState>("save_settings", { settings });
export const scan = (url: string, scanId: string) =>
  invoke<AppState>("scan_website", { url, scanId });
export const onScanProgress = (handler: (progress: ScanProgress) => void) =>
  getCurrentWebviewWindow().listen<ScanProgress>("scan-progress", (event) =>
    handler(event.payload),
  );
export const load = () => invoke<AppState>("load_listings");
export const loadPreviews = (ids: string[]) =>
  invoke<AppState>("load_previews", { ids });
export const edit = (listing: Listing) =>
  invoke<AppState>("edit_listing", { listing });
export const discard = (changeIds: string[]) =>
  invoke<AppState>("discard_changes", { changeIds });
export const publish = (approvals: { id: string; revision: string }[], batchId: string) =>
  invoke<PublishResponse>("publish_changes", { approvals, batchId });
export const onPublishProgress = (handler: (progress: PublishProgress) => void) =>
  getCurrentWebviewWindow().listen<PublishProgress>("publish-progress", (event) =>
    handler(event.payload),
  );
export const retry = (ids: string[]) =>
  invoke<AppState>("retry_deliveries", { ids });
export const cancelProfileUpload = (id: string) =>
  invoke<AppState>("cancel_profile_upload", { id });
export const logout = () => invoke<AppState>("logout");
export const openExternal = (url: string) =>
  invoke<void>("open_external", { url });
