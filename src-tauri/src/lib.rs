#[cfg(target_os = "android")]
mod android;
mod discovery;
#[cfg(windows)]
mod explorer;
mod identity;
mod net;
#[cfg(any(desktop, target_os = "android"))]
mod received_file;
#[cfg(desktop)]
mod receive_folder;
mod transfer;
#[cfg(desktop)]
mod updates;
use discovery::{
    protocol::{valid_name, Device},
    Shared, Snapshot,
};
use std::path::PathBuf;
#[cfg(desktop)]
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
#[cfg(desktop)]
use tauri::Emitter;
use tauri::Manager;
use transfer::{
    Draft, HistorySnapshot, PairedDevice, Preview, SendResult, TransferSnapshot, Transfers,
    TrustStatus,
};
use uuid::Uuid;

#[derive(Default)]
struct Outgoing(tokio::sync::Mutex<Vec<Draft>>);

#[cfg(desktop)]
struct NativeDrop {
    id: Uuid,
    paths: Vec<PathBuf>,
    at: Instant,
}

#[cfg(desktop)]
#[derive(Default)]
struct Dropped(Mutex<Option<NativeDrop>>);

#[tauri::command]
async fn discovery_snapshot(state: tauri::State<'_, Shared>) -> Result<Snapshot, String> {
    Ok(state.lock().await.snapshot())
}

#[tauri::command]
async fn transfer_snapshot(state: tauri::State<'_, Transfers>) -> Result<TransferSnapshot, String> {
    let service = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.snapshot())
        .await
        .map_err(|_| "Could not read transfer status.".into())
}

#[tauri::command]
async fn share_device_code(state: tauri::State<'_, Transfers>) -> Result<String, String> {
    state.share_code()
}

#[tauri::command]
async fn transfer_history(state: tauri::State<'_, Transfers>) -> Result<HistorySnapshot, String> {
    let service = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.history())
        .await
        .map_err(|_| "Could not read transfer history.".into())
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
async fn forget_device(state: tauri::State<'_, Transfers>, peer_id: Uuid) -> Result<(), String> {
    state.forget_device(peer_id)
}

#[tauri::command]
async fn paired_devices(state: tauri::State<'_, Transfers>) -> Result<Vec<PairedDevice>, String> {
    state.paired_devices()
}

async fn stage_files(
    discovery: &Shared,
    outgoing: &Outgoing,
    peer_id: Uuid,
    draft_id: Option<Uuid>,
    paths: Vec<PathBuf>,
    #[cfg(target_os = "android")] staging: std::sync::Arc<tempfile::TempDir>,
) -> Result<Vec<Preview>, String> {
    let (_, peer) = discovery
        .lock()
        .await
        .transfer_destination(peer_id)
        .ok_or("This device is offline or unavailable for transfers.")?;
    let mut queue = outgoing
        .0
        .try_lock()
        .map_err(|_| "A transfer is in progress.")?;
    let append = queue
        .first()
        .is_some_and(|draft| Some(draft.preview.id) == draft_id && draft.peer_id == peer_id);
    let count = paths.len() + if append { queue.len() } else { 0 };
    if count > transfer::MAX_FILES {
        return Err(format!(
            "Choose up to {} files at a time.",
            transfer::MAX_FILES
        ));
    }
    if count > 1 && !peer.supports_batch {
        return Err("Update the receiving device to send multiple files at once.".into());
    }
    let mut staged: Vec<Draft> = Vec::new();
    for path in paths {
        let draft = Draft::prepare(path, peer_id).await?;
        #[cfg(target_os = "android")]
        let draft = draft.with_staging(staging.clone());
        if staged
            .iter()
            .chain(queue.iter().filter(|_| append))
            .any(|other| {
                other.preview.filename.to_lowercase() == draft.preview.filename.to_lowercase()
            })
        {
            return Err("Choose files with distinct names.".into());
        }
        staged.push(draft);
    }
    if !append {
        queue.clear();
    }
    queue.extend(staged);
    Ok(queue.iter().map(|draft| draft.preview.clone()).collect())
}

