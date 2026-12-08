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

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(args: &[&str]) -> Option<Vec<PathBuf>> {
        selected_paths(args.iter().map(OsString::from))
    }

    #[test]
    fn explicit_explorer_launch_preserves_spaces_and_unicode() {
        let files = [r"C:\My files\résumé.txt", r"\\server\Share\第二.txt"];
        assert_eq!(
            paths(&["airmesh.exe", FLAG, files[0], files[1]]),
            Some(files.into_iter().map(PathBuf::from).collect())
        );
        assert!(paths(&["airmesh.exe", files[0]]).is_none());
        assert!(paths(&["airmesh.exe", FLAG]).is_none());
    }

    #[test]
    fn malformed_arguments_do_not_become_file_selections() {
        for input in [
            "--flag",
            "relative.txt",
            r"C:relative.txt",
            r"\\.\PhysicalDrive0",
        ] {
            assert!(paths(&["airmesh.exe", FLAG, input]).is_none(), "{input}");
        }
    }

    #[test]
    fn oversized_selections_reach_existing_batch_limit_without_growing_the_queue() {
        let args = ["airmesh.exe", FLAG]
            .into_iter()
            .chain(std::iter::repeat_n(r"C:\file.txt", MAX_FILES + 10))
            .map(OsString::from);
        assert_eq!(selected_paths(args).unwrap().len(), MAX_FILES + 1);
    }
}
