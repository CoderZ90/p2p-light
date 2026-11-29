use super::{history, pair, tls, Draft, Incoming, Notice, Offer, Transfers};
use crate::discovery::TransferPeer;
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path, State},
    http::StatusCode,
    routing::{post, put},
    Json, Router,
};
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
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
pub(super) const FILE_LIMIT: u64 = 1 << 40;

pub(super) async fn small_json<T: DeserializeOwned>(
    mut response: reqwest::Response,
) -> Result<T, String> {
    let mut data = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Could not read the receiver’s response.")?
    {
        if data.len() + chunk.len() > 2048 {
            return Err("The receiver returned an oversized response.".into());
        }
        data.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&data).map_err(|_| "The receiver returned an invalid response.".into())
}

#[derive(Serialize, Deserialize)]
struct Metadata {
    sender: String,
    filename: String,
    size: u64,
}

#[derive(Serialize, Deserialize)]
struct AuthorizedOffer {
    challenge: Uuid,
    proof: [u8; 32],
    metadata: Metadata,
}

pub(super) fn router(service: Transfers) -> Router {
    Router::new()
        .route("/v2/pair", post(pair::pair))
        .route("/v2/offer", post(offer))
        .route("/v2/upload/{ticket}", put(upload))
        .layer(DefaultBodyLimit::max(2048))
        .with_state(service)
}

pub(super) fn valid_filename(name: &str) -> bool {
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
    Json(AuthorizedOffer {
        challenge,
        proof,
        metadata,
    }): Json<AuthorizedOffer>,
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
        if !state.pairing.confirm(challenge, &proof) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        state.expire_offer();
        if state.incoming.is_some() {
            return Err(StatusCode::CONFLICT);
        }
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
    entry: Option<history::Entry>,
}

impl Drop for ReceiveJob {
    fn drop(&mut self) {
        let mut state = self.service.0.lock().unwrap();
        state.incoming = None;
        let error = self.entry.is_none();
        if let Some(entry) = self.entry.take() {
            state.history.record(entry);
        }
        state.notice = Some(Notice::new(std::mem::take(&mut self.notice), error));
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
        entry: None,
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
    let recipient = service.0.lock().unwrap().local_name.clone();
    job.entry = Some(history::Entry::new(
        offer.filename,
        offer.size,
        offer.sender,
        recipient,
        history::Direction::Received,
    ));
    Ok(StatusCode::CREATED)
}

pub async fn send(
    peer: &TransferPeer,
    code: &str,
    sender: String,
    draft: &Draft,
) -> Result<(), String> {
    let client = tls::client(&peer.fingerprint)?;
    let file = draft.open().await?;
    let size = draft.preview.size;
    let base = format!("https://{}/v2", peer.address);
    let (challenge, proof) = pair::connect(&client, &base, &peer.fingerprint, code).await?;
    let response = client
        .post(format!("{base}/offer"))
        .timeout(OFFER_TIMEOUT + Duration::from_secs(10))
        .json(&AuthorizedOffer {
            challenge,
            proof,
            metadata: Metadata {
                sender,
                filename: draft.preview.filename.clone(),
                size,
            },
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
        StatusCode::UNAUTHORIZED => {
            return Err("The device code expired. Ask the receiver for a fresh one.".into())
        }
        StatusCode::CONFLICT => {
            return Err("The receiving device is busy. Try again shortly.".into())
        }
        status => return Err(format!("The receiver rejected the request ({status}).")),
    }
    let ticket: Uuid = small_json(response).await?;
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
        use std::net::SocketAddr;
        let service = Transfers::default();
        let (port, fingerprint) = service.listen("Receiver".into()).await.unwrap();
        let peer = TransferPeer {
            name: "Receiver".into(),
            address: SocketAddr::from(([127, 0, 0, 1], port)),
            fingerprint,
        };
        let code = service.share_code().unwrap();
        assert_eq!(code.len(), 6);
        assert!(service.check_send_code(&code).is_err());
        let wrong_code = if code == "000000" { "000001" } else { "000000" };
        let dir = tempfile::tempdir().unwrap();
        service.load_history(dir.path());
        let source = dir.path().join("source.bin");
        let saved = dir.path().join("saved.bin");
        let blob = vec![42u8; 2 * 1024 * 1024];
        tokio::fs::write(&source, &blob).await.unwrap();
        let draft = Draft::prepare(source, Uuid::new_v4()).await.unwrap();
        assert!(service.snapshot().offer.is_none());
        assert!(send(&peer, wrong_code, "Test PC".into(), &draft)
            .await
            .unwrap_err()
            .contains("does not match"));
        assert!(service.snapshot().offer.is_none());

        let client = tls::client(&peer.fingerprint).unwrap();
        let unsolicited = client
            .put(format!(
                "https://{}/v2/upload/{}",
                peer.address,
                Uuid::new_v4()
            ))
            .body("unsolicited")
            .send()
            .await
            .unwrap();
        assert_eq!(unsolicited.status(), StatusCode::FORBIDDEN);
        let forged = client
            .post(format!("https://{}/v2/offer", peer.address))
            .json(&AuthorizedOffer {
                challenge: Uuid::new_v4(),
                proof: [0; 32],
                metadata: Metadata {
                    sender: "Test PC".into(),
                    filename: "forged.txt".into(),
                    size: 1,
                },
            })
            .send()
            .await
            .unwrap();
        assert_eq!(forged.status(), StatusCode::UNAUTHORIZED);

        tokio::time::sleep(Duration::from_millis(1050)).await;
        let declining = async {
            service
                .decide(wait_for_offer(&service).await.id, None)
                .unwrap();
        };
        let (declined, ()) = tokio::join!(send(&peer, &code, "Test PC".into(), &draft), declining);
        assert!(declined.unwrap_err().contains("declined"));
        assert!(!saved.exists());

        tokio::time::sleep(Duration::from_millis(1050)).await;
        let approving = async {
            let offer = wait_for_offer(&service).await;
            assert_eq!(offer.size, blob.len() as u64);
            assert!(!saved.exists());
            let existing = dir.path().join("existing.bin");
            tokio::fs::write(&existing, b"keep me").await.unwrap();
            assert!(service.decide(offer.id, Some(existing.clone())).is_err());
            service.decide(offer.id, Some(saved.clone())).unwrap();
            assert_eq!(tokio::fs::read(existing).await.unwrap(), b"keep me");
        };
        let (sent, ()) = tokio::join!(send(&peer, &code, "Test PC".into(), &draft), approving);
        sent.unwrap();
        assert_eq!(tokio::fs::read(saved).await.unwrap(), blob);
        assert_eq!(service.snapshot().notice.unwrap().text, "Saved source.bin.");
        let restored = history::History::load(dir.path());
        let entries = serde_json::to_value(restored.entries()).unwrap();
        assert_eq!(entries[0]["filename"], "source.bin");
        assert_eq!(entries[0]["from"], "Test PC");
        assert_eq!(entries[0]["to"], "Receiver");
    }
}
