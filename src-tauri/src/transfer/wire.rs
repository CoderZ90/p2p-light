use super::{tls, Incoming, Offer, Transfers};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path, State},
    http::StatusCode,
    routing::{post, put},
    Json, Router,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::{
    net::SocketAddr,
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncWriteExt},
    sync::oneshot,
    time::timeout,
};
use tokio_util::io::ReaderStream;
use uuid::Uuid;

const OFFER_TIMEOUT: Duration = Duration::from_secs(90);
pub(super) const START_TIMEOUT: Duration = Duration::from_secs(20);
const CHUNK_TIMEOUT: Duration = Duration::from_secs(30);
const FILE_LIMIT: u64 = 1 << 40;

#[derive(Serialize, Deserialize)]
struct Metadata {
    sender: String,
    filename: String,
    size: u64,
}

pub(super) fn router(service: Transfers) -> Router {
    Router::new()
        .route("/v1/offer", post(offer))
        .route("/v1/upload/{ticket}", put(upload))
        .layer(DefaultBodyLimit::max(2048))
        .with_state(service)
}

fn valid_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

async fn offer(
    State(service): State<Transfers>,
    Json(metadata): Json<Metadata>,
) -> Result<Json<Uuid>, StatusCode> {
    if !valid_filename(&metadata.filename)
        || !crate::discovery::protocol::valid_name(&metadata.sender)
        || metadata.size > FILE_LIMIT
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let id = Uuid::new_v4();
    let (decision, answer) = oneshot::channel();
    {
        let mut state = service.0.lock().unwrap();
        state.expire_offer();
        if state.incoming.is_some() {
            return Err(StatusCode::CONFLICT);
        }
        state.notice = None;
        state.incoming = Some(Incoming::Pending {
            offer: Offer {
                id,
                sender: metadata.sender,
                filename: metadata.filename,
                size: metadata.size,
            },
            decision,
        });
    }
    match timeout(OFFER_TIMEOUT, answer).await {
        Ok(Ok(Some(ticket))) => Ok(Json(ticket)),
        Ok(_) => Err(StatusCode::FORBIDDEN),
        Err(_) => {
            let _ = service.decide(id, None);
            Err(StatusCode::REQUEST_TIMEOUT)
        }
    }
}

struct ReceiveJob {
    service: Transfers,
    notice: String,
}

impl Drop for ReceiveJob {
    fn drop(&mut self) {
        let mut state = self.service.0.lock().unwrap();
        state.incoming = None;
        state.notice = Some(std::mem::take(&mut self.notice));
    }
}

async fn upload(
    State(service): State<Transfers>,
    Path(ticket): Path<Uuid>,
    body: Body,
) -> Result<StatusCode, StatusCode> {
    let (offer, destination) = {
        let mut state = service.0.lock().unwrap();
        if !matches!(&state.incoming, Some(Incoming::Ready { ticket: expected, deadline, .. })
            if *expected == ticket && *deadline > Instant::now())
        {
            return Err(StatusCode::FORBIDDEN);
        }
        let Some(Incoming::Ready {
            offer, destination, ..
        }) = state.incoming.take()
        else {
            unreachable!();
        };
        state.incoming = Some(Incoming::Writing {
            offer: offer.clone(),
            received: 0,
        });
        (offer, destination)
    };
    let mut job = ReceiveJob {
        service: service.clone(),
        notice: format!("Could not save {}.", offer.filename),
    };
    let folder = destination
        .parent()
        .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
    let staged =
        tempfile::NamedTempFile::new_in(folder).map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    let mut file = File::from_std(
        staged
            .reopen()
            .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?,
    );
    let mut stream = body.into_data_stream();
    let mut written = 0_u64;
    while let Some(frame) = timeout(CHUNK_TIMEOUT, stream.next())
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
    {
        let bytes = frame.map_err(|_| StatusCode::BAD_REQUEST)?;
        written = written.saturating_add(bytes.len() as u64);
        if written > offer.size {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        file.write_all(&bytes)
            .await
            .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
        if let Some(Incoming::Writing { received, .. }) = &mut service.0.lock().unwrap().incoming {
            *received = written;
        }
    }
    if written != offer.size {
        return Err(StatusCode::BAD_REQUEST);
    }
    file.sync_all()
        .await
        .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    file.into_std().await;
    staged.persist_noclobber(&destination).map_err(|error| {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            job.notice = format!(
                "Could not save {}. A file already exists at that location.",
                offer.filename
            );
            StatusCode::CONFLICT
        } else {
            StatusCode::INSUFFICIENT_STORAGE
        }
    })?;
    job.notice = format!("Saved {}.", offer.filename);
    Ok(StatusCode::CREATED)
}

