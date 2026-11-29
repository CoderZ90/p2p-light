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
use transfer::{TransferSnapshot, Transfers};
use uuid::Uuid;

#[derive(Default)]
struct Outgoing(tokio::sync::Mutex<()>);

#[tauri::command]
async fn discovery_snapshot(state: tauri::State<'_, Shared>) -> Result<Snapshot, String> {
    Ok(state.lock().await.snapshot())
}

#[tauri::command]
fn transfer_snapshot(state: tauri::State<'_, Transfers>) -> TransferSnapshot {
    state.snapshot()
}

#[tauri::command]
async fn send_file(
    window: tauri::WebviewWindow,
    discovery: tauri::State<'_, Shared>,
    outgoing: tauri::State<'_, Outgoing>,
    peer_id: Uuid,
    code: String,
) -> Result<bool, String> {
    let _sender = outgoing
        .0
        .try_lock()
        .map_err(|_| "An outgoing transfer is already in progress.")?;
    let dialog = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Choose a file to send");
    let Some(file) = dialog.pick_file().await else {
        return Ok(false);
    };
    let (sender, destination) = discovery
        .lock()
        .await
        .transfer_destination(peer_id)
        .ok_or("This device is offline or does not support file transfers.")?;
    transfer::send(destination, &code, sender, file.path().to_owned()).await?;
    Ok(true)
}

#[tauri::command]
async fn decide_transfer(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Transfers>,
    offer_id: Uuid,
    accept: bool,
) -> Result<(), String> {
    if !accept {
        return state.decide(offer_id, None);
    }
    let offer = state
        .pending(offer_id)
        .ok_or("This transfer request has already expired.")?;
    let dialog = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Save incoming file")
        .set_file_name(&offer.filename);
    if let Some(file) = dialog.save_file().await {
        state.decide(offer_id, Some(file.path().to_owned()))?;
    }
    Ok(())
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
                });
            let service = app.state::<Transfers>().inner().clone();
            tauri::async_runtime::spawn(async move {
                if let Ok(local) = &mut device {
                    match service.listen().await {
                        Ok(port) => local.transfer_port = Some(port),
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
            send_file,
            decide_transfer
        ])
        .run(tauri::generate_context!())
        .expect("AirMesh desktop runtime failed");
}
