use super::{batch::FileState, wire, Draft, SendJob, Transfers};
use axum::{
    body::{to_bytes, Body, Bytes},
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};
use std::{
    io::{Seek, SeekFrom, Write},
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use uuid::Uuid;

pub(super) const CHUNK_SIZE: usize = 1024 * 1024;
static CHUNK_BUFFERS: tokio::sync::Semaphore =
    tokio::sync::Semaphore::const_new(super::batch::PARALLEL_FILES);

struct Reconnecting<'a>(&'a SendJob);

impl Drop for Reconnecting<'_> {
    fn drop(&mut self) {
        self.0.status.meter.lock().unwrap().end_reconnect();
    }
}

pub(super) async fn offset(
    State(service): State<Transfers>,
    Path((ticket, index)): Path<(Uuid, usize)>,
) -> Response {
    {
        let mut state = service.0.lock().unwrap();
        state.finish_batch();
        if let Some(batch) = state.active_batch(ticket) {
            if !batch.offer.sender_verified || batch.cancel.is_cancelled() {
                return StatusCode::GONE.into_response();
            }
            if let Some(slot) = batch.slots.get(index) {
                match slot.state {
                    FileState::Saved => return StatusCode::CREATED.into_response(),
                    FileState::Waiting => {
                        batch.deadline = Instant::now() + wire::RESUME_WINDOW;
                        return Json(slot.checkpoint.as_ref().map_or(0, |(_, offset)| *offset))
                            .into_response();
                    }
                    _ => return StatusCode::CONFLICT.into_response(),
                }
            }
        }
    }
    let receipt = wire::upload_receipt(State(service), Path((ticket, index))).await;
    if matches!(receipt, StatusCode::CREATED | StatusCode::GONE) {
        receipt
    } else {
        StatusCode::PRECONDITION_FAILED
    }
    .into_response()
}

