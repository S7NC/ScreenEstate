use crate::{
    AppState, Approval, Listing, PictureAttachment, Profile, ScanPhase, ScanProgress, Settings,
    Store,
};
use std::sync::{Arc, Mutex};
use tauri::{Emitter, EventTarget, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use zeroize::Zeroizing;

struct Backend(Arc<Mutex<Store>>);
async fn work<T: Send + 'static>(
    backend: State<'_, Backend>,
    task: impl FnOnce(&mut Store) -> crate::Result<T> + Send + 'static,
) -> Result<T, String> {
    let store = Arc::clone(&backend.0);
    tauri::async_runtime::spawn_blocking(move || {
        let mut store = store
            .lock()
            .map_err(|_| "Client lock unavailable; restart the application".to_owned())?;
        task(&mut store).map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "Client task could not finish".to_owned())?
}
#[tauri::command]
async fn client_state(backend: State<'_, Backend>) -> Result<AppState, String> {
    work(backend, |s| s.client_state()).await
}
#[tauri::command]
async fn check_for_updates() -> Result<crate::UpdateCheck, String> {
    tauri::async_runtime::spawn_blocking(|| crate::updates::check().map_err(|e| e.to_string()))
        .await
        .map_err(|_| crate::updates::ERROR.to_owned())?
}
#[tauri::command]
async fn create_identity(backend: State<'_, Backend>) -> Result<AppState, String> {
    work(backend, Store::create_identity).await
}
#[tauri::command]
async fn login_identity(
    secret: String,
    passphrase: String,
    backend: State<'_, Backend>,
) -> Result<AppState, String> {
    let secret = Zeroizing::new(secret);
    let passphrase = Zeroizing::new(passphrase);
    work(backend, move |s| s.login_identity(&secret, &passphrase)).await
}
#[tauri::command]
async fn unlock_identity(backend: State<'_, Backend>) -> Result<AppState, String> {
    work(backend, Store::unlock_identity).await
}
#[tauri::command]
async fn export_key(app: tauri::AppHandle, backend: State<'_, Backend>) -> Result<bool, String> {
    // The WebView never chooses a filesystem path and never receives key material.
    let (send, receive) = std::sync::mpsc::channel();
    app.dialog()
        .file()
        .set_title("Export private key - keep this file private")
        .add_filter("Private key text file", &["txt"])
        .set_file_name("screen-estate-key.txt")
        .save_file(move |path| {
            let _ = send.send(path);
        });
    work(backend, move |store| {
        let Some(path) = receive
            .recv()
            .map_err(|_| crate::fail("Save dialog closed unexpectedly"))?
        else {
            return Ok(false);
        };
        let path = path
            .into_path()
            .map_err(|_| crate::fail("Choose a local file for the key export"))?;
        store.export_to(&path)
    })
    .await
}
#[tauri::command]
async fn select_profile_picture(
    app: tauri::AppHandle,
    backend: State<'_, Backend>,
) -> Result<Option<PictureAttachment>, String> {
    let store = Arc::clone(&backend.0);
    tauri::async_runtime::spawn_blocking(move || {
        Store::select_profile_picture_shared(&store, || {
            let (send, receive) = std::sync::mpsc::channel();
            app.dialog()
                .file()
                .set_title("Choose a public profile picture")
                .add_filter("Images (PNG, JPEG, WebP)", &["png", "jpg", "jpeg", "webp"])
                .pick_file(move |path| {
                    let _ = send.send(path);
                });
            receive
                .recv()
                .map_err(|_| crate::fail("Image dialog closed unexpectedly"))?
                .map(|path| {
                    path.into_path()
                        .map_err(|_| crate::fail("Choose a local image file"))
                })
                .transpose()
        })
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "Image selection task could not finish".to_owned())?
}
#[tauri::command]
async fn save_profile(
    profile: Profile,
    accept_terms: bool,
    picture_attachment: Option<String>,
    backend: State<'_, Backend>,
) -> Result<AppState, String> {
    work(backend, move |s| {
        s.save_profile_with_picture(profile, accept_terms, picture_attachment)
    })
    .await
}
#[tauri::command]
async fn prepare_nip05(
    identifier: String,
    backend: State<'_, Backend>,
) -> Result<crate::Nip05Document, String> {
    work(backend, move |s| s.prepare_nip05(&identifier)).await
}
#[tauri::command]
async fn export_nip05(
    identifier: String,
    app: tauri::AppHandle,
    backend: State<'_, Backend>,
) -> Result<bool, String> {
    let store = Arc::clone(&backend.0);
    tauri::async_runtime::spawn_blocking(move || {
        Store::export_nip05_shared(&store, &identifier, || {
            let (send, receive) = std::sync::mpsc::channel();
            app.dialog()
                .file()
                .set_title("Export public NIP-05 document")
                .add_filter("Public NIP-05 JSON", &["json"])
                .set_file_name("nostr.json")
                .save_file(move |path| {
                    let _ = send.send(path);
                });
            receive
                .recv()
                .map_err(|_| crate::fail("Save dialog closed unexpectedly"))?
                .map(|path| {
                    path.into_path().map_err(|_| {
                        crate::fail("Choose a local file for the public NIP-05 export")
                    })
                })
                .transpose()
        })
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "Client task could not finish".to_owned())?
}
#[tauri::command]
async fn check_nip05(identifier: String, backend: State<'_, Backend>) -> Result<AppState, String> {
    let store = Arc::clone(&backend.0);
    tauri::async_runtime::spawn_blocking(move || {
        Store::check_nip05_shared(&store, &identifier, crate::nip05::fetch)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "Client task could not finish".to_owned())?
}
#[tauri::command]
async fn skip_nip05(backend: State<'_, Backend>) -> Result<AppState, String> {
    work(backend, Store::skip_nip05).await
}
#[tauri::command]
async fn publish_nip05(
    identifier: String,
    backend: State<'_, Backend>,
) -> Result<AppState, String> {
    work(backend, move |s| s.publish_nip05(&identifier)).await
}
#[tauri::command]
async fn save_settings(
    settings: Settings,
    backend: State<'_, Backend>,
) -> Result<AppState, String> {
    work(backend, move |s| s.save_settings(settings)).await
}
#[tauri::command]
async fn scan_website(
    url: String,
    scan_id: String,
    window: WebviewWindow,
    backend: State<'_, Backend>,
) -> Result<AppState, String> {
    validate_scan_id(&scan_id)?;
    let latest = Arc::new(Mutex::new(ScanProgress {
        scan_id: scan_id.clone(),
        ..ScanProgress::default()
    }));
    let snapshot = Arc::clone(&latest);
    let caller = window.clone();
    let result = work(backend, move |store| {
        store.scan_website_with_progress(&url, |mut progress| {
            progress.scan_id = scan_id.clone();
            if let Ok(mut snapshot) = snapshot.lock() {
                *snapshot = progress.clone();
            }
            // A closed/unsubscribed WebView must never abort the scan.
            let _ = caller.emit_to(
                EventTarget::webview_window(caller.label()),
                "scan-progress",
                &progress,
            );
        })
    })
    .await;
    if result.is_err() {
        let mut progress = latest.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if progress.phase != ScanPhase::Failed {
            progress.failed(&mut |progress| {
                let _ = window.emit_to(
                    EventTarget::webview_window(window.label()),
                    "scan-progress",
                    &progress,
                );
            });
        }
    }
    result
}

fn validate_scan_id(value: &str) -> Result<(), String> {
    if value.len() != 36
        || uuid::Uuid::try_parse(value).map_or(true, |id| {
            !id.hyphenated().to_string().eq_ignore_ascii_case(value)
        })
    {
        return Err("A valid scan UUID is required".into());
    }
    Ok(())
}

#[tauri::command]
async fn load_listings(backend: State<'_, Backend>) -> Result<AppState, String> {
    work(backend, Store::load_listings).await
}
#[tauri::command]
async fn load_previews(ids: Vec<String>, backend: State<'_, Backend>) -> Result<AppState, String> {
    let store = Arc::clone(&backend.0);
    tauri::async_runtime::spawn_blocking(move || {
        Store::load_previews_shared(&store, ids, crate::net::Network::for_url)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "Client task could not finish".to_owned())?
}
#[tauri::command]
async fn edit_listing(listing: Listing, backend: State<'_, Backend>) -> Result<AppState, String> {
    work(backend, move |s| s.edit_listing(listing)).await
}
#[tauri::command]
async fn discard_changes(
    change_ids: Vec<String>,
    backend: State<'_, Backend>,
) -> Result<AppState, String> {
    work(backend, move |s| s.discard_changes(change_ids)).await
}
#[tauri::command]
async fn publish_changes(
    approvals: Vec<Approval>,
    backend: State<'_, Backend>,
) -> Result<AppState, String> {
    work(backend, move |s| s.publish_changes(approvals)).await
}
#[tauri::command]
async fn cancel_profile_upload(
    id: String,
    backend: State<'_, Backend>,
) -> Result<AppState, String> {
    work(backend, move |s| s.cancel_profile_upload(id)).await
}
#[tauri::command]
async fn retry_deliveries(
    ids: Vec<String>,
    backend: State<'_, Backend>,
) -> Result<AppState, String> {
    work(backend, move |s| s.retry_deliveries(ids)).await
}
#[tauri::command]
async fn logout(backend: State<'_, Backend>) -> Result<AppState, String> {
    work(backend, Store::logout).await
}

#[tauri::command]
async fn open_external(url: String, app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let url = crate::net::https_url(&url).map_err(|e| e.to_string())?;
        crate::net::resolve_public(
            url.host_str().ok_or("Missing public hostname")?,
            std::time::Instant::now() + std::time::Duration::from_secs(5),
        )
        .map_err(|e| e.to_string())?;
        app.opener()
            .open_url(url.to_string(), None::<&str>)
            .map_err(|_| "Cannot open the default browser".to_owned())
    })
    .await
    .map_err(|_| "External link task could not finish".to_owned())?
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .setup(|app| {
            let directory = app.path().app_data_dir()?;
            let store = Store::open(directory)?;
            app.manage(Backend(Arc::new(Mutex::new(store))));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            client_state,
            check_for_updates,
            create_identity,
            login_identity,
            unlock_identity,
            export_key,
            select_profile_picture,
            save_profile,
            prepare_nip05,
            export_nip05,
            check_nip05,
            skip_nip05,
            publish_nip05,
            save_settings,
            scan_website,
            load_listings,
            load_previews,
            edit_listing,
            discard_changes,
            publish_changes,
            cancel_profile_upload,
            retry_deliveries,
            logout,
            open_external
        ])
        .run(tauri::generate_context!())
        .expect("Screen Estate desktop runtime failed");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_tokens_require_hyphenated_uuids_without_echoing_invalid_input() {
        for valid in [
            "550e8400-e29b-41d4-a716-446655440000",
            "550E8400-E29B-41D4-A716-446655440000",
        ] {
            assert!(validate_scan_id(valid).is_ok());
        }
        for invalid in [
            "",
            "nsec1PRIVATE",
            "550e8400e29b41d4a716446655440000",
            "{550e8400-e29b-41d4-a716-446655440000}",
            "urn:uuid:550e8400-e29b-41d4-a716-446655440000",
            "550e8400-e29b-41d4-a716-44665544000z",
        ] {
            assert_eq!(
                validate_scan_id(invalid).unwrap_err(),
                "A valid scan UUID is required"
            );
        }
    }
}
