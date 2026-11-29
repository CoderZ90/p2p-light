use super::{
    history, pair, tls, trust, Draft, Incoming, Meter, Notice, Offer, SendJob, SendResult,
    Transfers,
};
use crate::discovery::{protocol::Device, TransferPeer};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path, State},
    http::StatusCode,
    routing::{delete, post, put},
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
use tokio_util::sync::CancellationToken;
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remember_sender: Option<Uuid>,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub(super) enum Acceptance {
    Once(Uuid),
    Remembered { ticket: Uuid },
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
        .route(
            "/v2/offer/{challenge}",
            delete(cancel_offer).get(offer_outcome),
        )
        .route("/v2/upload/{ticket}", put(upload))
        .layer(DefaultBodyLimit::max(2048))
        .with_state(service)
}

pub(super) fn valid_filename(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    !name.is_empty()
        && !reserved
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
) -> Result<Json<Acceptance>, StatusCode> {
    if !valid_filename(&metadata.filename)
        || !crate::discovery::protocol::valid_name(&metadata.sender)
        || metadata.size > FILE_LIMIT
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    // The pairing challenge is a private, unguessable handle shared over TLS.
    let id = challenge;
    let (decision, answer) = oneshot::channel();
    {
        let mut state = service.0.lock().unwrap();
        let auth = state
            .pairing
            .confirm(challenge, &proof)
            .ok_or(StatusCode::UNAUTHORIZED)?;
        let (sender, grant, sender_verified) = match auth {
            pair::Auth::Code(secret) => {
                let grant = metadata
                    .remember_sender
                    .filter(|id| !id.is_nil() && state.trust.available())
                    .map(|id| (id, secret));
                (metadata.sender, grant, false)
            }
            pair::Auth::Remembered(id, secret) => {
                let peer = state
                    .trust
                    .inbound(id)
                    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
                    .filter(|peer| peer.secret == secret)
                    .ok_or(StatusCode::UNAUTHORIZED)?;
                (peer.name, None, true)
            }
        };
        state.expire_offer();
        if state.incoming.is_some() {
            return Err(StatusCode::CONFLICT);
        }
        state.incoming = Some(Incoming::Pending {
            offer: Offer {
                id,
                sender,
                filename: metadata.filename,
                size: metadata.size,
                sender_verified,
                can_remember: grant.is_some(),
            },
            decision,
            grant,
        });
    }
    match timeout(OFFER_TIMEOUT, answer).await {
        Ok(Ok(Some(ticket))) => Ok(Json(ticket)),
        Ok(_) => Err(StatusCode::FORBIDDEN),
        Err(_) => {
            let _ = service.decide(id, None, false);
            Err(StatusCode::REQUEST_TIMEOUT)
        }
    }
}