#[cfg(desktop)]
#[tauri::command]
async fn choose_file(
    window: tauri::WebviewWindow,
    discovery: tauri::State<'_, Shared>,
    outgoing: tauri::State<'_, Outgoing>,
    peer_id: Uuid,
    draft_id: Option<Uuid>,
) -> Result<Option<Vec<Preview>>, String> {
    let Some(files) = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Choose files to send")
        .pick_files()
        .await
    else {
        return Ok(None);
    };
    stage_files(
        &discovery,
        &outgoing,
        peer_id,
        draft_id,
        files.iter().map(|file| file.path().to_owned()).collect(),
    )
    .await
    .map(Some)
}

#[cfg(desktop)]
#[derive(serde::Serialize)]
struct ResendDraft {
    id: Uuid,
    name: String,
    transfer_batch: bool,
    files: Vec<Preview>,
    missing: usize,
}

#[cfg(desktop)]
#[tauri::command]
async fn stage_history_send(
    discovery: tauri::State<'_, Shared>,
    outgoing: tauri::State<'_, Outgoing>,
    transfers: tauri::State<'_, Transfers>,
    history_id: Uuid,
    batch: bool,
) -> Result<ResendDraft, String> {
    let (id, fingerprint, paths) = transfers.resend_sources(history_id, batch)
        .ok_or("The original files are unavailable in history.")?;
    let (_, peer) = discovery.lock().await.transfer_destination(id)
        .ok_or("The original receiving device is offline. Open Airpeer there and try again.")?;
    if fingerprint != peer.fingerprint {
        return Err("The receiver’s identity changed. Select the device again from Nearby devices.".into());
    }
    let mut available = Vec::with_capacity(paths.len());
    let mut missing = 0;
    for path in paths {
        if tokio::fs::metadata(&path).await.is_ok_and(|item| item.is_file()) {
            available.push(path);
        } else {
            missing += 1;
        }
    }
    if available.is_empty() {
        return Err("The original files were moved, deleted, or are unavailable.".into());
    }
    let files = stage_files(&discovery, &outgoing, id, None, available).await?;
    Ok(ResendDraft { id, name: peer.name, transfer_batch: peer.supports_batch, files, missing })
}

#[cfg(desktop)]
#[tauri::command]
async fn stage_dropped_files(
    discovery: tauri::State<'_, Shared>,
    outgoing: tauri::State<'_, Outgoing>,
    dropped: tauri::State<'_, Dropped>,
    peer_id: Uuid,
    draft_id: Option<Uuid>,
    drop_id: Uuid,
) -> Result<Vec<Preview>, String> {
    let paths = {
        let mut slot = dropped.0.lock().unwrap();
        if !slot
            .as_ref()
            .is_some_and(|drop| drop.id == drop_id && drop.at.elapsed() < Duration::from_secs(30))
        {
            return Err("This drop has expired. Drop the files again.".into());
        }
        slot.take().unwrap().paths
    };
    stage_files(&discovery, &outgoing, peer_id, draft_id, paths).await
}

#[tauri::command]
fn discard_draft(outgoing: tauri::State<'_, Outgoing>, draft_id: Uuid) {
    if let Ok(mut queue) = outgoing.0.try_lock() {
        if queue
            .first()
            .is_some_and(|draft| draft.preview.id == draft_id)
        {
            queue.clear();
        }
    }
}

#[tauri::command]
fn remove_draft_file(
    outgoing: tauri::State<'_, Outgoing>,
    draft_id: Uuid,
) -> Result<Vec<Preview>, String> {
    let mut queue = outgoing
        .0
        .try_lock()
        .map_err(|_| "A transfer is in progress.")?;
    let index = queue
        .iter()
        .position(|draft| draft.preview.id == draft_id)
        .ok_or("That file is no longer in the send queue.")?;
    queue.remove(index);
    Ok(queue.iter().map(|draft| draft.preview.clone()).collect())
}

#[tauri::command]
async fn file_preview(
    outgoing: tauri::State<'_, Outgoing>,
    draft_id: Uuid,
) -> Result<Preview, String> {
    let queue = outgoing
        .0
        .try_lock()
        .map_err(|_| "A transfer is in progress.")?;
    let draft = queue
        .iter()
        .find(|draft| draft.preview.id == draft_id)
        .cloned()
        .ok_or("Choose a file to preview.")?;
    drop(queue);
    draft.preview().await
}

