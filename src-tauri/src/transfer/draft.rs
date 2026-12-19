use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use std::{path::PathBuf, time::SystemTime};
use tokio::{fs::File, io::AsyncReadExt};
use uuid::Uuid;

#[derive(Clone, Serialize)]
pub struct Preview {
    pub id: Uuid,
    pub filename: String,
    pub size: u64,
    image: Option<String>,
    text: Option<String>,
    truncated: bool,
}

#[derive(Clone)]
pub struct Draft {
    pub preview: Preview,
    pub peer_id: Uuid,
    path: PathBuf,
    modified: Option<SystemTime>,
    #[cfg(target_os = "android")]
    staging: Option<std::sync::Arc<tempfile::TempDir>>,
}

impl Draft {
    pub async fn prepare(path: PathBuf, peer_id: Uuid) -> Result<Self, String> {
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| super::wire::valid_filename(name))
            .ok_or("Choose a file with a name supported across desktop platforms.")?
            .to_owned();
        if !tokio::fs::metadata(&path)
            .await
            .map_err(|err| err.to_string())?
            .is_file()
        {
            return Err("Choose a regular file.".into());
        }
        let file = File::open(&path).await.map_err(|err| err.to_string())?;
        let metadata = file.metadata().await.map_err(|err| err.to_string())?;
        let size = metadata.len();
        let modified = metadata.modified().ok();
        if size > super::wire::FILE_LIMIT {
            return Err("This file is larger than 1 TiB.".into());
        }
        Ok(Self {
            preview: Preview {
                id: Uuid::new_v4(),
                filename,
                size,
                image: None,
                text: None,
                truncated: false,
            },
            peer_id,
            path,
            modified,
            #[cfg(target_os = "android")]
            staging: None,
        })
    }

    #[cfg(target_os = "android")]
    pub fn with_staging(mut self, staging: std::sync::Arc<tempfile::TempDir>) -> Self {
        self.staging = Some(staging);
        self
    }

    #[cfg(desktop)]
    pub(super) fn source_path(&self) -> Option<PathBuf> {
        (self.path.is_absolute() && self.path.to_str().is_some()).then(|| self.path.clone())
    }

    pub async fn preview(&self) -> Result<Preview, String> {
        let extension = self
            .path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut preview = self.preview.clone();
        let size = preview.size;
        let image_type = match extension.as_str() {
            "png" => Some("image/png"),
            "jpg" | "jpeg" => Some("image/jpeg"),
            "webp" => Some("image/webp"),
            _ => None,
        };
        if let Some(mime) = image_type.filter(|_| size <= 2 * 1024 * 1024) {
            let file = self.open().await?;
            let mut data = Vec::with_capacity(size as usize);
            file.take(size)
                .read_to_end(&mut data)
                .await
                .map_err(|err| err.to_string())?;
            let mut image = format!("data:{mime};base64,");
            image.reserve_exact(data.len().div_ceil(3) * 4);
            STANDARD.encode_string(&data, &mut image);
            preview.image = Some(image);
        } else if matches!(extension.as_str(), "txt" | "md" | "log" | "csv" | "json") {
            let file = self.open().await?;
            let mut data = Vec::new();
            file.take(4096)
                .read_to_end(&mut data)
                .await
                .map_err(|err| err.to_string())?;
            preview.text = Some(String::from_utf8_lossy(&data).into_owned());
            preview.truncated = size > data.len() as u64;
        }
        Ok(preview)
    }

    pub async fn open(&self) -> Result<File, String> {
        let metadata = tokio::fs::metadata(&self.path)
            .await
            .map_err(|err| err.to_string())?;
        if !metadata.is_file() {
            return Err("The selected path is no longer a regular file.".into());
        }
        let file = File::open(&self.path)
            .await
            .map_err(|err| err.to_string())?;
        self.validate_open(&file).await?;
        Ok(file)
    }

    pub async fn validate_open(&self, file: &File) -> Result<(), String> {
        let metadata = file.metadata().await.map_err(|err| err.to_string())?;
        if !metadata.is_file()
            || metadata.len() != self.preview.size
            || metadata.modified().ok() != self.modified
        {
            return Err("The file changed after the preview. Choose it again.".into());
        }
        Ok(())
    }

    pub(super) async fn digest(&self) -> Result<[u8; 32], String> {
        let mut file = self.open().await?;
        let digest = super::digest::file(&mut file, self.preview.size)
            .await
            .map_err(|_| "Could not verify the selected file.")?;
        self.validate_open(&file).await?;
        Ok(digest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rejects_a_source_changed_after_opening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.txt");
        tokio::fs::write(&path, "initial").await.unwrap();
        let draft = Draft::prepare(path.clone(), Uuid::new_v4()).await.unwrap();
        let open = draft.open().await.unwrap();
        tokio::fs::write(path, "different length").await.unwrap();
        assert!(draft.validate_open(&open).await.is_err());
    }

    #[tokio::test]
    async fn encodes_image_previews_with_the_mime_prefix_and_padding() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("example.webp");
        tokio::fs::write(&path, [0xff, 0xee]).await.unwrap();
        let draft = Draft::prepare(path, Uuid::new_v4()).await.unwrap();
        assert_eq!(
            draft.preview().await.unwrap().image.as_deref(),
            Some("data:image/webp;base64,/+4=")
        );
    }

    #[tokio::test]
    async fn previews_text_and_rejects_a_replaced_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("notes.txt");
        tokio::fs::write(&path, "Dinner at 7").await.unwrap();
        let draft = Draft::prepare(path.clone(), Uuid::new_v4()).await.unwrap();
        assert_eq!(
            draft.preview().await.unwrap().text.as_deref(),
            Some("Dinner at 7")
        );
        assert!(draft.open().await.is_ok());
        tokio::fs::write(path, "A longer replacement")
            .await
            .unwrap();
        assert!(draft.open().await.is_err());
    }
}
