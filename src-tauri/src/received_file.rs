use crate::Transfers;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(crate) async fn viewable_file(state: &Transfers, id: Uuid) -> Result<PathBuf, String> {
    let path = state.saved_file(id)?;
    let file = tokio::fs::symlink_metadata(&path)
        .await
        .is_ok_and(|metadata| metadata.is_file());
    if !file {
        return Err("The received file is no longer available.".into());
    }
    if !viewable_extension(&path) {
        return Err(
            "This file type can’t be opened from Airpeer. Use the file manager to review it."
                .into(),
        );
    }
    Ok(path)
}

fn viewable_extension(path: &Path) -> bool {
    // Open common media and documents without launching executables or shortcuts.
    let extension = path
        .extension()
        .and_then(|part| part.to_str())
        .unwrap_or_default();
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "jpg"
            | "jpeg"
            | "png"
            | "gif"
            | "webp"
            | "bmp"
            | "avif"
            | "heic"
            | "heif"
            | "tif"
            | "tiff"
            | "mp4"
            | "m4v"
            | "mov"
            | "mkv"
            | "webm"
            | "avi"
            | "3gp"
            | "mpeg"
            | "mpg"
            | "mp3"
            | "m4a"
            | "aac"
            | "wav"
            | "flac"
            | "ogg"
            | "opus"
            | "pdf"
            | "txt"
            | "csv"
            | "epub"
            | "docx"
            | "xlsx"
            | "pptx"
            | "odt"
            | "ods"
            | "odp"
    )
}

#[cfg(desktop)]
#[tauri::command]
pub(crate) async fn open_received_file(
    state: tauri::State<'_, Transfers>,
    history_id: Uuid,
) -> Result<(), String> {
    let path = viewable_file(&state, history_id).await?;
    tauri::async_runtime::spawn_blocking(move || launch(&path))
        .await
        .map_err(|_| "Could not open the received file.")?
}

#[cfg(windows)]
fn launch(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            window: isize,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }
    let file: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let open = [b'o' as u16, b'p' as u16, b'e' as u16, b'n' as u16, 0];
    // ShellExecute receives the file as a separate argument, without command-line quoting.
    let result = unsafe {
        ShellExecuteW(
            0,
            open.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    if result > 32 {
        Ok(())
    } else {
        Err("No app could open this file.".into())
    }
}

#[cfg(all(desktop, not(windows)))]
fn launch(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let program = "/usr/bin/open";
    #[cfg(not(target_os = "macos"))]
    let program = "xdg-open";
    std::process::Command::new(program)
        .arg(path)
        .status()
        .ok()
        .filter(|status| status.success())
        .map(|_| ())
        .ok_or_else(|| "No app could open this file.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_opens_supported_file_types() {
        assert!(viewable_extension(Path::new("recording.MP4")));
        assert!(viewable_extension(Path::new("report.pdf")));
        for file in [
            "report.pdf.exe",
            "video.lnk",
            "file.desktop",
            "app.apk",
            "no-extension",
        ] {
            assert!(!viewable_extension(Path::new(file)));
        }
    }
}