#[cfg(desktop)]
#[tauri::command]
async fn open_saved_folder(
    state: tauri::State<'_, Transfers>,
    history_id: Uuid,
) -> Result<(), String> {
    let directory = state.saved_directory(history_id)?;
    let file = state.saved_file(history_id).ok();
    tauri::async_runtime::spawn_blocking(move || {
        if !directory.is_absolute() || !directory.is_dir() {
            return Err("The saved folder is no longer available.".into());
        }
        #[cfg(target_os = "windows")]
        let opener = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .ok_or("Could not find Windows Explorer.")?
            .join("explorer.exe");
        #[cfg(target_os = "macos")]
        let opener = "/usr/bin/open";
        #[cfg(target_os = "linux")]
        let opener = "xdg-open";
        if let Some(file) = file.as_deref().filter(|path| path.is_file()) {
            #[cfg(target_os = "windows")]
            let revealed = {
                use std::os::windows::process::CommandExt;
                let mut argument = std::ffi::OsString::from("/select,\"");
                argument.push(file);
                argument.push("\"");
                std::process::Command::new(&opener)
                    .raw_arg(argument)
                    .spawn()
                    .is_ok()
            };
            #[cfg(target_os = "macos")]
            let revealed = std::process::Command::new(opener)
                .arg("-R")
                .arg(file)
                .status()
                .is_ok_and(|status| status.success());
            #[cfg(target_os = "linux")]
            let revealed = tauri::Url::from_file_path(file).is_ok_and(|url| {
                std::process::Command::new("dbus-send")
                    .args([
                        "--session",
                        "--print-reply",
                        "--reply-timeout=1500",
                        "--dest=org.freedesktop.FileManager1",
                        "/org/freedesktop/FileManager1",
                        "org.freedesktop.FileManager1.ShowItems",
                    ])
                    .arg(format!("array:string:{}", url.as_str().replace(',', "%2C")))
                    .arg("string:")
                    .output()
                    .is_ok_and(|output| output.status.success())
            });
            if revealed {
                return Ok(());
            }
        }
        let mut command = std::process::Command::new(opener);
        command.arg(directory);
        #[cfg(target_os = "windows")]
        let opened = command.spawn().is_ok();
        #[cfg(not(target_os = "windows"))]
        let opened = command.status().is_ok_and(|status| status.success());
        if opened {
            Ok(())
        } else {
            Err("Could not open the saved folder.".into())
        }
    })
    .await
    .map_err(|_| "Could not open the saved folder.")?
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
    let mut queue = outgoing
        .0
        .try_lock()
        .map_err(|_| "An outgoing transfer is already in progress.")?;
    let first = queue
        .first()
        .filter(|draft| draft.preview.id == draft_id)
        .ok_or("Choose a file to preview first.")?;
    let (sender, destination) = discovery
        .lock()
        .await
        .transfer_destination(first.peer_id)
        .ok_or("This device is offline or unavailable for transfers.")?;
    let job = transfers.begin_send(attempt_id, &queue, destination.name.clone());
    let result = transfer::send(
        &destination,
        code.as_deref(),
        remember,
        &sender,
        &queue,
        &job,
    )
    .await?;
    match &result {
        SendResult::Sent => queue.clear(),
        SendResult::Batch { files } => {
            let mut outcomes = files.iter();
            queue.retain(|_| !outcomes.next().expect("one outcome per draft").delivered());
        }
        _ => {}
    }
    Ok(result)
}

#[tauri::command]
async fn cancel_send(state: tauri::State<'_, Transfers>, id: Uuid) -> Result<bool, String> {
    Ok(state.cancel_send(id))
}

#[tauri::command]
async fn cancel_receive(state: tauri::State<'_, Transfers>, id: Uuid) -> Result<bool, String> {
    Ok(state.cancel_receive(id))
}

