use crate::{
    AppState, Approval, IdentityReveal, Listing, PictureAttachment, Profile, PublishPhase,
    PublishProgress, PublishResponse, ScanPhase, ScanProgress, Settings, Store,
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};
use tauri::{Emitter, EventTarget, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use zeroize::Zeroizing;

struct Backend(Arc<Mutex<Store>>);
struct AiBackend(Arc<AiManager>);
struct AiManager {
    directory: PathBuf,
    runtime: PathBuf,
    engine: Mutex<Option<Arc<crate::local_ai::LocalAi>>>,
    session: Mutex<()>,
}
impl AiManager {
    fn get(&self) -> Result<Arc<crate::local_ai::LocalAi>, String> {
        let mut engine = self
            .engine
            .lock()
            .map_err(|_| "Local AI lock unavailable")?;
        if let Some(engine) = engine.as_ref() {
            return Ok(Arc::clone(engine));
        }
        let ready = Arc::new(crate::local_ai::LocalAi::new(
            &self.directory,
            &self.runtime,
        )?);
        *engine = Some(Arc::clone(&ready));
        Ok(ready)
    }
    fn cancel(&self) {
        if let Ok(engine) = self.engine.lock() {
            if let Some(engine) = engine.as_ref() {
                engine.cancel();
            }
        }
    }

    fn scan_session(&self) -> Result<(MutexGuard<'_, ()>, Option<AiSession>), String> {
        // Reject before Store begins a scan or advances its generation. Never let
        // an overlapping request silently run without AI or close another child.
        let admission = self.session.try_lock().map_err(|_| {
            "A website scan is already running. Wait for it to finish before starting another scan.".to_owned()
        })?;
        let engine = self.get()?;
        let status = engine.status();
        let session = if status.enabled
            && status.model_ready
            && status.runtime_available
            && !status.downloading
        {
            engine.begin_session()?;
            Some(AiSession(engine))
        } else {
            None
        };
        Ok((admission, session))
    }
}
struct AiSession(Arc<crate::local_ai::LocalAi>);
impl Drop for AiSession {
    fn drop(&mut self) {
        self.0.finish_session();
    }
}

#[tauri::command]
async fn local_ai_status(ai: State<'_, AiBackend>) -> Result<crate::local_ai::AiStatus, String> {
    let manager = Arc::clone(&ai.0);
    tauri::async_runtime::spawn_blocking(move || Ok(manager.get()?.status()))
        .await
        .map_err(|_| "Local AI status task could not finish".to_owned())?
}
#[tauri::command]
async fn set_local_ai_enabled(
    enabled: bool,
    ai: State<'_, AiBackend>,
) -> Result<crate::local_ai::AiStatus, String> {
    let manager = Arc::clone(&ai.0);
    tauri::async_runtime::spawn_blocking(move || manager.get()?.set_enabled(enabled))
        .await
        .map_err(|_| "Local AI settings task could not finish".to_owned())?
}
#[tauri::command]
async fn download_local_ai(
    window: WebviewWindow,
    ai: State<'_, AiBackend>,
) -> Result<crate::local_ai::AiStatus, String> {
    let manager = Arc::clone(&ai.0);
    tauri::async_runtime::spawn_blocking(move || {
        manager.get()?.download(|status| {
            let _ = window.emit_to(
                EventTarget::webview_window(window.label()),
                "local-ai-progress",
                &status,
            );
        })
    })
    .await
    .map_err(|_| "Local AI download task could not finish".to_owned())?
}
#[tauri::command]
async fn cancel_local_ai_download(
    ai: State<'_, AiBackend>,
) -> Result<crate::local_ai::AiStatus, String> {
    let manager = Arc::clone(&ai.0);
    tauri::async_runtime::spawn_blocking(move || {
        let engine = manager.get()?;
        engine.cancel();
        Ok(engine.status())
    })
    .await
    .map_err(|_| "Local AI cancellation task could not finish".to_owned())?
}
#[tauri::command]
async fn remove_local_ai(ai: State<'_, AiBackend>) -> Result<crate::local_ai::AiStatus, String> {
    let manager = Arc::clone(&ai.0);
    tauri::async_runtime::spawn_blocking(move || manager.get()?.remove())
        .await
        .map_err(|_| "Local AI removal task could not finish".to_owned())?
}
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
async fn abandon_pending_identity(backend: State<'_, Backend>) -> Result<AppState, String> {
    work(backend, Store::abandon_pending_identity).await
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
async fn reveal_identity(
    public_key: String,
    window: WebviewWindow,
    backend: State<'_, Backend>,
) -> Result<IdentityReveal, String> {
    check_reveal_window(&window)?;
    work(backend, move |store| {
        check_reveal_window(&window).map_err(crate::fail)?;
        let reveal = store.reveal_identity(&public_key)?;
        check_reveal_window(&window).map_err(crate::fail)?;
        Ok(reveal)
    })
    .await
}

fn trusted_identity_origin(url: &url::Url) -> bool {
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    match (url.scheme(), url.host_str(), url.port()) {
        ("tauri", Some("localhost"), None) | ("http" | "https", Some("tauri.localhost"), None) => {
            true
        }
        #[cfg(dev)]
        ("http", Some("localhost"), Some(1420)) => true,
        _ => false,
    }
}

fn check_reveal_window(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main"
        || !window.url().is_ok_and(|url| trusted_identity_origin(&url))
        || !window.is_focused().unwrap_or(false)
    {
        return Err("Private identity details require the focused local main window".into());
    }
    Ok(())
}

#[tauri::command]
async fn export_key(app: tauri::AppHandle, backend: State<'_, Backend>) -> Result<bool, String> {
    let store = Arc::clone(&backend.0);
    tauri::async_runtime::spawn_blocking(move || {
        Store::export_key_shared(&store, || {
            // The WebView never chooses a filesystem path or receives backup contents.
            let (send, receive) = std::sync::mpsc::channel();
            app.dialog()
                .file()
                .set_title("Export private key - keep this file private")
                .add_filter("Private key text file", &["txt"])
                .set_file_name("screen-estate-key.txt")
                .save_file(move |path| {
                    let _ = send.send(path);
                });
            receive
                .recv()
                .map_err(|_| crate::fail("Save dialog closed unexpectedly"))?
                .map(|path| {
                    path.into_path()
                        .map_err(|_| crate::fail("Choose a local file for the key export"))
                })
                .transpose()
        })
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "Private backup task could not finish".to_owned())?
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
    ai: State<'_, AiBackend>,
) -> Result<AppState, String> {
    validate_scan_id(&scan_id)?;
    let latest = Arc::new(Mutex::new(ScanProgress {
        scan_id: scan_id.clone(),
        ..ScanProgress::default()
    }));
    let snapshot = Arc::clone(&latest);
    let caller = window.clone();
    let store = Arc::clone(&backend.0);
    let manager = Arc::clone(&ai.0);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let (_admission, session) = manager.scan_session()?;
        Store::scan_website_shared(
            &store,
            &url,
            |mut progress| {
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
            },
            |scan, progress, callback| {
                if let Some(session) = &session {
                    crate::interpret::assist(scan, progress, callback, |prompt, schema| {
                        session.0.infer(prompt, schema).map_err(crate::fail)
                    })?;
                }
                Ok(())
            },
        )
        .map_err(|error| error.to_string())
    })
    .await
    .map_err(|_| "Website scan task could not finish".to_owned())
    .and_then(|result| result);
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
    batch_id: String,
    window: WebviewWindow,
    backend: State<'_, Backend>,
) -> Result<PublishResponse, String> {
    validate_batch_id(&batch_id)?;
    let mut initial = PublishProgress::new(&approvals);
    initial.batch_id = batch_id.clone();
    let latest = Arc::new(Mutex::new(initial));
    let snapshot = Arc::clone(&latest);
    let caller = window.clone();
    match work(backend, move |store| {
        let mut response = store.publish_changes_with_progress(approvals, |mut progress| {
            progress.batch_id = batch_id.clone();
            *snapshot.lock().unwrap_or_else(|e| e.into_inner()) = progress.clone();
            // Event delivery is best effort; the command response is authoritative.
            let _ = caller.emit_to(
                EventTarget::webview_window(caller.label()),
                "publish-progress",
                &progress,
            );
        });
        response.summary.batch_id = batch_id;
        Ok(response)
    })
    .await
    {
        Ok(response) => Ok(response),
        Err(message) => {
            let mut summary = latest.lock().unwrap_or_else(|e| e.into_inner()).clone();
            summary.current_title = None;
            summary.emit(PublishPhase::Failed, &message, &mut |progress| {
                let _ = window.emit_to(
                    EventTarget::webview_window(window.label()),
                    "publish-progress",
                    &progress,
                );
            });
            Ok(PublishResponse {
                state: None,
                summary,
            })
        }
    }
}

fn validate_batch_id(value: &str) -> Result<(), String> {
    validate_scan_id(value).map_err(|_| "A valid batch UUID is required".into())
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
            let store = Store::open(&directory)?;
            app.manage(Backend(Arc::new(Mutex::new(store))));
            app.manage(AiBackend(Arc::new(AiManager {
                directory,
                runtime: app.path().resource_dir()?.join("local-ai"),
                engine: Mutex::new(None),
                session: Mutex::new(()),
            })));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            client_state,
            check_for_updates,
            local_ai_status,
            set_local_ai_enabled,
            download_local_ai,
            cancel_local_ai_download,
            remove_local_ai,
            create_identity,
            abandon_pending_identity,
            login_identity,
            unlock_identity,
            reveal_identity,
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
        .build(tauri::generate_context!())
        .expect("Screen Estate desktop runtime failed")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                app.state::<AiBackend>().0.cancel();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_reveal_origin_allowlist_is_local_and_exact() {
        for trusted in [
            "tauri://localhost/index.html",
            "http://tauri.localhost/",
            "https://tauri.localhost/",
        ] {
            assert!(trusted_identity_origin(&url::Url::parse(trusted).unwrap()));
        }
        for untrusted in [
            "https://example.com/",
            "https://tauri.localhost.example.com/",
            "https://tauri.localhost:1420/",
            "tauri://other/",
            "file:///index.html",
            "http://127.0.0.1:1420/",
            "http://localhost:1421/",
            "https://localhost:1420/",
            "http://username:password@tauri.localhost/",
            "http://username@localhost:1420/",
        ] {
            assert!(!trusted_identity_origin(
                &url::Url::parse(untrusted).unwrap()
            ));
        }
        assert_eq!(
            trusted_identity_origin(&url::Url::parse("http://localhost:1420/").unwrap()),
            cfg!(dev)
        );
    }

    #[test]
    fn scan_admission_rejects_overlap_before_engine_initialization() {
        let directory = tempfile::tempdir().unwrap();
        let manager = AiManager {
            directory: directory.path().join("unused-data"),
            runtime: directory.path().join("missing-runtime"),
            engine: Mutex::new(None),
            session: Mutex::new(()),
        };
        let admission = manager.session.lock().unwrap();
        let error = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    manager
                        .scan_session()
                        .err()
                        .expect("overlapping scan must be rejected")
                })
                .join()
                .unwrap()
        });
        assert!(error.contains("already running") && error.contains("Wait"));
        assert!(manager.engine.lock().unwrap().is_none());
        assert!(!manager.directory.exists());
        assert!(manager.session.try_lock().is_err());
        drop(admission);
        assert!(manager.scan_session().is_ok());
    }

    #[test]
    fn disabled_or_unready_ai_does_not_create_a_teardown_guard() {
        let directory = tempfile::tempdir().unwrap();
        let manager = AiManager {
            directory: directory.path().to_path_buf(),
            runtime: directory.path().join("missing-runtime"),
            engine: Mutex::new(None),
            session: Mutex::new(()),
        };
        let engine = manager.get().unwrap();
        for enabled in [false, true] {
            engine.set_enabled(enabled).unwrap();
            let (admission, session) = manager.scan_session().unwrap();
            assert!(session.is_none());
            assert!(manager
                .scan_session()
                .err()
                .unwrap()
                .contains("already running"));
            drop(session);
            drop(admission);
            assert_eq!(engine.status().enabled, enabled);
            assert!(engine.status().error.is_none());
        }
    }

    /// Exercise the actual desktop scan admission/guard with scratch model storage.
    #[test]
    #[ignore = "requires LOCAL_AI_SMOKE_DATA and LOCAL_AI_SMOKE_RUNTIME with verified model/runtime"]
    fn real_ai_scan_admission_smoke() {
        let manager = AiManager {
            directory: std::env::var_os("LOCAL_AI_SMOKE_DATA")
                .expect("scratch data directory")
                .into(),
            runtime: std::env::var_os("LOCAL_AI_SMOKE_RUNTIME")
                .expect("prepared runtime directory")
                .into(),
            engine: Mutex::new(None),
            session: Mutex::new(()),
        };
        let engine = manager.get().unwrap();
        engine.set_enabled(true).unwrap();
        let (admission, session) = manager.scan_session().unwrap();
        let session = session.expect("enabled, verified model must get an inference guard");
        let schema = serde_json::json!({"type":"object", "properties":{"bedrooms":{"type":"integer"}}, "required":["bedrooms"], "additionalProperties":false});
        assert_eq!(
            session
                .0
                .infer("Public listing: 6 bedrooms. Extract bedrooms.", &schema)
                .unwrap(),
            serde_json::json!({"bedrooms":6})
        );
        assert!(manager
            .scan_session()
            .err()
            .unwrap()
            .contains("already running"));
        assert_eq!(
            session
                .0
                .infer("Public listing: 7 bedrooms. Extract bedrooms.", &schema)
                .unwrap(),
            serde_json::json!({"bedrooms":7})
        );
        engine.cancel();
        assert!(session
            .0
            .infer("Public listing: 6 bedrooms. Extract bedrooms.", &schema)
            .unwrap_err()
            .contains("cancelled"));
        drop(session);
        drop(admission);
        let (_admission, next) = manager.scan_session().unwrap();
        assert_eq!(
            next.as_ref()
                .unwrap()
                .0
                .infer("Public listing: 6 bedrooms. Extract bedrooms.", &schema)
                .unwrap(),
            serde_json::json!({"bedrooms":6})
        );
        drop(next);
        engine.set_enabled(false).unwrap();
    }

    #[test]
    fn scan_tokens_require_hyphenated_uuids_without_echoing_invalid_input() {
        for valid in [
            "550e8400-e29b-41d4-a716-446655440000",
            "550E8400-E29B-41D4-A716-446655440000",
        ] {
            assert!(validate_scan_id(valid).is_ok());
            assert!(validate_batch_id(valid).is_ok());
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
            assert_eq!(
                validate_batch_id(invalid).unwrap_err(),
                "A valid batch UUID is required"
            );
        }
    }
}
