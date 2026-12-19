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
    pub id: Uuid,
    filename: String,
    size: u64,
    from: String,
    to: String,
    direction: Direction,
    timestamp: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) batch_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) saved_directory: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    saved_filename: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) source: Option<SentSource>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) already_present: bool,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct SentSource {
    pub peer_id: Uuid,
    pub fingerprint: String,
    pub path: PathBuf,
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
            batch_id: None,
            saved_directory: None,
            saved_filename: None,
            source: None,
            already_present: false,
        }
    }

    pub fn with_transfer(mut self, id: Uuid) -> Self {
        self.batch_id = Some(id);
        self
    }

    pub fn with_location(mut self, file: &Path) -> Self {
        self.saved_directory = file
            .parent()
            .filter(|dir| dir.is_absolute() && dir.to_str().is_some())
            .map(Path::to_owned);
        self.saved_filename = file.file_name().and_then(|name| name.to_str()).map(str::to_owned);
        self
    }
}

#[derive(Serialize)]
pub(super) struct HistoryRow {
    #[serde(flatten)]
    entry: Entry,
    can_resend: bool,
}

#[derive(Default)]
pub(super) struct History {
    entries: Vec<Entry>,
    path: Option<PathBuf>,
    pub error: Option<String>,
    pub revision: u32,
}

