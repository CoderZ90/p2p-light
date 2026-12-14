use crate::{stage_files, Outgoing, Preview, Shared, Transfers};
use serde::Deserialize;
use serde_json::json;
use std::{path::PathBuf, sync::Arc};
use tauri::{
    plugin::{Builder, PluginHandle, TauriPlugin},
    AppHandle, Manager, Wry,
};
use uuid::Uuid;

pub fn init() -> TauriPlugin<Wry> {
    Builder::new("airmesh-files")
        .setup(|app, api| {
            app.manage(api.register_android_plugin("local.airmesh.desktop", "AirMeshFiles")?);
            Ok(())
        })
        .build()
}

pub(crate) fn watch_incoming_offers(app: AppHandle, transfers: &Transfers) {
    let mut offers = transfers.watch_incoming_offers();
    tauri::async_runtime::spawn(async move {
        while offers.changed().await.is_ok() {
            let id = offers.borrow_and_update().map(|id| id.to_string());
            let call = app.state::<PluginHandle<Wry>>();
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                call.run_mobile_plugin_async::<serde_json::Value>(
                    "updateIncomingNotification",
                    json!({ "offerId": id.unwrap_or_default() }),
                ),
            )
            .await;
        }
    });
}

#[derive(Deserialize)]
struct QrPhoto {
    jpeg: Option<String>,
}

#[tauri::command]
pub async fn capture_qr_photo(app: AppHandle) -> Result<Option<String>, String> {
    app.state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<QrPhoto>("captureQrPhoto", json!({}))
        .await
        .map(|photo| photo.jpeg)
        .map_err(|error| error.to_string())
}

#[derive(Deserialize)]
struct BackgroundReceiving {
    enabled: bool,
}