#[cfg(desktop)]
fn receive_folder_config(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path().app_data_dir().map(|dir| dir.join("receive-folder.json"))
        .map_err(|_| "Could not locate the receive folder preference.".into())
}

#[cfg(desktop)]
#[tauri::command]
async fn saved_receive_folder(app: tauri::AppHandle) -> Result<Option<PathBuf>, String> {
    let config = receive_folder_config(&app)?;
    tokio::task::spawn_blocking(move || receive_folder::load(&config))
        .await.map_err(|_| "Could not read the receive folder.")?
        .map_err(|_| "Could not read the receive folder.".into())
}

#[cfg(desktop)]
#[tauri::command]
async fn choose_receive_folder(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<Option<PathBuf>, String> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Choose where to save incoming files");
    if let Some(folder) = saved_receive_folder(app.clone())
        .await
        .ok()
        .flatten()
        .filter(|path| path.is_absolute() && path.is_dir())
    {
        dialog = dialog.set_directory(folder);
    }
    let Some(location) = dialog.pick_folder().await else {
        return Ok(None);
    };
    let folder = location.path().to_owned();
    if !folder.is_absolute()
        || folder.to_str().is_none()
        || !tokio::fs::metadata(&folder).await.is_ok_and(|item| item.is_dir())
    {
        return Err("Choose an available receive folder.".into());
    }
    let config = receive_folder_config(&app)?;
    tokio::task::spawn_blocking(move || {
        receive_folder::save(&config, &folder).map(|()| Some(folder))
    })
    .await
    .map_err(|_| "Could not remember this receive folder.")?
    .map_err(|_| "Could not remember this receive folder.".into())
}

#[cfg(desktop)]
#[tauri::command]
async fn forget_receive_folder(app: tauri::AppHandle) -> Result<(), String> {
    let config = receive_folder_config(&app)?;
    tokio::task::spawn_blocking(move || receive_folder::clear(&config))
        .await.map_err(|_| "Could not forget the receive folder.")?
        .map_err(|_| "Could not forget the receive folder.".into())
}

#[cfg(desktop)]
#[tauri::command]
async fn decide_transfer(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Transfers>,
    offer_id: Uuid,
    accept: bool,
    remember: bool,
    keep_both: Option<bool>,
    skip_identical: Option<bool>,
    use_saved_folder: Option<bool>,
    remember_folder: Option<bool>,
) -> Result<bool, String> {
    if !accept {
        state.decide(offer_id, None, false)?;
        return Ok(true);
    }
    let offer = state
        .pending(offer_id)
        .ok_or("This transfer request has already expired.")?;
    let saved = saved_receive_folder(app.clone()).await.ok().flatten();
    let multiple = offer.files.len() > 1;
    let skip_identical = skip_identical.unwrap_or(false);
    if use_saved_folder == Some(true) {
        let folder = saved.filter(|folder| folder.is_absolute())
            .ok_or("The remembered receive folder is unavailable. Choose another location.")?;
        if !tokio::fs::metadata(&folder).await.is_ok_and(|item| item.is_dir()) {
            return Err("The remembered receive folder is unavailable. Choose another location.".into());
        }
        let path = if multiple { folder } else { folder.join(&offer.filename) };
        state.decide_with_conflicts(offer_id, Some(path), remember, true, skip_identical)?;
        return Ok(true);
    }

    let mut dialog = rfd::AsyncFileDialog::new().set_parent(&window);
    if let Some(folder) = saved.or_else(|| state.last_saved_directory())
        .filter(|path| path.is_absolute() && path.is_dir())
    {
        dialog = dialog.set_directory(folder);
    }
    let keep_both = keep_both.unwrap_or(false);
    let choose_folder = keep_both || skip_identical || multiple;
    let location = if choose_folder {
        dialog
            .set_title("Choose where to save incoming files")
            .pick_folder()
            .await
    } else {
        dialog
            .set_title("Save incoming file")
            .set_file_name(&offer.filename)
            .save_file()
            .await
    };
    if let Some(location) = location {
        let mut path = location.path().to_owned();
        if remember_folder == Some(true) {
            let folder = if choose_folder { Some(path.as_path()) } else { path.parent() };
            let folder = folder.filter(|folder| folder.is_absolute() && folder.to_str().is_some())
                .ok_or("Could not remember this receive folder.")?.to_owned();
            let config = receive_folder_config(&app)?;
            tokio::task::spawn_blocking(move || receive_folder::save(&config, &folder))
                .await.map_err(|_| "Could not remember this receive folder.")?
                .map_err(|_| "Could not remember this receive folder. Try again without remembering it.")?;
        }
        if choose_folder && !multiple {
            path.push(&offer.filename);
        }
        state.decide_with_conflicts(offer_id, Some(path), remember, keep_both, skip_identical)?;
        return Ok(true);
    }
    Ok(false)
}