pub(super) async fn chunk(
    State(service): State<Transfers>,
    Path((ticket, index)): Path<(Uuid, usize)>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode, StatusCode> {
    let start = headers
        .get("airpeer-offset")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or(StatusCode::BAD_REQUEST)?;
    let digest = headers
        .get("airpeer-sha256")
        .ok_or(StatusCode::BAD_REQUEST)?;
    {
        let mut state = service.0.lock().unwrap();
        state.finish_batch();
        let missing = if state.ticket_canceled(ticket) {
            StatusCode::GONE
        } else {
            StatusCode::PRECONDITION_FAILED
        };
        let batch = state.active_batch(ticket).ok_or(missing)?;
        if !batch.offer.sender_verified || batch.cancel.is_cancelled() {
            return Err(StatusCode::GONE);
        }
        if index >= batch.slots.len() {
            return Err(StatusCode::BAD_REQUEST);
        }
    }
    let permit = CHUNK_BUFFERS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let bytes = tokio::time::timeout(Duration::from_secs(30), to_bytes(body, CHUNK_SIZE))
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    if digest.as_bytes() != STANDARD.encode(Sha256::digest(&bytes)).as_bytes() {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        write_chunk(service, ticket, index, start, bytes)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

fn write_chunk(
    service: Transfers,
    ticket: Uuid,
    index: usize,
    start: u64,
    bytes: Bytes,
) -> Result<StatusCode, StatusCode> {
    let mut state = service.0.lock().unwrap();
    state.finish_batch();
    let missing = if state.ticket_canceled(ticket) {
        StatusCode::GONE
    } else {
        StatusCode::PRECONDITION_FAILED
    };
    let batch = state.active_batch(ticket).ok_or(missing)?;
    if !batch.offer.sender_verified || batch.cancel.is_cancelled() {
        return Err(StatusCode::GONE);
    }
    let slot = batch.slots.get_mut(index).ok_or(StatusCode::BAD_REQUEST)?;
    if slot.state != FileState::Waiting {
        return Err(StatusCode::CONFLICT);
    }
    let size = batch.offer.files[index].size;
    if start != slot.checkpoint.as_ref().map_or(0, |(_, offset)| *offset)
        || start > size
        || bytes.len() as u64 != (size - start).min(CHUNK_SIZE as u64)
    {
        return Err(StatusCode::CONFLICT);
    }
    let no_space = |_| StatusCode::INSUFFICIENT_STORAGE;
    if slot.checkpoint.is_none() {
        let directory = slot
            .path
            .parent()
            .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
        slot.checkpoint = Some((
            tempfile::NamedTempFile::new_in(directory).map_err(no_space)?,
            0,
        ));
    }
    let (staged, checkpoint) = slot.checkpoint.as_mut().unwrap();
    let output = staged.as_file_mut();
    output.seek(SeekFrom::Start(start)).map_err(no_space)?;
    output.write_all(&bytes).map_err(no_space)?;
    let end = start + bytes.len() as u64;
    if end == size {
        output.sync_all().map_err(no_space)?;
        let destination = slot.path.clone();
        let (staged, _) = slot.checkpoint.take().unwrap();
        if let Err(error) = staged.persist_noclobber(&destination) {
            slot.state = FileState::Failed;
            batch.error = Some(
                "Could not publish the verified file at the receiver’s chosen location.".into(),
            );
            state.finish_batch();
            return Err(if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                StatusCode::CONFLICT
            } else {
                StatusCode::INSUFFICIENT_STORAGE
            });
        }
        batch.meter.start();
        batch.meter.add_bytes(bytes.len());
        state.save_entry(ticket, index, &destination);
        return Ok(StatusCode::CREATED);
    }
    *checkpoint = end;
    batch.meter.start();
    batch.meter.add_bytes(bytes.len());
    batch.deadline = Instant::now() + wire::RESUME_WINDOW;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn send(
    client: &reqwest::Client,
    url: &str,
    draft: &Draft,
    job: &SendJob,
) -> Result<Option<bool>, String> {
    let mut file = draft.open().await?;
    let size = draft.preview.size;
    let mut confirmed = 0;
    let mut deadline = Instant::now() + wire::RESUME_WINDOW;
    let mut reconnect = true;
    let mut waiting = None;
    loop {
        if reconnect {
            match client.get(url).timeout(Duration::from_secs(5)).send().await {
                Ok(response) => match response.status() {
                    StatusCode::NOT_FOUND if confirmed == 0 => return Ok(None),
                    StatusCode::CREATED if size - confirmed <= CHUNK_SIZE as u64 => {
                        job.status
                            .meter
                            .lock()
                            .unwrap()
                            .add_bytes((size - confirmed) as usize);
                        return Ok(Some(true));
                    }
                    StatusCode::GONE => return Ok(Some(false)),
                    StatusCode::PRECONDITION_FAILED => {
                        return Err(
                            "The receiver no longer has this transfer. Send the files again."
                                .into(),
                        )
                    }
                    StatusCode::OK => {
                        let offset: u64 = wire::small_json(response).await?;
                        if offset < confirmed
                            || offset > size
                            || offset - confirmed > CHUNK_SIZE as u64
                        {
                            return Err(
                                "The receiver returned an invalid transfer checkpoint.".into()
                            );
                        }
                        job.status
                            .meter
                            .lock()
                            .unwrap()
                            .add_bytes((offset - confirmed) as usize);
                        confirmed = offset;
                        reconnect = false;
                    }
                    _ => return Err("The receiver could not resume this file.".into()),
                },
                Err(_) => {}
            }
            if reconnect {
                if Instant::now() >= deadline {
                    return Err(
                        "The connection did not return within two minutes. Send the files again."
                            .into(),
                    );
                }
                if waiting.is_none() {
                    job.status.meter.lock().unwrap().begin_reconnect();
                    waiting = Some(Reconnecting(job));
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        }
        if waiting.take().is_some() {
            file = draft.open().await?;
        }
        file.seek(SeekFrom::Start(confirmed))
            .await
            .map_err(|error| error.to_string())?;
        let mut bytes = vec![0; (size - confirmed).min(CHUNK_SIZE as u64) as usize];
        file.read_exact(&mut bytes)
            .await
            .map_err(|error| error.to_string())?;
        let length = bytes.len();
        if confirmed + length as u64 == size {
            draft.validate_open(&file).await?;
        }
        let digest = STANDARD.encode(Sha256::digest(&bytes));
        let response = client
            .put(url)
            .timeout(Duration::from_secs(30))
            .header("airpeer-offset", confirmed)
            .header("airpeer-sha256", digest)
            .body(bytes)
            .send()
            .await;
        match response.map(|response| response.status()) {
            Ok(status @ (StatusCode::CREATED | StatusCode::NO_CONTENT)) => {
                confirmed += length as u64;
                if (status == StatusCode::CREATED) != (confirmed == size) {
                    return Err("The receiver returned an invalid chunk receipt.".into());
                }
                let mut meter = job.status.meter.lock().unwrap();
                meter.add_bytes(length);
                if status == StatusCode::CREATED {
                    return Ok(Some(true));
                }
                deadline = Instant::now() + wire::RESUME_WINDOW;
            }
            Ok(StatusCode::GONE) => return Ok(Some(false)),
            Ok(StatusCode::PRECONDITION_FAILED) => {
                return Err(
                    "The receiver no longer has this transfer. Send the files again.".into(),
                )
            }
            Err(_) | Ok(StatusCode::TOO_MANY_REQUESTS | StatusCode::REQUEST_TIMEOUT) => {
                if Instant::now() >= deadline {
                    return Err(
                        "The connection did not return within two minutes. Send the files again."
                            .into(),
                    );
                }
                reconnect = true;
                job.status.meter.lock().unwrap().begin_reconnect();
                waiting = Some(Reconnecting(job));
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            Ok(status) => {
                return Err(format!(
                    "The receiver could not save a verified chunk ({status})."
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::{
        batch::{Batch, FileSpec},
        tls, Incoming, Offer,
    };

    #[tokio::test]
    async fn rejects_unknown_ticket_before_reading_the_body() {
        let mut headers = HeaderMap::new();
        headers.insert("airpeer-offset", "0".parse().unwrap());
        headers.insert("airpeer-sha256", "unused".parse().unwrap());
        let body =
            Body::from_stream(futures_util::stream::pending::<Result<Bytes, std::io::Error>>());
        let response = tokio::time::timeout(
            Duration::from_secs(1),
            chunk(
                State(Transfers::default()),
                Path((Uuid::new_v4(), 0)),
                headers,
                body,
            ),
        )
        .await
        .unwrap();
        assert_eq!(response, Err(StatusCode::PRECONDITION_FAILED));
    }

    #[tokio::test]
    #[ignore = "requires loopback TCP"]
    async fn reconnects_at_verified_checkpoint_and_saves_once() {
        let receiver = Transfers::default();
        let (port, pin) = receiver.listen("Receiver".into()).await.unwrap();
        let folder = tempfile::tempdir().unwrap();
        let destination = folder.path().join("received.bin");
        let source = folder.path().join("source.bin");
        let mut content = vec![0x62; CHUNK_SIZE];
        content.extend_from_slice(b"final chunk");
        std::fs::write(&source, &content).unwrap();
        let ticket = Uuid::new_v4();
        receiver.0.lock().unwrap().incoming = Some(Incoming::Active(Batch::new(
            Offer {
                id: Uuid::new_v4(),
                sender: "Paired sender".into(),
                filename: "received.bin".into(),
                size: content.len() as u64,
                files: vec![FileSpec {
                    filename: "received.bin".into(),
                    size: content.len() as u64,
                }],
                sender_verified: true,
                can_remember: false,
            },
            ticket,
            vec![destination.clone()],
        )));
        let url = format!("https://127.0.0.1:{port}/v2/resume/{ticket}/0");
        let first = &content[..CHUNK_SIZE];
        let client = tls::client(&pin).unwrap();
        for (digest, expected) in [
            ("invalid".to_string(), StatusCode::UNPROCESSABLE_ENTITY),
            (
                STANDARD.encode(Sha256::digest(first)),
                StatusCode::NO_CONTENT,
            ),
        ] {
            let response = client
                .put(&url)
                .header("airpeer-offset", 0)
                .header("airpeer-sha256", digest)
                .body(first.to_vec())
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
        }
        let incomplete = &content[CHUNK_SIZE..CHUNK_SIZE + 1];
        let response = client
            .put(&url)
            .header("airpeer-offset", CHUNK_SIZE)
            .header(
                "airpeer-sha256",
                STANDARD.encode(Sha256::digest(incomplete)),
            )
            .body(incomplete.to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        drop(client);
        assert!(!destination.exists());
        let sender = Transfers::default();
        let draft = Draft::prepare(source, Uuid::new_v4()).await.unwrap();
        let job = sender.begin_send(
            Uuid::new_v4(),
            std::slice::from_ref(&draft),
            "Receiver".into(),
        );
        let client = tls::client(&pin).unwrap();
        assert_eq!(send(&client, &url, &draft, &job).await.unwrap(), Some(true));
        assert_eq!(std::fs::read(&destination).unwrap(), content);
        assert_eq!(
            client.get(url).send().await.unwrap().status(),
            StatusCode::CREATED
        );
        assert_eq!(receiver.history().entries.len(), 1);
    }
}
