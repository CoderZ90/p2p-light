use crate::transfer::Transfers;
use std::time::Duration;
use tauri::{AppHandle, State};
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::sync::Mutex;

// Only the Rust updater owns the update metadata. The UI supplies a version, never a URL.
#[derive(Default)]
pub struct PendingUpdate(Mutex<Option<Update>>);

#[tauri::command]
pub async fn check_update(
    app: AppHandle,
    window: tauri::WebviewWindow,
    pending: State<'_, PendingUpdate>,
) -> Result<Option<String>, String> {
    if !app.config().plugins.0.contains_key("updater") {
        return Ok(None);
    }
    // The close handler destroys the window on an empty feed, timeout, or error.
    window.hide().map_err(|e| e.to_string())?;
    let mut pending = pending.0.lock().await;
    *pending = None;
    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(120))
        .restart_after_install(false)
        .build()
        .map_err(|e| e.to_string())?;
    let Some(update) = tokio::time::timeout(Duration::from_secs(3), updater.check())
        .await
        .map_err(|_| "Update check timed out")?
        .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    let version = update.version.clone();
    *pending = Some(update);
    window.show().map_err(|e| e.to_string())?;
    let _ = window.set_focus();
    Ok(Some(version))
}

#[tauri::command]
pub async fn install_update(
    version: String,
    pending: State<'_, PendingUpdate>,
    transfers: State<'_, Transfers>,
) -> Result<(), String> {
    let pending = pending.0.lock().await;
    let update = pending
        .as_ref()
        .filter(|update| update.version == version)
        .ok_or("The update is no longer ready. Reopen Airpeer to check again.")?;
    if transfers.is_busy() {
        return Err("Finish the current transfer before closing Airpeer.".into());
    }
    let bytes = update
        .download(|_, _| {}, || {})
        .await
        .map_err(|e| e.to_string())?;
    if transfers.is_busy() {
        return Err("A transfer started. Finish it before updating.".into());
    }
    update.install(bytes).map_err(|e| e.to_string())
}