fn local_device(dir: &std::path::Path) -> Result<Device, String> {
    let id = identity::load(dir)
        .map_err(|error| format!("Cannot load identity from {} ({error}).", dir.display()))?;
    let name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .map(|name| name.trim().to_owned())
        .ok()
        .filter(|name| valid_name(name))
        .unwrap_or_else(|| {
            let platform = if cfg!(target_os = "android") {
                "Android"
            } else {
                "Device"
            };
            format!("{platform}-{}", &id.to_string()[..8])
        });
    Ok(Device {
        id,
        name,
        platform: std::env::consts::OS.into(),
        is_laptop: is_laptop(),
        transfer_port: None,
        transfer_fingerprint: None,
        transfer_batch: None,
    })
}

#[cfg(any(target_os = "linux", windows))]
fn laptop_chassis(chassis: &str) -> bool {
    chassis
        .split_whitespace()
        .any(|value| matches!(value.parse::<u8>(), Ok(8..=10 | 14 | 31 | 32)))
}

#[cfg(target_os = "linux")]
fn is_laptop() -> bool {
    std::fs::read_to_string("/sys/class/dmi/id/chassis_type")
        .is_ok_and(|chassis| laptop_chassis(&chassis))
}

#[cfg(windows)]
fn is_laptop() -> bool {
    use std::os::windows::process::CommandExt;

    let Some(root) = std::env::var_os("SystemRoot") else {
        return false;
    };
    let powershell =
        std::path::PathBuf::from(root).join("System32/WindowsPowerShell/v1.0/powershell.exe");
    std::process::Command::new(powershell)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .args([
            "-NoProfile", "-NonInteractive", "-Command",
            "(Get-CimInstance -ClassName Win32_SystemEnclosure -OperationTimeoutSec 3).ChassisTypes",
        ])
        .output()
        .is_ok_and(|output| output.status.success() && laptop_chassis(&String::from_utf8_lossy(&output.stdout)))
}