#[tauri::command]
pub async fn background_receiving_status(app: AppHandle) -> Result<bool, String> {
    app.state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<BackgroundReceiving>("backgroundReceivingStatus", json!({}))
        .await
        .map(|status| status.enabled)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_background_receiving(app: AppHandle, enabled: bool) -> Result<bool, String> {
    app.state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<BackgroundReceiving>(
            "setBackgroundReceiving",
            json!({ "enabled": enabled }),
        )
        .await
        .map(|status| status.enabled)
        .map_err(|error| error.to_string())
}

#[derive(Deserialize)]
struct AvailableUpdate {
    version: Option<String>,
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<Option<String>, String> {
    app.state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<AvailableUpdate>("checkUpdate", json!({}))
        .await
        .map(|result| result.version)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    transfers: tauri::State<'_, Transfers>,
    version: String,
) -> Result<(), String> {
    let plugin = app.state::<PluginHandle<Wry>>();
    if transfers.is_busy() {
        return Err("Finish the current transfer before updating.".into());
    }
    plugin
        .run_mobile_plugin_async::<serde_json::Value>(
            "prepareUpdate",
            json!({ "version": version }),
        )
        .await
        .map_err(|error| error.to_string())?;
    if transfers.is_busy() {
        return Err("A transfer started. Finish it before updating.".into());
    }
    plugin
        .run_mobile_plugin_async::<serde_json::Value>("launchUpdate", json!({}))
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[derive(Deserialize)]
struct Selection {
    names: Vec<String>,
    share_token: Option<String>,
}

#[derive(Deserialize)]
struct SharedCount {
    count: usize,
}

#[tauri::command]
pub async fn shared_file_count(app: AppHandle) -> Result<usize, String> {
    app.state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<SharedCount>("sharedCount", json!({}))
        .await
        .map(|result| result.count)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn choose_file(
    app: AppHandle,
    discovery: tauri::State<'_, Shared>,
    outgoing: tauri::State<'_, Outgoing>,
    peer_id: Uuid,
    draft_id: Option<Uuid>,
    shared: Option<bool>,
) -> Result<Option<Vec<Preview>>, String> {
    let cache = app
        .path()
        .app_cache_dir()
        .map_err(|error| error.to_string())?;
    tokio::fs::create_dir_all(&cache)
        .await
        .map_err(|error| error.to_string())?;
    let selection = Arc::new(
        tempfile::Builder::new()
            .prefix("airmesh-picker-")
            .tempdir_in(cache)
            .map_err(|error| error.to_string())?,
    );
    let plugin = app.state::<PluginHandle<Wry>>();
    let selected: Selection = plugin
        .run_mobile_plugin_async(
            if shared == Some(true) {
                "takeShared"
            } else {
                "choose"
            },
            json!({ "folder": selection.path(), "limit": crate::transfer::MAX_FILES }),
        )
        .await
        .map_err(|error| error.to_string())?;
    if selected.names.is_empty() {
        return Ok(None);
    }
    let paths = selected
        .names
        .iter()
        .map(|name| selection.path().join(name))
        .collect();
    let queued = stage_files(&discovery, &outgoing, peer_id, draft_id, paths, selection).await?;
    if let Some(token) = selected.share_token {
        // The draft is already usable even if the activity was recreated before acknowledgment.
        let _ = plugin
            .run_mobile_plugin_async::<serde_json::Value>(
                "acknowledgeShared",
                json!({ "token": token }),
            )
            .await;
    }
    Ok(Some(queued))
}

#[tauri::command]
pub async fn decide_transfer(
    app: AppHandle,
    state: tauri::State<'_, Transfers>,
    offer_id: Uuid,
    accept: bool,
    remember: bool,
    skip_identical: Option<bool>,
) -> Result<bool, String> {
    if !accept {
        state.decide(offer_id, None, false)?;
        return Ok(true);
    }
    let offer = state
        .pending(offer_id)
        .ok_or("This transfer request has already expired.")?;
    let received = received_dir(&app)?;
    let mut folder = received.join(offer_id.to_string());
    tokio::fs::create_dir_all(&folder)
        .await
        .map_err(|error| error.to_string())?;
    if offer.files.len() == 1 {
        folder.push(&offer.filename);
    }
    state.decide_with_duplicate_root(
        offer_id,
        Some(folder),
        remember,
        false,
        skip_identical.unwrap_or(false),
        Some(&received),
    )?;
    Ok(true)
}

fn received_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|dir| dir.join("received"))
        .map_err(|error| error.to_string())
}

#[derive(Deserialize, serde::Serialize)]
pub(crate) struct BatchExport {
    saved: usize,
    failed: usize,
}

#[tauri::command]
pub async fn export_received_batch(
    app: AppHandle,
    state: tauri::State<'_, Transfers>,
    batch_id: Uuid,
) -> Result<BatchExport, String> {
    let root = received_dir(&app)?;
    let files = state
        .received_batch(batch_id)
        .into_iter()
        .map(|path| path.filter(|path| path.starts_with(&root)))
        .collect::<Vec<_>>();
    if !files.iter().any(Option::is_some) {
        return Err("This received batch is no longer available.".into());
    }
    app.state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async("exportBatch", json!({ "files": files }))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn open_received_file(
    app: AppHandle,
    state: tauri::State<'_, Transfers>,
    history_id: Uuid,
) -> Result<(), String> {
    let path = crate::received_file::viewable_file(&state, history_id).await?;
    if !path.starts_with(received_dir(&app)?) {
        return Err("The received file is no longer available.".into());
    }
    app.state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<serde_json::Value>("openReceived", json!({ "path": path }))
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn open_saved_folder(
    app: AppHandle,
    state: tauri::State<'_, Transfers>,
    history_id: Uuid,
) -> Result<(), String> {
    let path = state.saved_file(history_id)?;
    if !path.starts_with(received_dir(&app)?)
        || !tokio::fs::metadata(&path)
            .await
            .is_ok_and(|meta| meta.is_file())
    {
        return Err("The received file is no longer available.".into());
    }
    app.state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<serde_json::Value>("export", json!({ "path": path }))
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}