async fn cancel_offer(State(service): State<Transfers>, Path(id): Path<Uuid>) -> StatusCode {
    let mut state = service.0.lock().unwrap();
    if state.last_received == Some(id) {
        StatusCode::CONFLICT
    } else if state.last_canceled == Some(id)
        || state.pairing.discard(id)
        || state.cancel_incoming(id)
    {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

async fn offer_outcome(State(service): State<Transfers>, Path(id): Path<Uuid>) -> StatusCode {
    let state = service.0.lock().unwrap();
    if state.last_received == Some(id) {
        StatusCode::CREATED
    } else if state.last_canceled == Some(id) {
        StatusCode::GONE
    } else {
        StatusCode::NOT_FOUND
    }
}

struct ReceiveJob {
    service: Transfers,
    cancel: CancellationToken,
    filename: String,
    notice: String,
    committed: bool,
}

impl Drop for ReceiveJob {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        let mut state = self.service.0.lock().unwrap();
        state.incoming = None;
        state.notice = Some(if self.cancel.is_cancelled() {
            Notice::new(format!("Canceled receiving {}.", self.filename), false)
        } else {
            Notice::new(std::mem::take(&mut self.notice), true)
        });
    }
}

async fn upload(
    State(service): State<Transfers>,
    Path(ticket): Path<Uuid>,
    body: Body,
) -> Result<StatusCode, StatusCode> {
    let cancel = CancellationToken::new();
    let (offer, destination) = {
        let mut state = service.0.lock().unwrap();
        if state.last_canceled_ticket == Some(ticket) {
            return Err(StatusCode::GONE);
        }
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
        let mut meter = Meter::default();
        meter.start();
        state.incoming = Some(Incoming::Writing {
            offer: offer.clone(),
            meter,
            cancel: cancel.clone(),
        });
        (offer, destination)
    };
    let mut job = ReceiveJob {
        service: service.clone(),
        cancel: cancel.clone(),
        filename: offer.filename.clone(),
        notice: format!("Could not save {}.", offer.filename),
        committed: false,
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
    loop {
        let frame = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(StatusCode::GONE),
            frame = timeout(CHUNK_TIMEOUT, stream.next()) => frame.map_err(|_| StatusCode::REQUEST_TIMEOUT)?,
        };
        let Some(frame) = frame else { break };
        let bytes = frame.map_err(|_| StatusCode::BAD_REQUEST)?;
        written = written.saturating_add(bytes.len() as u64);
        if written > offer.size {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        file.write_all(&bytes)
            .await
            .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
        if let Some(Incoming::Writing { meter, .. }) = &mut service.0.lock().unwrap().incoming {
            meter.add_bytes(bytes.len());
        }
    }
    if written != offer.size {
        return Err(StatusCode::BAD_REQUEST);
    }
    file.sync_all()
        .await
        .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    file.into_std().await;
    // Serialize the final rename against cancellation so only one can win.
    let mut state = service.0.lock().unwrap();
    if cancel.is_cancelled() {
        return Err(StatusCode::GONE);
    }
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
    let recipient = state.local_name.clone();
    state.notice = Some(Notice::new(format!("Saved {}.", offer.filename), false));
    state.history.record(history::Entry::new(
        offer.filename,
        offer.size,
        offer.sender,
        recipient,
        history::Direction::Received,
    ));
    state.last_received = Some(offer.id);
    state.incoming = None;
    job.committed = true;
    Ok(StatusCode::CREATED)
}

pub async fn send(
    peer: &TransferPeer,
    code: Option<&str>,
    remember: bool,
    sender: &Device,
    draft: &Draft,
    job: &SendJob,
) -> Result<SendResult, String> {
    let saved = job
        .service
        .0
        .lock()
        .unwrap()
        .trust
        .outbound(peer.id)
        .map_err(|_| "Could not read the saved pairing. Forget the device and pair again.")?;
    let credential = if let Some(trust) = &saved {
        if trust.fingerprint != peer.fingerprint {
            return Err("The receiving device’s identity changed. Verify it in person before forgetting and pairing again.".into());
        }
        pair::Credential::Remembered(sender.id, &trust.secret)
    } else {
        let code = code.ok_or("Enter the receiving device’s six-digit code.")?;
        job.service.check_send_code(code)?;
        pair::Credential::Code(code)
    };
    let pin = saved.as_ref().map_or(peer.fingerprint.as_str(), |trust| {
        trust.fingerprint.as_str()
    });
    let client = tls::client(pin)?;
    let file = draft.open().await?;
    let size = draft.preview.size;
    let base = format!("https://{}/v2", peer.address);
    let pairing = tokio::select! {
        _ = job.status.cancel.cancelled() => return Ok(SendResult::Canceled),
        pairing = pair::connect(&client, &base, pin, credential) => pairing?,
    };
    let challenge = pairing.challenge;
    let remember_sender = (remember && saved.is_none()).then_some(sender.id);
    let transfer = async {
        let response = client
        .post(format!("{base}/offer"))
        .timeout(OFFER_TIMEOUT + Duration::from_secs(10))
        .json(&AuthorizedOffer {
            challenge,
            proof: pairing.confirmation,
            metadata: Metadata {
                sender: sender.name.clone(),
                filename: draft.preview.filename.clone(),
                size,
                remember_sender,
            },
        })
        .send()
        .await
        .map_err(|_| {
            "Could not reach or verify the receiving device. Check its receive code and connection."
        })?;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::REQUEST_TIMEOUT => {
                return Err("The receiver did not respond in time.".into())
            }
            StatusCode::FORBIDDEN => return Err("The receiver declined the transfer.".into()),
            StatusCode::UNAUTHORIZED => {
                return Err(if saved.is_some() {
                    "The receiver revoked this pairing. Forget the device and pair again."
                } else {
                    "The device code expired. Ask the receiver for a fresh one."
                }
                .into())
            }
            StatusCode::CONFLICT => {
                return Err("The receiving device is busy. Try again shortly.".into())
            }
            status => return Err(format!("The receiver rejected the request ({status}).")),
        }
        let ticket = match small_json(response).await? {
            Acceptance::Once(ticket) => ticket,
            Acceptance::Remembered { ticket } if remember_sender.is_some() => {
                let mut state = job.service.0.lock().unwrap();
                if state
                    .trust
                    .remember_receiver(
                        peer.id,
                        &trust::SentTrust {
                            name: peer.name.clone(),
                            fingerprint: pin.to_owned(),
                            secret: pairing.secret,
                        },
                    )
                    .is_err()
                {
                    state.notice = Some(Notice::new(
                        "Could not save the pairing on this PC.".into(),
                        true,
                    ));
                }
                ticket
            }
            Acceptance::Remembered { .. } => {
                return Err("The receiver returned an unexpected pairing response.".into())
            }
        };
        let meter = job.status.meter.clone();
        meter.lock().unwrap().start();
        let cancel = job.status.cancel.clone();
        let stream = ReaderStream::new(file.take(size)).then(move |chunk| {
            let meter = meter.clone();
            let cancel = cancel.clone();
            async move {
                // Keep the connection alive while the cancel request reaches the receiver.
                if cancel.is_cancelled() {
                    std::future::pending::<()>().await;
                }
                if let Ok(bytes) = &chunk {
                    meter.lock().unwrap().add_bytes(bytes.len());
                }
                chunk
            }
        });
        let response = client
            .put(format!("{base}/upload/{ticket}"))
            .timeout(Duration::from_secs(60 * 60))
            .header(reqwest::header::CONTENT_LENGTH, size)
            .body(reqwest::Body::wrap_stream(stream))
            .send()
            .await;
        let status = match response {
            Ok(response) => response.status(),
            // A receiver may close the upload before the response reaches the sender.
            Err(_) => {
                match client
                    .get(format!("{base}/offer/{challenge}"))
                    .timeout(Duration::from_secs(2))
                    .send()
                    .await
                    .map(|response| response.status())
                {
                    Ok(status @ (StatusCode::CREATED | StatusCode::GONE)) => status,
                    _ => return Err("The connection closed while sending the file.".into()),
                }
            }
        };
        match status {
            StatusCode::CREATED => Ok(SendResult::Sent),
            StatusCode::GONE => Ok(SendResult::Canceled),
            StatusCode::CONFLICT => {
                Err("A file already exists at the receiver’s chosen location.".into())
            }
            status => Err(format!("The receiver could not save the file ({status}).")),
        }
    };
    tokio::pin!(transfer);
    tokio::select! {
        biased;
        result = &mut transfer => return result,
        _ = job.status.cancel.cancelled() => {},
    }

    let outcome = client
        .delete(format!("{base}/offer/{challenge}"))
        .timeout(Duration::from_secs(3))
        .send()
        .await
        .map(|response| response.status());
    Ok(match outcome {
        Ok(StatusCode::NO_CONTENT) => SendResult::Canceled,
        Ok(StatusCode::CONFLICT) => SendResult::Sent,
        _ => SendResult::CancellationUnconfirmed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_device() -> Device {
        Device {
            id: Uuid::new_v4(),
            name: "Test PC".into(),
            platform: "windows".into(),
            transfer_port: None,
            transfer_fingerprint: None,
        }
    }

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
        for name in [
            "",
            "../file",
            "dir\\file",
            "file:stream",
            "file.",
            "file\n",
            "NUL.txt",
            "LPT¹.txt",
        ] {
            assert!(!valid_filename(name));
        }
        assert!(valid_filename("report 2026.pdf"));
    }

    #[tokio::test]
    #[ignore = "requires loopback TCP"]
    async fn tls_code_consent_and_streaming() {
        use std::net::SocketAddr;
        let service = Transfers::default();
        let sender = Transfers::default();
        let (port, fingerprint) = service.listen("Receiver".into()).await.unwrap();
        let local = test_device();
        let peer = TransferPeer {
            id: Uuid::new_v4(),
            name: "Receiver".into(),
            address: SocketAddr::from(([127, 0, 0, 1], port)),
            fingerprint,
        };
        let code = service.share_code().unwrap();
        assert_eq!(code.len(), 6);
        assert!(service.check_send_code(&code).is_err());
        let wrong_code = if code == "000000" { "000001" } else { "000000" };
        let dir = tempfile::tempdir().unwrap();
        service.load_data(dir.path());
        let source = dir.path().join("source.bin");
        let saved = dir.path().join("saved.bin");
        let blob = vec![42u8; 2 * 1024 * 1024];
        tokio::fs::write(&source, &blob).await.unwrap();
        let draft = Draft::prepare(source, Uuid::new_v4()).await.unwrap();
        let job = sender.begin_send(Uuid::new_v4(), &draft, peer.name.clone());
        assert!(service.snapshot().offer.is_none());
        assert!(send(&peer, Some(wrong_code), false, &local, &draft, &job)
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
                    remember_sender: None,
                },
            })
            .send()
            .await
            .unwrap();
        assert_eq!(forged.status(), StatusCode::UNAUTHORIZED);

        tokio::time::sleep(Duration::from_millis(1050)).await;
        let declining = async {
            service
                .decide(wait_for_offer(&service).await.id, None, false)
                .unwrap();
        };
        let (declined, ()) = tokio::join!(
            send(&peer, Some(&code), false, &local, &draft, &job),
            declining
        );
        assert!(declined.unwrap_err().contains("declined"));
        assert!(!saved.exists());

        tokio::time::sleep(Duration::from_millis(1050)).await;
        let approving = async {
            let offer = wait_for_offer(&service).await;
            assert_eq!(offer.size, blob.len() as u64);
            assert!(!saved.exists());
            let existing = dir.path().join("existing.bin");
            tokio::fs::write(&existing, b"keep me").await.unwrap();
            assert!(service
                .decide(offer.id, Some(existing.clone()), false)
                .is_err());
            service
                .decide(offer.id, Some(saved.clone()), false)
                .unwrap();
            assert_eq!(tokio::fs::read(existing).await.unwrap(), b"keep me");
        };
        let (sent, ()) = tokio::join!(
            send(&peer, Some(&code), false, &local, &draft, &job),
            approving
        );
        assert!(sent.unwrap() == SendResult::Sent);
        assert_eq!(tokio::fs::read(saved).await.unwrap(), blob);
        assert_eq!(service.snapshot().notice.unwrap().text, "Saved source.bin.");
        let restored = history::History::load(dir.path());
        let entries = serde_json::to_value(restored.entries()).unwrap();
        assert_eq!(entries[0]["filename"], "source.bin");
        assert_eq!(entries[0]["from"], "Test PC");
        assert_eq!(entries[0]["to"], "Receiver");
    }

    #[tokio::test]
    #[ignore = "requires loopback TCP"]
    async fn cancellation_withdraws_offers_and_discards_partial_files() {
        use std::net::SocketAddr;
        let receiver = Transfers::default();
        let sender = Transfers::default();
        let (port, fingerprint) = receiver.listen("Receiver".into()).await.unwrap();
        let local = test_device();
        let peer = TransferPeer {
            id: Uuid::new_v4(),
            name: "Receiver".into(),
            address: SocketAddr::from(([127, 0, 0, 1], port)),
            fingerprint,
        };
        let code = receiver.share_code().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        tokio::fs::write(&source, b"sample").await.unwrap();
        let draft = Draft::prepare(source, Uuid::new_v4()).await.unwrap();
        let id = Uuid::new_v4();
        let job = sender.begin_send(id, &draft, peer.name.clone());
        let canceling = async {
            wait_for_offer(&receiver).await;
            assert!(sender.cancel_send(id));
        };
        let (result, ()) = tokio::join!(
            send(&peer, Some(&code), false, &local, &draft, &job),
            canceling
        );
        assert!(result.unwrap() == SendResult::Canceled);
        assert!(receiver.snapshot().offer.is_none());
        drop(job);
        assert!(sender.snapshot().sending.is_none());

        tokio::time::sleep(Duration::from_millis(1050)).await;
        let client = tls::client(&peer.fingerprint).unwrap();
        let base = format!("https://{}/v2", peer.address);
        let proof = pair::connect(
            &client,
            &base,
            &peer.fingerprint,
            pair::Credential::Code(&code),
        )
        .await
        .unwrap();
        let offer = client
            .post(format!("{base}/offer"))
            .json(&AuthorizedOffer {
                challenge: proof.challenge,
                proof: proof.confirmation,
                metadata: Metadata {
                    sender: "Test PC".into(),
                    filename: "partial.bin".into(),
                    size: 6,
                    remember_sender: None,
                },
            })
            .send();
        let destination = dir.path().join("partial.bin");
        let approve = async {
            receiver
                .decide(
                    wait_for_offer(&receiver).await.id,
                    Some(destination.clone()),
                    false,
                )
                .unwrap();
        };
        let (response, ()) = tokio::join!(offer, approve);
        let ticket: Uuid = small_json(response.unwrap()).await.unwrap();
        let partial = futures_util::stream::once(async { Ok::<_, std::io::Error>(vec![1, 2, 3]) })
            .chain(futures_util::stream::pending());
        let upload = client
            .put(format!("{base}/upload/{ticket}"))
            .header("Content-Length", 6)
            .body(reqwest::Body::wrap_stream(partial))
            .send();
        let cancel = async {
            timeout(Duration::from_secs(5), async {
                loop {
                    let snapshot = serde_json::to_value(receiver.snapshot()).unwrap();
                    if snapshot["receiving"]["bytes"] == 3 {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
            })
            .await
            .expect("receiver should report bytes during upload");
            assert!(receiver.cancel_receive(proof.challenge));
        };
        let (result, ()) = tokio::join!(timeout(Duration::from_secs(5), upload), cancel);
        if let Ok(response) = result.unwrap() {
            assert_eq!(response.status(), StatusCode::GONE);
        }
        assert!(!destination.exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(receiver
            .snapshot()
            .notice
            .unwrap()
            .text
            .contains("Canceled"));

        tokio::time::sleep(Duration::from_millis(1050)).await;
        let source = dir.path().join("large.bin");
        File::create(&source)
            .await
            .unwrap()
            .set_len(128 * 1024 * 1024)
            .await
            .unwrap();
        let destination = dir.path().join("interrupted.bin");
        let draft = Draft::prepare(source, Uuid::new_v4()).await.unwrap();
        let id = Uuid::new_v4();
        let job = sender.begin_send(id, &draft, peer.name.clone());
        let interrupt = async {
            let offer = wait_for_offer(&receiver).await;
            receiver
                .decide(offer.id, Some(destination.clone()), false)
                .unwrap();
            timeout(Duration::from_secs(5), async {
                loop {
                    let snapshot = serde_json::to_value(receiver.snapshot()).unwrap();
                    if snapshot["receiving"]["bytes"]
                        .as_u64()
                        .is_some_and(|bytes| bytes > 0)
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            })
            .await
            .expect("sender should start a real upload before cancellation");
            let sent = serde_json::to_value(sender.snapshot()).unwrap();
            assert!(sent["sending"]["bytes"].as_u64().unwrap() > 0);
            assert!(sender.cancel_send(id));
        };
        let (finished, ()) = tokio::join!(
            send(&peer, Some(&code), false, &local, &draft, &job),
            interrupt
        );
        assert_eq!(finished.unwrap(), SendResult::Canceled);
        assert!(!destination.exists());
    }

    #[tokio::test]
    #[ignore = "requires loopback TCP"]
    async fn remembered_pairing_survives_restart_and_blocks_an_impostor() {
        use std::net::SocketAddr;
        let receiver_dir = tempfile::tempdir().unwrap();
        let sender_dir = tempfile::tempdir().unwrap();
        let receiver = Transfers::default();
        receiver.load_data(receiver_dir.path());
        let sender = Transfers::default();
        sender.load_data(sender_dir.path());
        let (port, pin) = receiver.listen("Receiver".into()).await.unwrap();
        let mut peer = TransferPeer {
            id: Uuid::new_v4(),
            name: "Receiver".into(),
            address: SocketAddr::from(([127, 0, 0, 1], port)),
            fingerprint: pin.clone(),
        };
        let code = receiver.share_code().unwrap();
        let local = test_device();
        let source = sender_dir.path().join("source.txt");
        tokio::fs::write(&source, b"private file").await.unwrap();
        let draft = Draft::prepare(source, peer.id).await.unwrap();
        let job = sender.begin_send(Uuid::new_v4(), &draft, peer.name.clone());
        let accept_once = async {
            let offer = wait_for_offer(&receiver).await;
            assert!(offer.can_remember);
            assert!(!offer.sender_verified);
            receiver
                .decide(offer.id, Some(receiver_dir.path().join("first.txt")), true)
                .unwrap();
        };
        let (result, ()) = tokio::join!(
            send(&peer, Some(&code), true, &local, &draft, &job),
            accept_once
        );
        assert_eq!(result.unwrap(), SendResult::Sent);
        drop(job);

        let receiver = Transfers::default();
        receiver.load_data(receiver_dir.path());
        let sender = Transfers::default();
        sender.load_data(sender_dir.path());
        let (port, new_pin) = receiver.listen("Receiver".into()).await.unwrap();
        assert_eq!(new_pin, pin);
        assert!(receiver.snapshot().code.is_none());
        peer.address.set_port(port);
        assert_eq!(sender.trust_status(peer.id, &pin).mode, "remembered");
        let job = sender.begin_send(Uuid::new_v4(), &draft, peer.name.clone());
        let approve = async {
            let offer = wait_for_offer(&receiver).await;
            assert!(offer.sender_verified);
            assert!(!offer.can_remember);
            assert_eq!(offer.sender, local.name);
            receiver
                .decide(
                    offer.id,
                    Some(receiver_dir.path().join("second.txt")),
                    false,
                )
                .unwrap();
        };
        let (result, ()) = tokio::join!(send(&peer, None, false, &local, &draft, &job), approve);
        assert_eq!(result.unwrap(), SendResult::Sent);
        assert_eq!(
            tokio::fs::read(receiver_dir.path().join("second.txt"))
                .await
                .unwrap(),
            b"private file"
        );

        let impostor = Transfers::default();
        let (fake_port, fake_pin) = impostor.listen("Receiver".into()).await.unwrap();
        peer.address.set_port(fake_port);
        peer.fingerprint = fake_pin;
        assert_eq!(
            sender.trust_status(peer.id, &peer.fingerprint).mode,
            "changed"
        );
        assert!(send(&peer, None, false, &local, &draft, &job)
            .await
            .unwrap_err()
            .contains("identity changed"));
        peer.fingerprint = pin;
        assert!(send(&peer, None, false, &local, &draft, &job)
            .await
            .unwrap_err()
            .contains("verify"));
        assert!(impostor.snapshot().offer.is_none());

        receiver.forget_device(local.id).unwrap();
        peer.address.set_port(port);
        tokio::time::sleep(Duration::from_millis(1050)).await;
        assert!(send(&peer, None, false, &local, &draft, &job)
            .await
            .unwrap_err()
            .contains("did not recognize"));
        assert!(receiver.snapshot().offer.is_none());
    }
}