pub async fn send(
    peer: SocketAddr,
    code: &str,
    sender: String,
    path: PathBuf,
) -> Result<(), String> {
    let client = tls::client(code)?;
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| valid_filename(name))
        .ok_or("Choose a file with a name supported on Windows and Linux.")?
        .to_owned();
    if !tokio::fs::metadata(&path)
        .await
        .map_err(|err| err.to_string())?
        .is_file()
    {
        return Err("Choose a regular file.".into());
    }
    let file = File::open(&path).await.map_err(|err| err.to_string())?;
    let size = file.metadata().await.map_err(|err| err.to_string())?.len();
    if size > FILE_LIMIT {
        return Err("This file is larger than 1 TiB.".into());
    }
    let base = format!("https://{peer}/v1");
    let response = client
        .post(format!("{base}/offer"))
        .timeout(OFFER_TIMEOUT + Duration::from_secs(10))
        .json(&Metadata {
            sender,
            filename,
            size,
        })
        .send()
        .await
        .map_err(|_| {
            "Could not reach or verify the receiving device. Check its receive code and connection."
        })?;
    match response.status() {
        StatusCode::OK => {}
        StatusCode::REQUEST_TIMEOUT => return Err("The receiver did not respond in time.".into()),
        StatusCode::FORBIDDEN => return Err("The receiver declined the transfer.".into()),
        StatusCode::CONFLICT => {
            return Err("The receiving device is busy. Try again shortly.".into())
        }
        status => return Err(format!("The receiver rejected the request ({status}).")),
    }
    let ticket = response
        .json::<Uuid>()
        .await
        .map_err(|_| "The receiver returned an invalid transfer ticket.")?;
    let stream = ReaderStream::new(file.take(size));
    let response = client
        .put(format!("{base}/upload/{ticket}"))
        .timeout(Duration::from_secs(60 * 60))
        .header(reqwest::header::CONTENT_LENGTH, size)
        .body(reqwest::Body::wrap_stream(stream))
        .send()
        .await
        .map_err(|_| "Connection lost while sending the file.")?;
    match response.status() {
        StatusCode::CREATED => Ok(()),
        StatusCode::CONFLICT => {
            Err("A file already exists at the receiver’s chosen location.".into())
        }
        status => Err(format!("The receiver could not save the file ({status}).")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn wait_for_offer(service: &Transfers) -> Offer {
        timeout(Duration::from_secs(5), async {
            loop {
                if let Some(offer) = service.snapshot().offer {
                    return offer;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("receiver should see the offer")
    }

    #[test]
    fn rejects_path_like_filenames() {
        for name in ["", "../file", "dir\\file", "file:stream", "file.", "file\n"] {
            assert!(!valid_filename(name));
        }
        assert!(valid_filename("report 2026.pdf"));
    }

    #[tokio::test]
    #[ignore = "requires loopback TCP"]
    async fn tls_code_consent_and_streaming() {
        let service = Transfers::default();
        let port = service.listen().await.unwrap();
        let address = SocketAddr::from(([127, 0, 0, 1], port));
        let code = service.snapshot().code.unwrap();
        let wrong_code = if code == "0".repeat(32) {
            "1".repeat(32)
        } else {
            "0".repeat(32)
        };
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let saved = dir.path().join("saved.bin");
        let blob = vec![42u8; 2 * 1024 * 1024];
        tokio::fs::write(&source, &blob).await.unwrap();

        assert!(send(address, &wrong_code, "Test PC".into(), source.clone())
            .await
            .is_err());
        assert!(service.snapshot().offer.is_none());
        let client = tls::client(&code).unwrap();
        let unsolicited = client
            .put(format!("https://{address}/v1/upload/{}", Uuid::new_v4()))
            .body("unsolicited")
            .send()
            .await
            .unwrap();
        assert_eq!(unsolicited.status(), StatusCode::FORBIDDEN);
        let declined = tokio::spawn({
            let (code, source) = (code.clone(), source.clone());
            async move { send(address, &code, "Test PC".into(), source).await }
        });
        service
            .decide(wait_for_offer(&service).await.id, None)
            .unwrap();
        assert!(declined.await.unwrap().unwrap_err().contains("declined"));
        assert!(!saved.exists());

        let sending =
            tokio::spawn(async move { send(address, &code, "Test PC".into(), source).await });
        let offer = wait_for_offer(&service).await;
        assert_eq!(offer.size, blob.len() as u64);
        assert!(!saved.exists());
        let existing = dir.path().join("existing.bin");
        tokio::fs::write(&existing, b"keep me").await.unwrap();
        assert!(service.decide(offer.id, Some(existing.clone())).is_err());
        service.decide(offer.id, Some(saved.clone())).unwrap();
        sending.await.unwrap().unwrap();
        assert_eq!(tokio::fs::read(saved).await.unwrap(), blob);
        assert_eq!(tokio::fs::read(existing).await.unwrap(), b"keep me");
        assert_eq!(
            service.snapshot().notice.as_deref(),
            Some("Saved source.bin.")
        );
    }
}
