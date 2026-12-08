use crate::{discovery::Shared, stage_files, transfer::MAX_FILES, Outgoing, Preview};
use std::{
    ffi::{OsStr, OsString},
    path::{Component, PathBuf, Prefix},
    sync::Mutex,
};
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

const FLAG: &str = "--send-to-airpeer";
const EVENT: &str = "airpeer-explorer-files";

#[derive(Default)]
pub(crate) struct ExplorerFiles(Mutex<Option<Selection>>);

#[derive(Clone)]
struct Selection {
    id: Uuid,
    paths: Vec<PathBuf>,
}

fn selected_paths(args: impl IntoIterator<Item = OsString>) -> Option<Vec<PathBuf>> {
    let mut args = args.into_iter().skip(1);
    if args.next().as_deref() != Some(OsStr::new(FLAG)) {
        return None;
    }
    let paths: Vec<_> = args.take(MAX_FILES + 1).map(PathBuf::from).collect();
    (!paths.is_empty()
        && paths.iter().all(|path| {
            path.is_absolute()
                && matches!(
                    path.components().next(),
                    Some(Component::Prefix(prefix))
                        if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)
                            | Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _))
                )
        }))
    .then_some(paths)
}

pub(crate) fn queue(app: &AppHandle, args: impl IntoIterator<Item = OsString>) {
    if let Some(paths) = selected_paths(args) {
        let files = app.state::<ExplorerFiles>();
        *files.0.lock().unwrap() = Some(Selection {
            id: Uuid::new_v4(),
            paths,
        });
        let _ = app.emit(EVENT, ());
    }
}

pub(crate) fn activate(app: &AppHandle, args: Vec<String>) {
    queue(app, args.into_iter().map(OsString::from));
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

#[tauri::command]
pub(crate) fn shared_file_count(files: tauri::State<'_, ExplorerFiles>) -> usize {
    files
        .0
        .lock()
        .unwrap()
        .as_ref()
        .map_or(0, |selection| selection.paths.len())
}

#[tauri::command]
pub(crate) fn clear_explorer_files(files: tauri::State<'_, ExplorerFiles>) {
    files.0.lock().unwrap().take();
}

#[tauri::command]
pub(crate) async fn stage_explorer_files(
    files: tauri::State<'_, ExplorerFiles>,
    discovery: tauri::State<'_, Shared>,
    outgoing: tauri::State<'_, Outgoing>,
    peer_id: Uuid,
    draft_id: Option<Uuid>,
) -> Result<Vec<Preview>, String> {
    let selection = files
        .0
        .lock()
        .unwrap()
        .clone()
        .ok_or("No files are queued. Use Send to Airpeer in File Explorer again.")?;
    let queue = stage_files(&discovery, &outgoing, peer_id, draft_id, selection.paths).await?;
    let mut pending = files.0.lock().unwrap();
    if pending
        .as_ref()
        .is_some_and(|current| current.id == selection.id)
    {
        pending.take();
    }
    Ok(queue)
}