impl History {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("transfer-history.json");
        let mut history = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<Vec<Entry>>(&bytes) {
                Ok(mut entries) => {
                    entries.truncate(LIMIT);
                    Self {
                        entries,
                        path: Some(path),
                        error: None,
                        ..Default::default()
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
        };
        history.revision = 1;
        history
    }

    #[cfg(test)]
    pub(super) fn entries(&self) -> Vec<Entry> {
        self.entries.clone()
    }

    pub fn rows(&self) -> Vec<HistoryRow> {
        self.entries.iter().cloned().map(|mut entry| {
            let can_resend = entry.source.take().is_some() && matches!(entry.direction, Direction::Sent);
            HistoryRow { entry, can_resend }
        }).collect()
    }

    pub(super) fn previous_receive(&self, root: &Path, filename: &str, size: u64) -> Option<PathBuf> {
        self.entries.iter().find_map(|entry| {
            if !matches!(entry.direction, Direction::Received) || entry.size != size
                || entry.saved_filename.as_deref().unwrap_or(&entry.filename) != filename
            {
                return None;
            }
            let dir = entry.saved_directory.as_ref()?;
            if dir.parent() != Some(root) || Uuid::parse_str(dir.file_name()?.to_str()?).is_err() {
                return None;
            }
            Some(dir.join(filename))
        })
    }

    #[cfg(any(desktop, test))]
    pub(super) fn resend(&self, id: Uuid, batch: bool) -> Option<(SentSource, Vec<PathBuf>)> {
        let entry = self.entries.iter().find(|entry| entry.id == id)?;
        if !matches!(entry.direction, Direction::Sent) {
            return None;
        }
        let receiver = entry.source.as_ref()?;
        let group = entry.batch_id.filter(|_| batch);
        let paths = self.entries.iter()
            .filter(|item| item.id == id || group.is_some_and(|group| item.batch_id == Some(group)))
            .filter(|item| matches!(item.direction, Direction::Sent))
            .filter_map(|item| item.source.as_ref())
            .filter(|source| source.peer_id == receiver.peer_id && source.fingerprint == receiver.fingerprint)
            .filter(|source| source.path.is_absolute())
            .take(super::MAX_FILES)
            .map(|source| source.path.clone())
            .collect();
        Some((receiver.clone(), paths))
    }

    #[cfg(desktop)]
    pub fn last_saved_directory(&self) -> Option<PathBuf> {
        self.entries.iter().find_map(|entry| entry.saved_directory.clone())
    }

    #[cfg(any(desktop, target_os = "android", test))]
    pub fn saved_file(&self, id: Uuid) -> Option<PathBuf> {
        let entry = self.entries.iter().find(|entry| entry.id == id)?;
        Self::saved_path(entry)
    }

    #[cfg(any(desktop, target_os = "android", test))]
    fn saved_path(entry: &Entry) -> Option<PathBuf> {
        // Android always stored legacy receives under the offered filename.
        let name = entry.saved_filename.as_deref().or_else(|| {
            (cfg!(target_os = "android") && super::wire::valid_filename(&entry.filename))
                .then_some(entry.filename.as_str())
        })?;
        let mut components = Path::new(name).components();
        if !matches!(components.next(), Some(std::path::Component::Normal(part)) if part == name)
            || components.next().is_some()
        {
            return None;
        }
        let directory = entry.saved_directory.as_ref().filter(|path| path.is_absolute())?;
        Some(directory.join(name))
    }

    #[cfg(any(target_os = "android", test))]
    pub fn received_batch(&self, id: Uuid) -> Vec<Option<PathBuf>> {
        self.entries
            .iter()
            .filter(|entry| entry.batch_id == Some(id) && matches!(entry.direction, Direction::Received))
            .take(super::MAX_FILES)
            .map(Self::saved_path)
            .collect()
    }

    #[cfg(any(desktop, test))]
    pub fn saved_directory(&self, id: Uuid) -> Option<PathBuf> {
        self.entries
            .iter()
            .find(|entry| entry.id == id)?
            .saved_directory
            .clone()
    }

    pub fn record(&mut self, entry: Entry) {
        self.record_all(vec![entry]);
    }

    pub fn record_all(&mut self, entries: Vec<Entry>) {
        if entries.is_empty() {
            return;
        }
        self.entries.splice(..0, entries.into_iter().rev());
        self.entries.truncate(LIMIT);
        self.revision = self.revision.wrapping_add(1);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resend_preserves_receiver_identity_without_exposing_saved_sources() {
        let directory = tempfile::tempdir().unwrap();
        let group = Uuid::new_v4();
        let peer = Uuid::new_v4();
        let make_sent = |name: &str, peer_id| {
            let mut entry = Entry::new(name.into(), 1, "A".into(), "B".into(), Direction::Sent)
                .with_transfer(group);
            entry.source = Some(SentSource {
                peer_id,
                fingerprint: "original".into(),
                path: directory.path().join(name),
            });
            entry
        };
        let first = make_sent("first.txt", peer);
        let id = first.id;
        let mut history = History::load(directory.path());
        history.record_all(vec![first, make_sent("second.txt", peer), make_sent("other.txt", Uuid::new_v4())]);
        let history = History::load(directory.path());
        let (_, one) = history.resend(id, false).unwrap();
        assert_eq!(one, vec![directory.path().join("first.txt")]);
        let (_, batch) = history.resend(id, true).unwrap();
        assert_eq!(batch.len(), 2);
        assert!(batch.contains(&directory.path().join("second.txt")));
        for row in serde_json::to_value(history.rows()).unwrap().as_array().unwrap() {
            assert_eq!(row["can_resend"], true);
            assert!(row.get("source").is_none());
        }
    }

    #[test]
    fn batch_export_only_resolves_receives_for_that_batch() {
        let dir = tempfile::tempdir().unwrap();
        let batch = Uuid::new_v4();
        let location = dir.path().join("saved.txt");
        let entry = |direction| Entry::new("offered.txt".into(), 1, "A".into(), "B".into(), direction);
        let mut history = History::default();
        history.record(entry(Direction::Received).with_location(&location).with_transfer(batch));
        history.record(entry(Direction::Received).with_transfer(batch));
        history.record(entry(Direction::Sent).with_location(&location).with_transfer(batch));
        history.record(entry(Direction::Received).with_location(&location).with_transfer(Uuid::new_v4()));

        assert_eq!(history.received_batch(batch), [None, Some(location)]);
        assert!(history.received_batch(Uuid::new_v4()).is_empty());
    }

    #[test]
    fn duplicate_search_uses_only_previous_receives_in_the_app_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("received");
        let own = root.join(Uuid::new_v4().to_string()).join("notes.txt");
        let other = dir.path().join(Uuid::new_v4().to_string()).join("notes.txt");
        let mut history = History::default();
        for path in [&own, &other] {
            history.record(Entry::new("notes.txt".into(), 7, "A".into(), "B".into(), Direction::Received)
                .with_location(path));
        }
        assert_eq!(history.previous_receive(&root, "notes.txt", 7), Some(own));
        assert!(history.previous_receive(&root, "notes.txt", 8).is_none());
    }

    #[test]
    fn legacy_receives_still_have_a_folder_but_no_exact_desktop_filename() {
        let dir = tempfile::tempdir().unwrap();
        let entry = Entry::new("offered.txt".into(), 2, "A".into(), "B".into(), Direction::Received)
            .with_location(&dir.path().join("saved-as.txt"));
        let mut legacy = serde_json::to_value(entry).unwrap();
        legacy.as_object_mut().unwrap().remove("saved_filename");
        let legacy: Entry = serde_json::from_value(legacy).unwrap();
        let id = legacy.id;
        let mut history = History::default();
        history.record(legacy);
        assert_eq!(history.saved_directory(id).unwrap(), dir.path());
        if !cfg!(target_os = "android") {
            assert!(history.saved_file(id).is_none());
        }
    }

    #[test]
    fn history_from_before_batch_grouping_loads_without_a_batch_id() {
        let mut entry = serde_json::to_value(
            Entry::new(
                "notes.txt".into(),
                3,
                "A".into(),
                "B".into(),
                Direction::Sent,
            )
            .with_transfer(Uuid::new_v4()),
        )
        .unwrap();
        entry.as_object_mut().unwrap().remove("batch_id").unwrap();
        let legacy: Entry = serde_json::from_value(entry).unwrap();
        assert!(legacy.batch_id.is_none());
        let id = Uuid::new_v4();
        assert_eq!(legacy.with_transfer(id).batch_id, Some(id));
    }
}
