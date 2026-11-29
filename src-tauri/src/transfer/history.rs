use serde::{Deserialize, Serialize};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const LIMIT: usize = 200;

#[derive(Clone, Deserialize, Serialize)]
pub struct Entry {
    id: Uuid,
    filename: String,
    size: u64,
    from: String,
    to: String,
    direction: Direction,
    timestamp: u64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Sent,
    Received,
}

impl Entry {
    pub fn new(
        filename: String,
        size: u64,
        from: String,
        to: String,
        direction: Direction,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            filename,
            size,
            from,
            to,
            direction,
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        }
    }
}

#[derive(Default)]
pub(super) struct History {
    entries: Vec<Entry>,
    path: Option<PathBuf>,
    pub error: Option<String>,
}

impl History {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("transfer-history.json");
        match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<Vec<Entry>>(&bytes) {
                Ok(mut entries) => {
                    entries.truncate(LIMIT);
                    Self {
                        entries,
                        path: Some(path),
                        error: None,
                    }
                }
                Err(_) => Self {
                    error: Some("Could not read the saved transfer history.".into()),
                    ..Default::default()
                },
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self {
                path: Some(path),
                ..Default::default()
            },
            Err(_) => Self {
                error: Some("Could not open the saved transfer history.".into()),
                ..Default::default()
            },
        }
    }

    pub fn entries(&self) -> Vec<Entry> {
        self.entries.clone()
    }

    pub fn record(&mut self, entry: Entry) {
        self.entries.insert(0, entry);
        self.entries.truncate(LIMIT);
        if let Some(path) = &self.path {
            let result = (|| -> io::Result<()> {
                let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
                let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
                serde_json::to_writer(&mut temporary, &self.entries)?;
                temporary.flush()?;
                temporary.as_file().sync_all()?;
                temporary.persist(path).map_err(|error| error.error)?;
                Ok(())
            })();
            self.error = result
                .err()
                .map(|_| "Could not save transfer history to disk.".into());
        }
    }
}
