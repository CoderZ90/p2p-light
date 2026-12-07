use super::{
    batch::{FileState, PARALLEL_FILES},
    destination, Transfers,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub(super) const HASH_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) async fn check(
    State(service): State<Transfers>,
    Path((ticket, index)): Path<(Uuid, usize)>,
    Json(digest): Json<[u8; 32]>,
) -> StatusCode {
    // Finish the bounded check even if the HTTP client loses its connection.
    tokio::spawn(verify(service, ticket, index, digest))
        .await
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

async fn verify(service: Transfers, ticket: Uuid, index: usize, digest: [u8; 32]) -> StatusCode {
    let (path, size, cancel) = {
        let mut state = service.0.lock().unwrap();
        state.finish_batch();
        let Some(batch) = state.active_batch(ticket) else {
            return StatusCode::NOT_FOUND;
        };
        if batch.cancel.is_cancelled() {
            return StatusCode::GONE;
        }
        if batch.writing() >= PARALLEL_FILES {
            return StatusCode::TOO_MANY_REQUESTS;
        }
        let Some(slot) = batch.slots.get_mut(index).filter(|slot| {
            slot.duplicate_path.is_some()
                && slot.state == FileState::Waiting
                && slot.checkpoint.is_none()
        }) else {
            return StatusCode::PRECONDITION_FAILED;
        };
        let path = slot
            .duplicate_path
            .take()
            .expect("the selected slot has a candidate");
        slot.state = FileState::Writing;
        batch.meter.start();
        (path, batch.offer.files[index].size, batch.cancel.clone())
    };
    let identical = tokio::select! {
        biased;
        _ = cancel.cancelled() => false,
        result = tokio::time::timeout(HASH_TIMEOUT, destination::matches(&path, size, digest)) =>
            result.unwrap_or(false),
    };
    let mut state = service.0.lock().unwrap();
    let Some(batch) = state.active_batch(ticket) else {
        return StatusCode::GONE;
    };
    batch.slots[index].state = FileState::Waiting;
    batch.deadline = Instant::now() + batch.idle_window();
    if cancel.is_cancelled() {
        state.finish_batch();
        return StatusCode::GONE;
    }
    if identical {
        if state.confirm_pairing_grant(ticket).is_err() {
            return StatusCode::INSUFFICIENT_STORAGE;
        }
        state.skip_entry(ticket, index, &path);
        StatusCode::CREATED
    } else {
        StatusCode::NO_CONTENT
    }
}