#[cfg(target_os = "macos")]
fn is_laptop() -> bool {
    std::process::Command::new("/usr/sbin/ioreg")
        .args(["-r", "-c", "AppleSmartBattery", "-d", "1"])
        .output()
        .is_ok_and(|output| output.status.success() && !output.stdout.is_empty())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn is_laptop() -> bool {
    false
}

#[cfg(all(test, any(target_os = "linux", windows)))]
#[test]
fn recognizes_portable_chassis_types() {
    assert!(laptop_chassis("10\n"));
    assert!(laptop_chassis("3\r\n31\r\n"));
    assert!(!laptop_chassis("3\n"));
    assert!(!laptop_chassis("unknown"));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(windows)]
    let builder = builder.manage(explorer::ExplorerFiles::default()).plugin(
        tauri_plugin_single_instance::init(|app, args, _| explorer::activate(app, args)),
    );
    #[cfg(target_os = "android")]
    let builder = builder.plugin(android::init());
    #[cfg(desktop)]
    let builder = builder
        .manage(Dropped::default())
        .manage(updates::PendingUpdate::default())
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            let tauri::WindowEvent::DragDrop(event) = event else {
                return;
            };
            let event = match event {
                tauri::DragDropEvent::Enter { paths, .. } if !paths.is_empty() => {
                    serde_json::json!({ "type": "enter" })
                }
                tauri::DragDropEvent::Drop { paths, .. } if !paths.is_empty() => {
                    let id = Uuid::new_v4();
                    let paths = paths
                        .iter()
                        .take(transfer::MAX_FILES + 1)
                        .cloned()
                        .collect();
                    *window.state::<Dropped>().0.lock().unwrap() = Some(NativeDrop {
                        id,
                        paths,
                        at: Instant::now(),
                    });
                    serde_json::json!({ "type": "drop", "id": id })
                }
                tauri::DragDropEvent::Leave | tauri::DragDropEvent::Drop { .. } => {
                    serde_json::json!({ "type": "leave" })
                }
                _ => return,
            };
            let _ = window.emit("airmesh-file-drag", event);
        });
    builder
        .manage(Shared::default())
        .manage(Transfers::default())
        .manage(Outgoing::default())
        .setup(|app| {
            #[cfg(windows)]
            explorer::queue(app.handle(), std::env::args_os());
            let state = app.state::<Shared>().inner().clone();
            let storage = app.path().app_data_dir().map_err(|e| e.to_string());
            let service = app.state::<Transfers>().inner().clone();
            #[cfg(target_os = "android")]
            android::watch_incoming_offers(app.handle().clone(), &service);
            let startup_service = service.clone();
            let startup = tauri::async_runtime::spawn_blocking(move || {
                let dir = storage?;
                let device = local_device(&dir);
                startup_service.load_data(&dir);
                device
            });
            tauri::async_runtime::spawn(async move {
                let mut device = startup
                    .await
                    .unwrap_or_else(|_| Err("Could not load the local device.".into()));
                if let Ok(local) = &mut device {
                    match service.listen(local.name.clone()).await {
                        Ok((port, fingerprint)) => {
                            local.transfer_port = Some(port);
                            local.transfer_fingerprint = Some(fingerprint);
                            local.transfer_batch = Some(true);
                        }
                        Err(error) => {
                            service.fail(format!("Could not start file transfers: {error}"));
                        }
                    }
                }
                discovery::run(state, device).await;
            });
            #[cfg(desktop)]
            if app.config().plugins.0.contains_key("updater") {
                app.handle()
                    .plugin(tauri_plugin_updater::Builder::new().build())?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            #[cfg(desktop)]
            updates::check_update,
            #[cfg(desktop)]
            updates::install_update,
            #[cfg(target_os = "android")]
            android::check_update,
            #[cfg(target_os = "android")]
            android::install_update,
            #[cfg(target_os = "android")]
            android::background_receiving_status,
            #[cfg(target_os = "android")]
            android::set_background_receiving,
            discovery_snapshot,
            discovery::direct::connection_links,
            discovery::direct::open_connection_link,
            transfer_snapshot,
            share_device_code,
            transfer_history,
            trust_status,
            forget_device,
            paired_devices,
            #[cfg(desktop)]
            choose_file,
            #[cfg(target_os = "android")]
            android::choose_file,
            #[cfg(target_os = "android")]
            android::shared_file_count,
            #[cfg(target_os = "android")]
            android::capture_qr_photo,
            #[cfg(windows)]
            explorer::shared_file_count,
            #[cfg(windows)]
            explorer::clear_explorer_files,
            #[cfg(windows)]
            explorer::stage_explorer_files,
            #[cfg(desktop)]
            stage_dropped_files,
            #[cfg(desktop)]
            stage_history_send,
            file_preview,
            #[cfg(desktop)]
            open_saved_folder,
            #[cfg(desktop)]
            received_file::open_received_file,
            #[cfg(target_os = "android")]
            android::open_saved_folder,
            #[cfg(target_os = "android")]
            android::export_received_batch,
            #[cfg(target_os = "android")]
            android::open_received_file,
            send_file,
            cancel_send,
            cancel_receive,
            discard_draft,
            remove_draft_file,
            #[cfg(desktop)]
            decide_transfer,
            #[cfg(desktop)]
            saved_receive_folder,
            #[cfg(desktop)]
            choose_receive_folder,
            #[cfg(desktop)]
            forget_receive_folder,
            #[cfg(target_os = "android")]
            android::decide_transfer
        ])
        .run(tauri::generate_context!())
        .expect("Airpeer runtime failed");
}
