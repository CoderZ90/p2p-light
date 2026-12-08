use super::{history, wire, Incoming, Meter, Notice, Offer, State};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::PathBuf, time::Instant};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub const MAX_FILES: usize = 24;
pub(super) const PARALLEL_FILES: usize = 3;

#[derive(Clone, Deserialize, Serialize)]
pub struct FileSpec {
    pub filename: String,
    pub size: u64,
}

pub(super) fn valid_manifest(files: &[FileSpec]) -> bool {
    let mut names = HashSet::new();
    !files.is_empty()
        && files.len() <= MAX_FILES
        && files.iter().all(|file| {
            wire::valid_filename(&file.filename)
                && file.size <= wire::FILE_LIMIT
                && names.insert(file.filename.to_lowercase())
        })
}

#[derive(PartialEq, Eq)]
pub(super) enum FileState {
    Waiting,
    Writing,
    Saved,
    Failed,
}

pub(super) struct Slot {
    pub path: PathBuf,
    pub state: FileState,
    pub checkpoint: Option<(tempfile::NamedTempFile, u64)>,
    pub duplicate_path: Option<PathBuf>,
}

pub(super) struct Batch {
    pub offer: Offer,
    pub ticket: Uuid,
    pub slots: Vec<Slot>,
    pub cancel: CancellationToken,
    pub meter: Meter,
    pub deadline: Instant,
    pub last_saved_entry: Option<Uuid>,
    pub error: Option<String>,
    pub pairing_grant: Option<(Uuid, super::trust::Secret)>,
    pub keep_both: bool,
    pub skipped: usize,
}

impl Batch {
    pub fn new(offer: Offer, ticket: Uuid, paths: Vec<PathBuf>) -> Self {
        let window = if offer.sender_verified {
            wire::RESUME_WINDOW
        } else {
            wire::START_TIMEOUT
        };
        Self {
            offer,
            ticket,
            slots: paths
                .into_iter()
                .map(|path| Slot {
                    path,
                    state: FileState::Waiting,
                    checkpoint: None,
                    duplicate_path: None,
                })
                .collect(),
            cancel: CancellationToken::new(),
            meter: Meter::default(),
            deadline: Instant::now() + window,
            last_saved_entry: None,
            error: None,
            pairing_grant: None,
            keep_both: false,
            skipped: 0,
        }
    }

    pub fn writing(&self) -> usize {
        self.slots
            .iter()
            .filter(|slot| slot.state == FileState::Writing)
            .count()
    }

    pub fn prepare_duplicate_checks(&mut self, prior_file: impl Fn(&FileSpec, &std::path::Path) -> Option<PathBuf>) -> Vec<usize> {
        let mut candidates = Vec::new();
        for (index, (slot, file)) in self.slots.iter_mut().zip(&self.offer.files).enumerate() {
            if let Some(path) = prior_file(file, &slot.path)
                .filter(|path| super::destination::duplicate_candidate(path, file.size))
            {
                slot.duplicate_path = Some(path);
                candidates.push(index);
            }
        }
        if !candidates.is_empty() {
            self.deadline = Instant::now() + wire::RESUME_WINDOW;
        }
        candidates
    }

    pub fn idle_window(&self) -> std::time::Duration {
        if self.offer.sender_verified || self.slots.iter().any(|slot| slot.duplicate_path.is_some()) {
            wire::RESUME_WINDOW
        } else {
            wire::START_TIMEOUT
        }
    }
}

impl State {
    pub(super) fn active_batch(&mut self, ticket: Uuid) -> Option<&mut Batch> {
        match &mut self.incoming {
            Some(Incoming::Active(batch)) if batch.ticket == ticket => Some(batch),
            _ => None,
        }
    }

    pub(super) fn finish_batch(&mut self) {
        let Some(Incoming::Active(batch)) = &self.incoming else {
            return;
        };
        if batch.writing() != 0 {
            return;
        }
        let saved = batch
            .slots
            .iter()
            .filter(|slot| slot.state == FileState::Saved)
            .count();
        let total = batch.slots.len();
        let canceled = batch.cancel.is_cancelled();
        let expired = batch.deadline <= Instant::now();
        if !canceled
            && !expired
            && batch
                .slots
                .iter()
                .any(|slot| slot.state == FileState::Waiting)
        {
            return;
        }
        let text = if saved == total && batch.skipped > 0 {
            let skipped = batch.skipped;
            format!("Saved {} of {total}. Skipped {skipped} identical.", saved - skipped)
        } else if saved == total && total == 1 {
            let filename = batch.slots[0].path.file_name()
                .and_then(|name| name.to_str()).unwrap_or(&batch.offer.filename);
            format!("Saved {filename}.")
        } else if saved == total {
            format!("Saved all {total} files.")
        } else if canceled && saved == 0 {
            format!("Canceled receiving {}.", batch.offer.filename)
        } else if canceled {
            format!("Canceled the transfer. Kept {saved} of {total} files.")
        } else if saved == 0 {
            batch
                .error
                .clone()
                .unwrap_or_else(|| "The sender did not finish in time.".into())
        } else {
            format!("Saved {saved} of {total} files. The rest did not finish.")
        };
        let offer = batch.offer.id;
        let ticket = batch.ticket;
        let files = batch.slots.iter().map(|slot| slot.state == FileState::Saved).collect();
        let mut notice = Notice::new(text, saved < total && !canceled).with_location(batch.last_saved_entry);
        notice.receive_complete = saved == total;
        self.notice = Some(notice);
        self.set_incoming(None);
        self.remember_receipt(offer, Some(ticket), files, canceled);
    }

    pub(super) fn save_entry(&mut self, ticket: Uuid, index: usize, path: &std::path::Path) {
        self.record_received(ticket, index, path, false);
    }

    pub(super) fn skip_entry(&mut self, ticket: Uuid, index: usize, path: &std::path::Path) {
        self.record_received(ticket, index, path, true);
    }

    fn record_received(&mut self, ticket: Uuid, index: usize, path: &std::path::Path, skipped: bool) {
        let recipient = self.local_name.clone();
        let Some(batch) = self.active_batch(ticket) else {
            return;
        };
        let file = &batch.offer.files[index];
        if skipped {
            batch.skipped += 1;
            batch.meter.skip_bytes(file.size);
        }
        let mut entry = history::Entry::new(
            file.filename.clone(),
            file.size,
            batch.offer.sender.clone(),
            recipient,
            history::Direction::Received,
        )
        .with_transfer(batch.offer.id)
        .with_location(path);
        entry.already_present = skipped;
        batch.last_saved_entry = entry.saved_directory.as_ref().map(|_| entry.id);
        batch.slots[index].path = path.to_owned();
        batch.slots[index].state = FileState::Saved;
        batch.deadline = Instant::now() + batch.idle_window();
        self.history.record(entry);
        self.finish_batch();
    }
}
