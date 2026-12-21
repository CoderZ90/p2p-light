use super::{batch::FileState, destination, wire, Draft, SendJob, Transfers};
use axum::{
    body::{to_bytes, Body, Bytes},
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{put, MethodRouter},
    Extension, Json,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};
use std::{
    io::{Seek, SeekFrom, Write},
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use uuid::Uuid;

const LEGACY_CHUNK_SIZE: usize = 1024 * 1024;
const SUPPORTED_LARGE_CHUNK_SIZES: [usize; 2] = [4 * LEGACY_CHUNK_SIZE, 8 * LEGACY_CHUNK_SIZE];
const PREFERRED_CHUNK_SIZE: usize = 8 * LEGACY_CHUNK_SIZE;
const CHUNK_SIZE_HEADER: &str = "airpeer-resume-chunk-size";
static CHUNK_BUFFERS: tokio::sync::Semaphore =
    tokio::sync::Semaphore::const_new(super::batch::PARALLEL_FILES);

struct Reconnecting<'a>(&'a SendJob);

#[derive(Clone, Copy)]
struct ChunkSize(usize);

pub(super) fn route() -> MethodRouter<Transfers> {
    route_with_chunk_size(PREFERRED_CHUNK_SIZE)
}

fn route_with_chunk_size(size: usize) -> MethodRouter<Transfers> {
    put(chunk).get(offset).layer(Extension(ChunkSize(size)))
}

impl Drop for Reconnecting<'_> {
    fn drop(&mut self) {
        self.0.status.meter.lock().unwrap().end_reconnect();
    }
}

async fn offset(
    State(service): State<Transfers>,
    Path((ticket, index)): Path<(Uuid, usize)>,
    Extension(ChunkSize(chunk_size)): Extension<ChunkSize>,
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
                        let offset = slot.checkpoint.as_ref().map_or(0, |(_, offset)| *offset);
                        let mut response = Json(offset).into_response();
                        if chunk_size > LEGACY_CHUNK_SIZE {
                            response
                                .headers_mut()
                                .insert(CHUNK_SIZE_HEADER, chunk_size.into());
                        }
                        return response;
                    }
                    FileState::Writing => return StatusCode::TOO_MANY_REQUESTS.into_response(),
                    FileState::Failed => return StatusCode::CONFLICT.into_response(),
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

