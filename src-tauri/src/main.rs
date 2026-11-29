#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod discovery;
mod identity;
mod transfer;
mod updates;
use discovery::{
    protocol::{valid_name, Device},
    Shared, Snapshot,
};
use tauri::Manager;
use transfer::{
    Draft, HistorySnapshot, PairedDevice, Preview, SendResult, TransferSnapshot, Transfers,
    TrustStatus,
};
use uuid::Uuid;

#[derive(Default)]
struct Outgoing(tokio::sync::Mutex<Option<Draft>>);

#[tauri::command]
async fn discovery_snapshot(state: tauri::State<'_, Shared>) -> Result<Snapshot, String> {
    Ok(state.lock().await.snapshot())
}

#[tauri::command]
fn transfer_snapshot(state: tauri::State<'_, Transfers>) -> TransferSnapshot {
    state.snapshot()
}

#[tauri::command]
fn share_device_code(state: tauri::State<'_, Transfers>) -> Result<String, String> {
    state.share_code()
}

#[tauri::command]
fn transfer_history(state: tauri::State<'_, Transfers>) -> HistorySnapshot {
    state.history()
}

#[tauri::command]
async fn trust_status(
    discovery: tauri::State<'_, Shared>,
    transfers: tauri::State<'_, Transfers>,
    peer_id: Uuid,
) -> Result<TrustStatus, String> {
    let (_, peer) = discovery
        .lock()
        .await
        .transfer_destination(peer_id)
        .ok_or("This device is offline or not available for transfers.")?;
    Ok(transfers.trust_status(peer.id, &peer.fingerprint))
}

#[tauri::command]
fn forget_device(state: tauri::State<'_, Transfers>, peer_id: Uuid) -> Result<(), String> {
    state.forget_device(peer_id)
}

#[tauri::command]
fn paired_devices(state: tauri::State<'_, Transfers>) -> Result<Vec<PairedDevice>, String> {
    state.paired_devices()
}

#[tauri::command]
async fn choose_file(
    window: tauri::WebviewWindow,
    discovery: tauri::State<'_, Shared>,
    outgoing: tauri::State<'_, Outgoing>,
    peer_id: Uuid,
) -> Result<Option<Preview>, String> {
    let mut slot = outgoing
        .0
        .try_lock()
        .map_err(|_| "An outgoing transfer is already in progress.")?;
    if discovery
        .lock()
        .await
        .transfer_destination(peer_id)
        .is_none()
    {
        return Err(
            "This device is offline or does not support this version of file transfers.".into(),
        );
    }
    let dialog = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Choose a file to send");
    let Some(file) = dialog.pick_file().await else {
        return Ok(None);
    };
    let draft = Draft::prepare(file.path().to_owned(), peer_id).await?;
    let preview = draft.preview.clone();
    *slot = Some(draft);
    Ok(Some(preview))
}

#[tauri::command]
async fn send_file(
    discovery: tauri::State<'_, Shared>,
    outgoing: tauri::State<'_, Outgoing>,
    transfers: tauri::State<'_, Transfers>,
    draft_id: Uuid,
    attempt_id: Uuid,
    code: Option<String>,
    remember: bool,
) -> Result<SendResult, String> {
    let mut slot = outgoing
        .0
        .try_lock()
        .map_err(|_| "An outgoing transfer is already in progress.")?;
    let draft = slot
        .as_ref()
        .filter(|draft| draft.preview.id == draft_id)
        .ok_or("Choose a file to preview first.")?;
    let (sender, destination) = discovery
        .lock()
        .await
        .transfer_destination(draft.peer_id)
        .ok_or("This device is offline or does not support this version of file transfers.")?;
    let job = transfers.begin_send(attempt_id, draft, destination.name.clone());
    let result = transfer::send(
        &destination,
        code.as_deref(),
        remember,
        &sender,
        draft,
        &job,
    )
    .await?;
    if result == SendResult::Sent {
        transfers.record_sent(
            draft.preview.filename.clone(),
            draft.preview.size,
            sender.name,
            transfers
                .trust_status(destination.id, &destination.fingerprint)
                .name
                .unwrap_or(destination.name),
        );
        *slot = None;
    }
    Ok(result)
}

#[tauri::command]
fn cancel_send(state: tauri::State<'_, Transfers>, id: Uuid) -> bool {
    state.cancel_send(id)
}

#[tauri::command]
fn cancel_receive(state: tauri::State<'_, Transfers>, id: Uuid) -> bool {
    state.cancel_receive(id)
}

#[tauri::command]
async fn decide_transfer(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Transfers>,
    offer_id: Uuid,
    accept: bool,
    remember: bool,
) -> Result<bool, String> {
    if !accept {
        state.decide(offer_id, None, false)?;
        return Ok(true);
    }
    let offer = state
        .pending(offer_id)
        .ok_or("This transfer request has already expired.")?;
    let dialog = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Save incoming file")
        .set_file_name(&offer.filename);
    if let Some(file) = dialog.save_file().await {
        state.decide(offer_id, Some(file.path().to_owned()), remember)?;
        return Ok(true);
    }
    Ok(false)
}

fn main() {
    tauri::Builder::default()
        .manage(Shared::default())
        .manage(Transfers::default())
        .manage(Outgoing::default())
        .setup(|app| {
            let state = app.state::<Shared>().inner().clone();
            let mut device = app
                .path()
                .app_data_dir()
                .map_err(|e| e.to_string())
                .and_then(|dir| {
                    identity::load(&dir)
                        .map_err(|e| format!("Cannot load identity from {} ({e}).", dir.display()))
                })
                .map(|id| Device {
                    id,
                    name: std::env::var("COMPUTERNAME")
                        .or_else(|_| std::env::var("HOSTNAME"))
                        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
                        .map(|s| s.trim().to_owned())
                        .ok()
                        .filter(|s| valid_name(s))
                        .unwrap_or_else(|| format!("Device-{}", &id.to_string()[..8])),
                    platform: std::env::consts::OS.into(),
                    transfer_port: None,
                    transfer_fingerprint: None,
                });
            let service = app.state::<Transfers>().inner().clone();
            if let Ok(dir) = app.path().app_data_dir() {
                service.load_data(&dir);
            }
            tauri::async_runtime::spawn(async move {
                if let Ok(local) = &mut device {
                    match service.listen(local.name.clone()).await {
                        Ok((port, fingerprint)) => {
                            local.transfer_port = Some(port);
                            local.transfer_fingerprint = Some(fingerprint);
                        }
                        Err(error) => {
                            service.fail(format!("Could not start file transfers: {error}"));
                        }
                    }
                }
                discovery::run(state, device).await;
            });
            if app.config().plugins.0.contains_key("airmeshUpdates") {
                app.handle()
                    .plugin(tauri_plugin_updater::Builder::new().build())?;
                updates::start(app.handle());
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            discovery_snapshot,
            transfer_snapshot,
            share_device_code,
            transfer_history,
            trust_status,
            forget_device,
            paired_devices,
            choose_file,
            send_file,
            cancel_send,
            cancel_receive,
            decide_transfer
        ])
        .run(tauri::generate_context!())
        .expect("AirMesh desktop runtime failed");
}