async fn chunk(
    State(service): State<Transfers>,
    Path((ticket, index)): Path<(Uuid, usize)>,
    Extension(ChunkSize(chunk_size)): Extension<ChunkSize>,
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
    let bytes = tokio::time::timeout(Duration::from_secs(30), to_bytes(body, chunk_size))
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    if digest.as_bytes() != STANDARD.encode(Sha256::digest(&bytes)).as_bytes() {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        write_chunk(
            service,
            ticket,
            index,
            start,
            bytes,
            chunk_size,
            write_staged_bytes,
        )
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
    chunk_size: usize,
    write: impl FnOnce(&mut std::fs::File, u64, &[u8], bool) -> std::io::Result<()>,
) -> Result<StatusCode, StatusCode> {
    let (destination, size, previous) = {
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
        if slot.state == FileState::Writing {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        let size = batch.offer.files[index].size;
        if slot.state != FileState::Waiting
            || start != slot.checkpoint.as_ref().map_or(0, |(_, offset)| *offset)
            || start > size
            || ![LEGACY_CHUNK_SIZE, chunk_size]
                .into_iter()
                .any(|limit| bytes.len() as u64 == (size - start).min(limit as u64))
        {
            return Err(StatusCode::CONFLICT);
        }
        slot.state = FileState::Writing;
        (slot.path.clone(), size, slot.checkpoint.take())
    };

    let end = start + bytes.len() as u64;
    let mut staged = previous.map(|(file, _)| file);
    let written = (|| {
        if staged.is_none() {
            let folder = destination
                .parent()
                .ok_or(std::io::ErrorKind::InvalidInput)?;
            staged = Some(tempfile::NamedTempFile::new_in(folder)?);
        }
        write(
            staged.as_mut().unwrap().as_file_mut(),
            start,
            &bytes,
            end == size,
        )
    })();

    // Recheck cancellation before acknowledging the chunk or publishing the file.
    let mut state = service.0.lock().unwrap();
    let batch = state.active_batch(ticket).ok_or(StatusCode::GONE)?;
    let slot = &mut batch.slots[index];
    slot.state = FileState::Waiting;
    if batch.cancel.is_cancelled() {
        state.finish_batch();
        return Err(StatusCode::GONE);
    }
    if written.is_err() {
        slot.checkpoint = staged.map(|file| (file, start));
        return Err(StatusCode::INSUFFICIENT_STORAGE);
    }
    let staged = staged.unwrap();
    if end == size {
        let destination = match destination::publish(staged, &destination, batch.keep_both) {
            Ok(path) => path,
            Err(error) => {
                slot.state = FileState::Failed;
                batch.error = Some(
                    "Could not publish the verified file at the receiver’s chosen location.".into(),
                );
                state.finish_batch();
                return Err(if error.kind() == std::io::ErrorKind::AlreadyExists {
                    StatusCode::CONFLICT
                } else {
                    StatusCode::INSUFFICIENT_STORAGE
                });
            }
        };
        batch.meter.start();
        batch.meter.add_bytes(bytes.len());
        state.save_entry(ticket, index, &destination);
        return Ok(StatusCode::CREATED);
    }
    slot.checkpoint = Some((staged, end));
    batch.meter.start();
    batch.meter.add_bytes(bytes.len());
    batch.deadline = Instant::now() + wire::RESUME_WINDOW;
    Ok(StatusCode::NO_CONTENT)
}

fn write_staged_bytes(
    file: &mut std::fs::File,
    start: u64,
    bytes: &[u8],
    final_chunk: bool,
) -> std::io::Result<()> {
    file.seek(SeekFrom::Start(start))?;
    file.write_all(bytes)?;
    if final_chunk {
        file.sync_all()?;
    }
    Ok(())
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
    let mut chunk_size = None;
    let mut use_legacy = false;
    loop {
        if reconnect {
            let previous_size = chunk_size.unwrap_or(LEGACY_CHUNK_SIZE) as u64;
            match client.get(url).timeout(Duration::from_secs(5)).send().await {
                Ok(response) => match response.status() {
                    StatusCode::NOT_FOUND if confirmed == 0 => return Ok(None),
                    StatusCode::CREATED if size - confirmed <= previous_size => {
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
                        let advertised_size = response
                            .headers()
                            .get(CHUNK_SIZE_HEADER)
                            .and_then(|value| value.to_str().ok())
                            .and_then(|value| value.parse().ok())
                            .filter(|size| SUPPORTED_LARGE_CHUNK_SIZES.contains(size))
                            .unwrap_or(LEGACY_CHUNK_SIZE);
                        let offset: u64 = wire::small_json(response).await?;
                        if offset < confirmed || offset > size || offset - confirmed > previous_size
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
                        if use_legacy {
                            chunk_size = Some(LEGACY_CHUNK_SIZE);
                        } else {
                            chunk_size.get_or_insert(advertised_size);
                        }
                        reconnect = false;
                    }
                    StatusCode::TOO_MANY_REQUESTS => {}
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
        let limit = chunk_size.unwrap_or(LEGACY_CHUNK_SIZE) as u64;
        let mut bytes = vec![0; (size - confirmed).min(limit) as usize];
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
        let response = response.map(|response| response.status());
        if matches!(&response, Ok(StatusCode::REQUEST_TIMEOUT))
            || response.as_ref().is_err_and(|error| error.is_timeout())
        {
            // Recover the last checkpoint at the old size before falling back on slow links.
            use_legacy = true;
        }
        match response {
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
    use axum::{middleware, Router};
    use axum_server::tls_rustls::RustlsConfig;
    use std::sync::Arc;

    const RESUME_PATH: &str = "/v2/resume/{ticket}/{index}";

    fn receiver_batch(receiver: &Transfers, destination: std::path::PathBuf, size: u64) -> Uuid {
        let ticket = Uuid::new_v4();
        let name = destination
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        let batch = Batch::new(
            Offer {
                id: Uuid::new_v4(),
                sender: "Paired sender".into(),
                filename: name.clone(),
                size,
                files: vec![FileSpec {
                    filename: name,
                    size,
                }],
                sender_verified: true,
                can_remember: false,
            },
            ticket,
            vec![destination],
        );
        receiver.0.lock().unwrap().incoming = Some(Incoming::Active(batch));
        ticket
    }

    fn test_listener(
        router: Router,
    ) -> (
        u16,
        reqwest::Client,
        axum_server::Handle<std::net::SocketAddr>,
    ) {
        let (pin, config) = tls::server(None).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = axum_server::Handle::new();
        let server =
            axum_server::from_tcp_rustls(listener, RustlsConfig::from_config(Arc::new(config)))
                .unwrap()
                .handle(handle.clone());
        tokio::spawn(server.serve(router.into_make_service()));
        (port, tls::client(&pin).unwrap(), handle)
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "opt-in throughput benchmark over loopback TCP"]
    async fn benchmark_chunk_sizes() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("source.bin");
        let size = 96 * LEGACY_CHUNK_SIZE;
        std::fs::write(&source, vec![0x62; size]).unwrap();
        let draft = Draft::prepare(source, Uuid::new_v4()).await.unwrap();
        let sender = Transfers::default();
        let sizes = [
            LEGACY_CHUNK_SIZE,
            4 * LEGACY_CHUNK_SIZE,
            8 * LEGACY_CHUNK_SIZE,
        ];
        for delay_ms in [0, 5] {
            let mut runs = [Vec::new(), Vec::new(), Vec::new()];
            for round in 0..4 {
                for step in 0..sizes.len() {
                    let index = (round + step) % sizes.len();
                    let receiver = Transfers::default();
                    let router = Router::new()
                        .route(RESUME_PATH, route_with_chunk_size(sizes[index]))
                        .layer(middleware::from_fn(
                            move |request: axum::extract::Request, next: middleware::Next| async move {
                                let upload = request.method() == axum::http::Method::PUT;
                                let response = next.run(request).await;
                                if upload && delay_ms > 0 {
                                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                                }
                                response
                            },
                        ))
                        .with_state(receiver.clone());
                    let (port, client, server) = test_listener(router);
                    let destination = folder.path().join("received.bin");
                    let ticket = receiver_batch(&receiver, destination.clone(), size as u64);
                    let job = sender.begin_send(
                        Uuid::new_v4(),
                        std::slice::from_ref(&draft),
                        "Receiver".into(),
                    );
                    let url = format!("https://127.0.0.1:{port}/v2/resume/{ticket}/0");
                    let start = Instant::now();
                    assert_eq!(send(&client, &url, &draft, &job).await.unwrap(), Some(true));
                    let speed = (size / LEGACY_CHUNK_SIZE) as f64 / start.elapsed().as_secs_f64();
                    assert_eq!(destination.metadata().unwrap().len(), size as u64);
                    std::fs::remove_file(destination).unwrap();
                    server.shutdown();
                    if round > 0 {
                        runs[index].push(speed);
                    }
                }
            }
            for (size, speeds) in sizes.into_iter().zip(&mut runs) {
                speeds.sort_by(f64::total_cmp);
                println!(
                    "{delay_ms} ms added acknowledgement delay, {} MiB chunks: {:.1} MiB/s median ({speeds:.1?})",
                    size / LEGACY_CHUNK_SIZE,
                    speeds[1],
                );
            }
        }
    }

    #[test]
    fn cancellation_stays_responsive_during_the_final_disk_write() {
        let receiver = Transfers::default();
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("file.txt");
        let id = Uuid::new_v4();
        let ticket = Uuid::new_v4();
        receiver.0.lock().unwrap().incoming = Some(Incoming::Active(Batch::new(
            Offer {
                id,
                sender: "Sender".into(),
                filename: "file.txt".into(),
                size: 1,
                files: vec![FileSpec {
                    filename: "file.txt".into(),
                    size: 1,
                }],
                sender_verified: true,
                can_remember: false,
            },
            ticket,
            vec![destination.clone()],
        )));
        let result = write_chunk(
            receiver.clone(),
            ticket,
            0,
            0,
            Bytes::from_static(b"a"),
            PREFERRED_CHUNK_SIZE,
            |file, start, bytes, final_chunk| {
                assert!(
                    receiver.0.try_lock().is_ok(),
                    "disk write held the transfer lock"
                );
                assert!(receiver.cancel_receive(id));
                write_staged_bytes(file, start, bytes, final_chunk)
            },
        );
        assert_eq!(result, Err(StatusCode::GONE));
        assert!(!destination.exists());
        assert!(receiver.0.lock().unwrap().incoming.is_none());
        assert!(receiver.0.lock().unwrap().ticket_canceled(ticket));
    }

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
                Extension(ChunkSize(PREFERRED_CHUNK_SIZE)),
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
    async fn sender_recovers_when_tcp_disconnects_before_the_chunk_receipt() {
        use tokio::{
            net::{TcpListener, TcpStream},
            sync::oneshot,
        };

        for chunk_size in [LEGACY_CHUNK_SIZE, PREFERRED_CHUNK_SIZE] {
            let folder = tempfile::tempdir().unwrap();
            let source = folder.path().join("source.bin");
            let destination = folder.path().join("received.bin");
            let mut content = vec![0x62; 2 * PREFERRED_CHUNK_SIZE];
            content.extend_from_slice(b"final chunk");
            std::fs::write(&source, &content).unwrap();

            let receiver = Transfers::default();
            let ticket = receiver_batch(&receiver, destination.clone(), content.len() as u64);
            let (drop_connection, disconnect) = oneshot::channel();
            let drop_connection = Arc::new(std::sync::Mutex::new(Some(drop_connection)));
            let router = Router::new()
                .route(RESUME_PATH, route_with_chunk_size(chunk_size))
                .layer(middleware::from_fn(
                    move |request: axum::extract::Request, next: middleware::Next| {
                        let drop_connection = drop_connection.clone();
                        async move {
                            let bytes = request
                                .headers()
                                .get(axum::http::header::CONTENT_LENGTH)
                                .and_then(|value| value.to_str().ok())
                                .and_then(|value| value.parse::<usize>().ok());
                            let response = next.run(request).await;
                            if response.status() == StatusCode::NO_CONTENT {
                                let drop_connection = drop_connection.lock().unwrap().take();
                                if let Some(drop_connection) = drop_connection {
                                    assert_eq!(bytes, Some(chunk_size));
                                    drop_connection.send(()).unwrap();
                                    // The receiver saved this checkpoint, but its receipt never leaves.
                                    return std::future::pending::<Response>().await;
                                }
                            }
                            response
                        }
                    },
                ))
                .with_state(receiver.clone());
            let (port, client, server) = test_listener(router);
            let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let proxy_port = proxy.local_addr().unwrap().port();
            let proxy_task = tokio::spawn(async move {
                {
                    let (mut downstream, _) = proxy.accept().await.unwrap();
                    let mut upstream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut downstream, &mut upstream) => {
                            panic!("connection closed before the checkpoint was saved")
                        }
                        outcome = disconnect => outcome.unwrap(),
                    }
                }
                let (mut downstream, _) = proxy.accept().await.unwrap();
                let mut upstream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut downstream, &mut upstream).await;
            });

            let sender = Transfers::default();
            let draft = Draft::prepare(source, Uuid::new_v4()).await.unwrap();
            let job = sender.begin_send(
                Uuid::new_v4(),
                std::slice::from_ref(&draft),
                "Receiver".into(),
            );
            let url = format!("https://127.0.0.1:{proxy_port}/v2/resume/{ticket}/0");
            let result =
                tokio::time::timeout(Duration::from_secs(15), send(&client, &url, &draft, &job))
                    .await
                    .unwrap()
                    .unwrap();
            assert_eq!(result, Some(true));
            assert_eq!(std::fs::read(&destination).unwrap(), content);
            assert_eq!(receiver.history().entries.len(), 1);
            proxy_task.abort();
            server.shutdown();
        }
    }

    #[tokio::test]
    #[ignore = "requires loopback TCP"]
    async fn reconnects_at_verified_checkpoint_and_saves_once() {
        let receiver = Transfers::default();
        let (port, pin) = receiver.listen("Receiver".into()).await.unwrap();
        let folder = tempfile::tempdir().unwrap();
        let destination = folder.path().join("received.bin");
        let source = folder.path().join("source.bin");
        let mut content = vec![0x62; LEGACY_CHUNK_SIZE];
        content.extend_from_slice(b"final chunk");
        std::fs::write(&source, &content).unwrap();
        let ticket = Uuid::new_v4();
        let mut batch = Batch::new(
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
        );
        batch.keep_both = true;
        receiver.0.lock().unwrap().incoming = Some(Incoming::Active(batch));
        let url = format!("https://127.0.0.1:{port}/v2/resume/{ticket}/0");
        let first = &content[..LEGACY_CHUNK_SIZE];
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
        let incomplete = &content[LEGACY_CHUNK_SIZE..LEGACY_CHUNK_SIZE + 1];
        let response = client
            .put(&url)
            .header("airpeer-offset", LEGACY_CHUNK_SIZE)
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
        std::fs::write(&destination, b"existing file").unwrap();
        let sender = Transfers::default();
        let draft = Draft::prepare(source, Uuid::new_v4()).await.unwrap();
        let job = sender.begin_send(
            Uuid::new_v4(),
            std::slice::from_ref(&draft),
            "Receiver".into(),
        );
        let client = tls::client(&pin).unwrap();
        assert_eq!(send(&client, &url, &draft, &job).await.unwrap(), Some(true));
        assert_eq!(std::fs::read(&destination).unwrap(), b"existing file");
        assert_eq!(
            std::fs::read(folder.path().join("received (1).bin")).unwrap(),
            content
        );
        assert_eq!(
            client.get(url).send().await.unwrap().status(),
            StatusCode::CREATED
        );
        assert_eq!(receiver.history().entries.len(), 1);
    }
}
