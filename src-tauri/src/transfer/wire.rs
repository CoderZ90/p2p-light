use super::{
    batch::{self, FileSpec, FileState, PARALLEL_FILES},
    batch_label, destination, history, pair, send_result::merge_receipt, tls, trust, Draft,
    FileOutcome, Incoming, Notice, Offer, SendJob, SendResult,
    Transfers,
};
use crate::discovery::{protocol::Device, TransferPeer};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path, State},
    http::StatusCode,
    routing::{delete, post, put},
    response::IntoResponse,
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
use uuid::Uuid;

const OFFER_TIMEOUT: Duration = Duration::from_secs(90);
pub(super) const START_TIMEOUT: Duration = Duration::from_secs(20);
const CHUNK_TIMEOUT: Duration = Duration::from_secs(30);
pub(super) const RESUME_WINDOW: Duration = Duration::from_secs(120);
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    files: Option<Vec<FileSpec>>,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub(super) enum Acceptance {
    Once(Uuid),
    Remembered { ticket: Uuid },
}

const DUPLICATE_CHECKS: &str = "airpeer-duplicate-checks";
const BATCH_SETTLED: &str = "airpeer-batch-settled";

fn duplicate_indexes(value: Option<&reqwest::header::HeaderValue>, count: usize) -> [bool; batch::MAX_FILES] {
    let mut checks = [false; batch::MAX_FILES];
    if let Some(value) = value.and_then(|value| value.to_str().ok()).filter(|value| value.len() <= 72) {
        for index in value.split(',').filter_map(|index| index.parse::<usize>().ok()) {
            if index < count {
                checks[index] = true;
            }
        }
    }
    checks
}

async fn check_duplicate(
    client: &reqwest::Client,
    url: &str,
    receipt: &str,
    draft: &Draft,
) -> Result<bool, String> {
    let Ok(digest) = timeout(super::duplicate::HASH_TIMEOUT, draft.digest()).await else {
        return Ok(false);
    };
    let response = client.post(url)
        .timeout(super::duplicate::HASH_TIMEOUT + Duration::from_secs(5))
        .json(&digest?)
        .send()
        .await;
    match response.map(|response| response.status()) {
        Ok(StatusCode::CREATED) => Ok(true),
        Ok(StatusCode::NO_CONTENT | StatusCode::NOT_FOUND | StatusCode::PRECONDITION_FAILED) => Ok(false),
        Ok(status) => Err(format!("Could not check the receiving file ({status}).")),
        Err(_) => match client.get(receipt).timeout(Duration::from_secs(3)).send().await {
            Ok(response) if response.status() == StatusCode::CREATED => Ok(true),
            _ => Err("Could not confirm whether the receiver already has this file. Check the receiver before retrying.".into()),
        },
    }
}

pub(super) struct Approval {
    pub acceptance: Acceptance,
    pub duplicate_checks: Vec<usize>,
}

impl IntoResponse for Approval {
    fn into_response(self) -> axum::response::Response {
        let mut response = Json(self.acceptance).into_response();
        if !self.duplicate_checks.is_empty() {
            let indexes = self.duplicate_checks.iter().map(usize::to_string).collect::<Vec<_>>();
            let value = indexes.join(",").parse().expect("file indexes are valid header values");
            response.headers_mut().insert(DUPLICATE_CHECKS, value);
        }
        response
    }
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
        .route(
            "/v2/offer",
            post(offer).layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .route(
            "/v2/offer/{challenge}",
            delete(cancel_offer).get(offer_outcome),
        )
        .route("/v2/upload/{ticket}", put(upload).get(batch_receipt))
        .route("/v2/duplicate/{ticket}/{index}", post(super::duplicate::check))
        .route(
            "/v2/resume/{ticket}/{index}",
            put(super::resume::chunk)
                .get(super::resume::offset)
                .layer(DefaultBodyLimit::max(super::resume::LEGACY_CHUNK_SIZE)),
        )
        .route(
            "/v2/upload/{ticket}/{index}",
            put(upload_index).get(upload_receipt),
        )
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
) -> Result<Approval, StatusCode> {
    let files = metadata.files.unwrap_or_else(|| {
        vec![FileSpec {
            filename: metadata.filename,
            size: metadata.size,
        }]
    });
    if !batch::valid_manifest(&files) || !crate::discovery::protocol::valid_name(&metadata.sender) {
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
        state.set_incoming(Some(Incoming::Pending {
            offer: Offer {
                id,
                sender,
                filename: batch_label(files.len(), &files[0].filename),
                size: files.iter().map(|file| file.size).sum(),
                files,
                sender_verified,
                can_remember: grant.is_some(),
            },
            decision,
            grant,
        }));
    }
    let _pending = PendingOffer { service, id };
    match timeout(OFFER_TIMEOUT, answer).await {
        Ok(Ok(Some(approval))) => Ok(approval),
        Ok(_) => Err(StatusCode::FORBIDDEN),
        Err(_) => Err(StatusCode::REQUEST_TIMEOUT),
    }
}

struct PendingOffer {
    service: Transfers,
    id: Uuid,
}

impl Drop for PendingOffer {
    fn drop(&mut self) {
        let mut state = self.service.0.lock().unwrap();
        if matches!(&state.incoming, Some(Incoming::Pending { offer, .. }) if offer.id == self.id) {
            state.set_incoming(None);
        }
    }
}

async fn cancel_offer(State(service): State<Transfers>, Path(id): Path<Uuid>) -> StatusCode {
    let mut state = service.0.lock().unwrap();
    if offer_status(&state, id) == StatusCode::CREATED {
        StatusCode::CONFLICT
    } else if offer_status(&state, id) == StatusCode::GONE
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
    offer_status(&state, id)
}

fn offer_status(state: &super::State, id: Uuid) -> StatusCode {
    if matches!(&state.incoming, Some(Incoming::Active(batch)) if batch.offer.id == id && batch.cancel.is_cancelled())
    {
        return StatusCode::GONE;
    }
    match state.receipt(|receipt| receipt.offer == id) {
        Some(receipt) if receipt.canceled => StatusCode::GONE,
        Some(receipt) if !receipt.saved.is_empty() && receipt.saved.iter().all(|saved| *saved) => {
            StatusCode::CREATED
        }
        _ => StatusCode::NOT_FOUND,
    }
}

struct ReceiveJob {
    service: Transfers,
    ticket: Uuid,
    index: usize,
    notice: String,
    committed: bool,
}

impl Drop for ReceiveJob {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        let mut state = self.service.0.lock().unwrap();
        if let Some(batch) = state.active_batch(self.ticket) {
            batch.slots[self.index].state = FileState::Failed;
            batch
                .error
                .get_or_insert_with(|| std::mem::take(&mut self.notice));
            batch.deadline = Instant::now() + START_TIMEOUT;
        }
        state.finish_batch();
    }
}

async fn upload(
    State(service): State<Transfers>,
    Path(ticket): Path<Uuid>,
    body: Body,
) -> Result<StatusCode, StatusCode> {
    upload_file(service, ticket, 0, body).await
}

async fn upload_index(
    State(service): State<Transfers>,
    Path((ticket, index)): Path<(Uuid, usize)>,
    body: Body,
) -> Result<StatusCode, StatusCode> {
    upload_file(service, ticket, index, body).await
}

async fn batch_receipt(
    State(service): State<Transfers>,
    Path(ticket): Path<Uuid>,
) -> Result<([(&'static str, &'static str); 1], Json<Vec<bool>>), StatusCode> {
    let mut state = service.0.lock().unwrap();
    if let Some(batch) = state.active_batch(ticket) {
        return Ok(([(BATCH_SETTLED, "no")], Json(
            batch
                .slots
                .iter()
                .map(|slot| slot.state == FileState::Saved)
                .collect(),
        )));
    }
    state
        .receipt(|receipt| receipt.ticket == Some(ticket))
        .map(|receipt| ([(BATCH_SETTLED, "yes")], Json(receipt.saved.clone())))
        .ok_or(StatusCode::NOT_FOUND)
}

pub(super) async fn upload_receipt(
    State(service): State<Transfers>,
    Path((ticket, index)): Path<(Uuid, usize)>,
) -> StatusCode {
    let mut state = service.0.lock().unwrap();
    let saved = state
        .active_batch(ticket)
        .and_then(|batch| batch.slots.get(index))
        .is_some_and(|slot| slot.state == FileState::Saved)
        || state
            .receipt(|receipt| receipt.ticket == Some(ticket))
            .is_some_and(|receipt| receipt.saved.get(index) == Some(&true));
    if saved {
        StatusCode::CREATED
    } else if state.ticket_canceled(ticket) {
        StatusCode::GONE
    } else {
        StatusCode::NOT_FOUND
    }
}

async fn upload_file(
    service: Transfers,
    ticket: Uuid,
    index: usize,
    body: Body,
) -> Result<StatusCode, StatusCode> {
    let (cancel, destination, file, keep_both) = {
        let mut state = service.0.lock().unwrap();
        state.finish_batch();
        if state.ticket_canceled(ticket) {
            return Err(StatusCode::GONE);
        }
        if !state.active_batch(ticket).is_some_and(|batch| {
            batch
                .slots
                .get(index)
                .is_some_and(|slot| slot.state == FileState::Waiting && slot.checkpoint.is_none())
        }) {
            return Err(StatusCode::FORBIDDEN);
        }
        state
            .confirm_pairing_grant(ticket)
            .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
        let batch = state.active_batch(ticket).ok_or(StatusCode::FORBIDDEN)?;
        if batch.cancel.is_cancelled() {
            return Err(StatusCode::GONE);
        }
        if batch.writing() >= PARALLEL_FILES {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        let slot = batch
            .slots
            .get_mut(index)
            .filter(|slot| slot.state == FileState::Waiting && slot.checkpoint.is_none())
            .ok_or(StatusCode::FORBIDDEN)?;
        slot.state = FileState::Writing;
        batch.meter.start();
        (
            batch.cancel.clone(),
            slot.path.clone(),
            batch.offer.files[index].clone(),
            batch.keep_both,
        )
    };
    let mut job = ReceiveJob {
        service: service.clone(),
        ticket,
        index,
        committed: false,
        notice: format!("Could not save {}.", file.filename),
    };
    let folder = destination
        .parent()
        .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
    let staged =
        tempfile::NamedTempFile::new_in(folder).map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    let mut output = File::from_std(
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
        if written > file.size {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        output
            .write_all(&bytes)
            .await
            .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
        if let Some(batch) = service.0.lock().unwrap().active_batch(ticket) {
            batch.meter.add_bytes(bytes.len());
        }
    }
    if written != file.size {
        return Err(StatusCode::BAD_REQUEST);
    }
    output
        .sync_all()
        .await
        .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    output.into_std().await;
    // Serialize each final rename against cancellation.
    let mut state = service.0.lock().unwrap();
    if cancel.is_cancelled() {
        return Err(StatusCode::GONE);
    }
    let destination = destination::publish(staged, &destination, keep_both).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            job.notice = format!(
                "Could not save {}. A file already exists at that location.",
                file.filename
            );
            StatusCode::CONFLICT
        } else {
            StatusCode::INSUFFICIENT_STORAGE
        }
    })?;
    state.save_entry(ticket, index, &destination);
    job.committed = true;
    Ok(StatusCode::CREATED)
}
async fn send_part(
    client: &reqwest::Client,
    upload_url: String,
    receipt_url: String,
    draft: &Draft,
    job: &SendJob,
) -> Result<bool, String> {
    let file = draft.open().await?;
    let meter = job.status.meter.clone();
    let cancel = job.status.cancel.clone();
    let size = draft.preview.size;
    let stream = futures_util::stream::try_unfold((file, size), {
        let draft = draft.clone();
        move |(mut file, remaining)| {
            let meter = meter.clone();
            let cancel = cancel.clone();
            let draft = draft.clone();
            async move {
                if remaining == 0 {
                    return Ok::<_, std::io::Error>(None);
                }
                // Keep the request alive while the explicit cancellation reaches the receiver.
                if cancel.is_cancelled() {
                    std::future::pending::<()>().await;
                }
                let mut bytes = vec![0; remaining.min(64 * 1024) as usize];
                file.read_exact(&mut bytes).await?;
                let remaining = remaining - bytes.len() as u64;
                if remaining == 0 {
                    draft
                        .validate_open(&file)
                        .await
                        .map_err(std::io::Error::other)?;
                }
                meter.lock().unwrap().add_bytes(bytes.len());
                Ok(Some((bytes, (file, remaining))))
            }
        }
    });
    let status = match client
        .put(upload_url)
        .timeout(Duration::from_secs(60 * 60))
        .header(reqwest::header::CONTENT_LENGTH, size)
        .body(reqwest::Body::wrap_stream(stream))
        .send()
        .await
    {
        Ok(response) => response.status(),
        Err(_) => match client
            .get(receipt_url)
            .timeout(Duration::from_secs(2))
            .send()
            .await
            .map(|r| r.status())
        {
            Ok(status @ (StatusCode::CREATED | StatusCode::GONE)) => status,
            _ => {
                return Err(format!(
                "Couldn’t confirm delivery of {}. Check the receiving device before sending again.",
                draft.preview.filename
            ))
            }
        },
    };
    match status {
        StatusCode::CREATED => Ok(true),
        StatusCode::GONE => Ok(false),
        StatusCode::CONFLICT => {
            Err("A file already exists at the receiver’s chosen location.".into())
        }
        status => Err(format!(
            "The receiver could not save {} ({status}).",
            draft.preview.filename
        )),
    }
}

async fn reconcile_batch(
    client: &reqwest::Client,
    base: &str,
    ticket: Uuid,
    files: &std::sync::Mutex<Vec<FileOutcome>>,
    stopped: bool,
) {
    if let Ok(response) = client.get(format!("{base}/upload/{ticket}"))
        .timeout(Duration::from_secs(2)).send().await
    {
        if response.status().is_success() {
            let settled = stopped || response.headers().get(BATCH_SETTLED).is_some_and(|value| value == "yes");
            if let Ok(receipt) = small_json::<Vec<bool>>(response).await {
                merge_receipt(&mut files.lock().unwrap(), &receipt, settled);
            }
        }
    }
}

pub async fn send(
    peer: &TransferPeer,
    code: Option<&str>,
    remember: bool,
    sender: &Device,
    files: &[Draft],
    job: &SendJob,
) -> Result<SendResult, String> {
    let [first, ..] = files else {
        return Err("Choose at least one file.".into());
    };
    let multiple = files.len() > 1;
    if multiple && !peer.supports_batch {
        return Err("Update the receiving device to send multiple files at once.".into());
    }
    let manifest: Vec<_> = files
        .iter()
        .map(|draft| FileSpec {
            filename: draft.preview.filename.clone(),
            size: draft.preview.size,
        })
        .collect();
    if !batch::valid_manifest(&manifest) {
        return Err("Choose files with distinct names.".into());
    }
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
    let base = format!("https://{}/v2", peer.address);
    let pairing = tokio::select! {
        _ = job.status.cancel.cancelled() => return Ok(SendResult::Canceled),
        pairing = pair::connect(&client, &base, pin, credential) => pairing?,
    };
    let challenge = pairing.challenge;
    let remember_sender = (remember && saved.is_none()).then_some(sender.id);
    let sent = std::sync::Mutex::new(vec![FileOutcome::Unconfirmed; files.len()]);
    let accepted_ticket = std::sync::OnceLock::new();
    let transfer = async {
        let response = client
        .post(format!("{base}/offer"))
        .timeout(OFFER_TIMEOUT + Duration::from_secs(10))
        .json(&AuthorizedOffer {
            challenge,
            proof: pairing.confirmation,
            metadata: Metadata {
                sender: sender.name.clone(),
                filename: first.preview.filename.clone(),
                size: first.preview.size,
                remember_sender,
                files: multiple.then_some(manifest),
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
        let duplicate_checks = duplicate_indexes(response.headers().get(DUPLICATE_CHECKS), files.len());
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
        let _ = accepted_ticket.set(ticket);
        job.status.meter.lock().unwrap().start();
        let client = &client;
        let paired = saved.is_some();
        let base = base.as_str();
        let sent = &sent;
        let mut transfers = futures_util::stream::iter((0..files.len()).map(|index| {
            let upload = if multiple {
                format!("{base}/upload/{ticket}/{index}")
            } else {
                format!("{base}/upload/{ticket}")
            };
            let receipt = if multiple {
                upload.clone()
            } else {
                format!("{base}/offer/{challenge}")
            };
            async move {
                if duplicate_checks[index] {
                    let url = format!("{base}/duplicate/{ticket}/{index}");
                    match check_duplicate(client, &url, &receipt, &files[index]).await {
                        Ok(false) => {}
                        Ok(true) => {
                            job.status.meter.lock().unwrap().skip_bytes(files[index].preview.size);
                            sent.lock().unwrap()[index] = FileOutcome::Skipped;
                            return (index, Ok(true));
                        }
                        Err(error) => return (index, Err(error)),
                    }
                }
                (
                    index,
                    if paired {
                        let resume = format!("{base}/resume/{ticket}/{index}");
                        match super::resume::send(client, &resume, &files[index], job).await {
                            Ok(None) => {
                                send_part(client, upload, receipt, &files[index], job).await
                            }
                            result => result.map(|value| value.unwrap_or(false)),
                        }
                    } else {
                        send_part(client, upload, receipt, &files[index], job).await
                    },
                )
            }
        }))
        .buffer_unordered(PARALLEL_FILES);
        let mut first_error = None;
        let mut canceled = false;
        while let Some((index, result)) = transfers.next().await {
            match result {
                Ok(true) => {
                    let mut outcomes = sent.lock().unwrap();
                    if outcomes[index] != FileOutcome::Skipped {
                        outcomes[index] = FileOutcome::Sent;
                    }
                }
                Ok(false) => canceled = true,
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        if multiple {
            if first_error.is_some() || canceled {
                let stopped = canceled || client.delete(format!("{base}/offer/{challenge}"))
                    .timeout(Duration::from_secs(2)).send().await
                    .is_ok_and(|response| response.status() == StatusCode::NO_CONTENT);
                reconcile_batch(client, base, ticket, sent, stopped).await;
            }
            Ok(SendResult::Batch { files: sent.lock().unwrap().clone() })
        } else if sent.lock().unwrap()[0].delivered() {
            Ok(SendResult::Sent)
        } else if canceled {
            Ok(SendResult::Canceled)
        } else {
            Err(first_error.unwrap_or_else(|| "No files were saved.".into()))
        }
    };
    tokio::pin!(transfer);
    let result = tokio::select! {
        biased;
        result = &mut transfer => result,
        _ = job.status.cancel.cancelled() => {
            let outcome = client.delete(format!("{base}/offer/{challenge}"))
                .timeout(Duration::from_secs(3)).send().await.map(|response| response.status());
            Ok(match outcome {
                Ok(StatusCode::NO_CONTENT) => {
                    if let Some(ticket) = accepted_ticket.get().filter(|_| multiple) {
                        reconcile_batch(&client, &base, *ticket, &sent, true).await;
                        SendResult::Batch { files: sent.lock().unwrap().clone() }
                    } else {
                        SendResult::Canceled
                    }
                },
                Ok(StatusCode::CONFLICT) => {
                    let mut outcomes = sent.lock().unwrap();
                    for outcome in outcomes.iter_mut().filter(|outcome| !outcome.delivered()) {
                        *outcome = FileOutcome::Sent;
                    }
                    if multiple { SendResult::Batch { files: outcomes.clone() } } else { SendResult::Sent }
                }
                _ => SendResult::CancellationUnconfirmed,
            })
        },
    };
    let name = saved
        .as_ref()
        .map_or(peer.name.as_str(), |trust| trust.name.as_str());
    let records: Vec<_> = sent
        .lock()
        .unwrap()
        .iter()
        .zip(files)
        .filter(|(saved, _)| saved.delivered())
        .map(|(outcome, draft)| {
            let mut entry = history::Entry::new(
                draft.preview.filename.clone(),
                draft.preview.size,
                sender.name.clone(),
                name.to_owned(),
                history::Direction::Sent,
            )
            .with_transfer(job.status.id);
            #[cfg(desktop)]
            if let Some(path) = draft.source_path() {
                entry.source = Some(history::SentSource {
                    peer_id: peer.id,
                    fingerprint: peer.fingerprint.clone(),
                    path,
                });
            }
            entry.already_present = *outcome == FileOutcome::Skipped;
            entry
        })
        .collect();
    job.service.0.lock().unwrap().history.record_all(records);
    result
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_alert_follows_only_live_pending_offers() {
        let receiver = Transfers::default();
        let mut alerts = receiver.watch_incoming_offers();
        assert_eq!(*alerts.borrow_and_update(), None);

        let publish = |id| {
            let (decision, answer) = oneshot::channel();
            receiver.0.lock().unwrap().set_incoming(Some(Incoming::Pending {
                offer: Offer {
                    id,
                    sender: "Sender".into(),
                    filename: "file.txt".into(),
                    size: 1,
                    files: vec![FileSpec { filename: "file.txt".into(), size: 1 }],
                    sender_verified: true,
                    can_remember: false,
                },
                decision,
                grant: None,
            }));
            answer
        };

        let id = Uuid::new_v4();
        let mut answer = publish(id);
        assert_eq!(*alerts.borrow_and_update(), Some(id));
        assert!(matches!(answer.try_recv(), Err(oneshot::error::TryRecvError::Empty)));
        receiver.decide(id, None, false).unwrap();
        assert!(matches!(answer.try_recv(), Ok(None)));
        assert_eq!(*alerts.borrow_and_update(), None);

        let next = Uuid::new_v4();
        let _answer = publish(next);
        drop(PendingOffer { service: receiver.clone(), id });
        assert_eq!(*alerts.borrow_and_update(), Some(next));
        drop(PendingOffer { service: receiver, id: next });
        assert_eq!(*alerts.borrow_and_update(), None);
    }

    #[tokio::test]
    async fn earlier_receipt_survives_a_later_transfer() {
        let receiver = Transfers::default();
        let offer = Uuid::new_v4();
        let ticket = Uuid::new_v4();
        {
            let mut state = receiver.0.lock().unwrap();
            state.remember_receipt(offer, Some(ticket), vec![true], false);
            state.remember_receipt(Uuid::new_v4(), Some(Uuid::new_v4()), vec![true], false);
        }
        assert_eq!(
            offer_outcome(State(receiver.clone()), Path(offer)).await,
            StatusCode::CREATED
        );
        assert_eq!(
            upload_receipt(State(receiver.clone()), Path((ticket, 0))).await,
            StatusCode::CREATED
        );
        receiver.0.lock().unwrap().receipts[0].expires = Instant::now();
        assert_eq!(
            offer_outcome(State(receiver), Path(offer)).await,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn lost_acceptance_does_not_save_a_pairing_and_a_retry_can_finish() {
        let receiver = Transfers::default();
        let directory = tempfile::tempdir().unwrap();
        receiver.load_data(directory.path());
        let sender = Uuid::new_v4();
        let destination = directory.path().join("file.txt");

        for (secret, disconnect) in [([1; 32], true), ([2; 32], false)] {
            let id = Uuid::new_v4();
            let (decision, result) = oneshot::channel();
            receiver.0.lock().unwrap().incoming = Some(Incoming::Pending {
                offer: Offer {
                    id,
                    sender: "Sender".into(),
                    filename: "file.txt".into(),
                    size: 1,
                    files: vec![FileSpec {
                        filename: "file.txt".into(),
                        size: 1,
                    }],
                    sender_verified: false,
                    can_remember: true,
                },
                decision,
                grant: Some((sender, secret)),
            });
            receiver
                .decide(id, Some(destination.clone()), true)
                .unwrap();
            assert!(receiver
                .0
                .lock()
                .unwrap()
                .trust
                .inbound(sender)
                .unwrap()
                .is_none());
            if disconnect {
                drop(result);
                let mut state = receiver.0.lock().unwrap();
                let Some(Incoming::Active(batch)) = &mut state.incoming else {
                    panic!("expected active batch");
                };
                batch.deadline = Instant::now();
                state.finish_batch();
                assert!(state.incoming.is_none());
                continue;
            }
            let Some(Approval { acceptance: Acceptance::Remembered { ticket }, .. }) = result.await.unwrap() else {
                panic!("expected acceptance with a pending pairing");
            };
            assert_eq!(
                upload_file(receiver.clone(), ticket, 0, Body::from("a")).await,
                Ok(StatusCode::CREATED)
            );
            assert_eq!(
                receiver
                    .0
                    .lock()
                    .unwrap()
                    .trust
                    .inbound(sender)
                    .unwrap()
                    .unwrap()
                    .secret,
                secret
            );
        }
    }

    fn test_device() -> Device {
        Device {
            id: Uuid::new_v4(),
            name: "Test PC".into(),
            platform: "windows".into(),
            is_laptop: false,
            transfer_port: None,
            transfer_fingerprint: None,
            transfer_batch: None,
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

    #[tokio::test]
    #[ignore = "requires IPv4 and IPv6 loopback TCP"]
    async fn direct_listener_checks_the_certificate_on_both_address_families() {
        let receiver = Transfers::default();
        let (port, pin) = receiver.listen("Receiver".into()).await.unwrap();
        assert!(receiver.listens_on_ipv6());
        for host in ["127.0.0.1", "[::1]"] {
            let url = format!("https://{host}:{port}/");
            let response = tls::client(&pin).unwrap().get(&url).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
            assert!(tls::client("00000000000000000000000000000000")
                .unwrap()
                .get(&url)
                .send()
                .await
                .is_err());
        }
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
    async fn batch_limits_parallel_writes_and_keeps_completed_files_when_canceled() {
        let receiver = Transfers::default();
        let destination = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4();
        let ticket = Uuid::new_v4();
        let names = ["a.txt", "b.txt", "c.txt", "d.txt"];
        {
            let mut state = receiver.0.lock().unwrap();
            let offer = Offer {
                id,
                sender: "Sender".into(),
                filename: "4 files".into(),
                size: 4,
                files: names
                    .iter()
                    .map(|name| FileSpec {
                        filename: name.to_string(),
                        size: 1,
                    })
                    .collect(),
                sender_verified: true,
                can_remember: false,
            };
            state.incoming = Some(Incoming::Active(batch::Batch::new(
                offer,
                ticket,
                names
                    .iter()
                    .map(|name| destination.path().join(name))
                    .collect(),
            )));
        }

        let pending_body = || {
            Body::from_stream(futures_util::stream::pending::<
                Result<&'static str, std::io::Error>,
            >())
        };
        let jobs: Vec<_> = (0..PARALLEL_FILES)
            .map(|index| tokio::spawn(upload_file(receiver.clone(), ticket, index, pending_body())))
            .collect();
        timeout(Duration::from_secs(3), async {
            while receiver
                .0
                .lock()
                .unwrap()
                .active_batch(ticket)
                .unwrap()
                .writing()
                < PARALLEL_FILES
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            upload_file(receiver.clone(), ticket, 3, Body::from("d")).await,
            Err(StatusCode::TOO_MANY_REQUESTS)
        );
        let mut jobs = jobs.into_iter();
        let first = jobs.next().unwrap();
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        assert_eq!(
            upload_file(receiver.clone(), ticket, 3, Body::from("d")).await,
            Ok(StatusCode::CREATED)
        );
        assert!(receiver.cancel_receive(id));
        for job in jobs {
            assert_eq!(job.await.unwrap(), Err(StatusCode::GONE));
        }
        assert_eq!(
            tokio::fs::read(destination.path().join("d.txt"))
                .await
                .unwrap(),
            b"d"
        );
        assert_eq!(std::fs::read_dir(destination.path()).unwrap().count(), 1);
        let snapshot = receiver.snapshot();
        let notice = snapshot.notice.unwrap();
        assert!(!notice.receive_complete);
        let history_id = notice.history_id.unwrap();
        assert_eq!(
            receiver.saved_directory(history_id).unwrap(),
            destination.path()
        );
        let (headers, Json(receipt)) = batch_receipt(State(receiver), Path(ticket)).await.unwrap();
        assert_eq!(headers, [(BATCH_SETTLED, "yes")]);
        assert_eq!(receipt, [false, false, false, true]);
    }

    #[tokio::test]
    #[ignore = "requires loopback TCP"]
    async fn encrypted_batch_saves_each_file_and_records_history() {
        let receiver = Transfers::default();
        let sender = Transfers::default();
        let (port, fingerprint) = receiver.listen("Receiver".into()).await.unwrap();
        let local = test_device();
        let peer = TransferPeer {
            id: Uuid::new_v4(),
            name: "Receiver".into(),
            address: ([127, 0, 0, 1], port).into(),
            fingerprint,
            supports_batch: true,
        };
        let code = receiver.share_code().unwrap();
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        receiver.load_data(destination.path());
        let mut drafts = Vec::new();
        let names = ["first.bin", "second.bin", "empty.bin", "fourth.bin"];
        for (index, name) in names.iter().enumerate() {
            let path = source.path().join(name);
            let payload = vec![index as u8; if index == 2 { 0 } else { 128 * 1024 }];
            tokio::fs::write(&path, payload).await.unwrap();
            drafts.push(Draft::prepare(path, peer.id).await.unwrap());
        }
        let job = sender.begin_send(Uuid::new_v4(), &drafts, peer.name.clone());
        let approve = async {
            let offer = wait_for_offer(&receiver).await;
            assert_eq!(offer.files.len(), names.len());
            assert_eq!(offer.size, 3 * 128 * 1024);
            receiver
                .decide(offer.id, Some(destination.path().to_owned()), false)
                .unwrap();
        };
        let (result, ()) = tokio::join!(
            send(&peer, Some(&code), false, &local, &drafts, &job),
            approve
        );
        assert_eq!(result.unwrap(), SendResult::Batch { files: vec![FileOutcome::Sent; names.len()] });
        for name in names {
            assert_eq!(
                tokio::fs::read(destination.path().join(name))
                    .await
                    .unwrap(),
                tokio::fs::read(source.path().join(name)).await.unwrap()
            );
        }
        let received = history::History::load(destination.path()).entries();
        let sent = sender.0.lock().unwrap().history.entries();
        assert_eq!(received.len(), names.len());
        assert_eq!(sent.len(), names.len());
        let received_id = received[0].batch_id.unwrap();
        assert!(received
            .iter()
            .all(|entry| entry.batch_id == Some(received_id)));
        assert!(sent
            .iter()
            .all(|entry| entry.batch_id == Some(job.status.id)));
        let notice = receiver.snapshot().notice.unwrap();
        assert!(notice.history_id.is_some());
        assert!(notice.receive_complete);
    }

    #[tokio::test]
    #[ignore = "requires loopback TCP"]
    async fn confirms_failed_file_then_sends_it_alone_on_retry() {
        let receiver = Transfers::default();
        let sender = Transfers::default();
        let (port, fingerprint) = receiver.listen("Receiver".into()).await.unwrap();
        let peer = TransferPeer {
            id: Uuid::new_v4(),
            name: "Receiver".into(),
            address: ([127, 0, 0, 1], port).into(),
            fingerprint,
            supports_batch: true,
        };
        let code = receiver.share_code().unwrap();
        let local = test_device();
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let mut drafts = Vec::new();
        for name in ["delivered.txt", "retry.txt"] {
            let path = source.path().join(name);
            std::fs::write(&path, name).unwrap();
            drafts.push(Draft::prepare(path, peer.id).await.unwrap());
        }
        let retry_path = destination.path().join("retry.txt");
        let approve = async {
            let offer = wait_for_offer(&receiver).await;
            receiver.decide(offer.id, Some(destination.path().to_owned()), false).unwrap();
            // Simulate another process creating the file after consent.
            std::fs::write(&retry_path, b"existing").unwrap();
        };
        let job = sender.begin_send(Uuid::new_v4(), &drafts, peer.name.clone());
        let (result, ()) = tokio::join!(send(&peer, Some(&code), false, &local, &drafts, &job), approve);
        assert_eq!(result.unwrap(), SendResult::Batch { files: vec![FileOutcome::Sent, FileOutcome::Failed] });
        assert_eq!(std::fs::read(&retry_path).unwrap(), b"existing");
        drop(job);

        tokio::time::sleep(Duration::from_millis(1050)).await;
        std::fs::remove_file(&retry_path).unwrap();
        let remaining = &drafts[1..];
        let retry_job = sender.begin_send(Uuid::new_v4(), remaining, peer.name.clone());
        let approve_retry = async {
            let offer = wait_for_offer(&receiver).await;
            assert_eq!(offer.files.len(), 1);
            assert_eq!(offer.files[0].filename, "retry.txt");
            receiver.decide(offer.id, Some(retry_path.clone()), false).unwrap();
        };
        let (result, ()) = tokio::join!(
            send(&peer, Some(&code), false, &local, remaining, &retry_job),
            approve_retry
        );
        assert_eq!(result.unwrap(), SendResult::Sent);
        assert_eq!(std::fs::read(&retry_path).unwrap(), b"retry.txt");
        assert_eq!(sender.history().entries.len(), 2);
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
            supports_batch: true,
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
        let job = sender.begin_send(
            Uuid::new_v4(),
            std::slice::from_ref(&draft),
            peer.name.clone(),
        );
        assert!(service.snapshot().offer.is_none());
        assert!(send(
            &peer,
            Some(wrong_code),
            false,
            &local,
            std::slice::from_ref(&draft),
            &job
        )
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
                    files: None,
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
            send(
                &peer,
                Some(&code),
                false,
                &local,
                std::slice::from_ref(&draft),
                &job
            ),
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
                .decide_with_conflicts(offer.id, Some(existing.clone()), false, true, false)
                .unwrap();
            assert_eq!(tokio::fs::read(existing).await.unwrap(), b"keep me");
        };
        let (sent, ()) = tokio::join!(
            send(
                &peer,
                Some(&code),
                false,
                &local,
                std::slice::from_ref(&draft),
                &job
            ),
            approving
        );
        assert!(sent.unwrap() == SendResult::Sent);
        let saved = dir.path().join("existing (1).bin");
        assert_eq!(tokio::fs::read(&saved).await.unwrap(), blob);
        assert_eq!(service.snapshot().notice.unwrap().text, "Saved existing (1).bin.");
        let restored = history::History::load(dir.path());
        let entries = serde_json::to_value(restored.entries()).unwrap();
        assert_eq!(entries[0]["filename"], "source.bin");
        assert_eq!(entries[0]["from"], "Test PC");
        assert_eq!(entries[0]["to"], "Receiver");
        let id = service.snapshot().notice.unwrap().history_id.unwrap();
        assert_eq!(restored.saved_directory(id).unwrap(), dir.path());
        assert_eq!(restored.saved_file(id).unwrap(), saved);

        tokio::time::sleep(Duration::from_millis(1050)).await;
        let approve_duplicate = async {
            let offer = wait_for_offer(&service).await;
            service
                .decide_with_conflicts(offer.id, Some(saved.clone()), false, false, true)
                .unwrap();
        };
        let (result, ()) = tokio::join!(
            send(&peer, Some(&code), false, &local, std::slice::from_ref(&draft), &job),
            approve_duplicate
        );
        assert!(result.unwrap() == SendResult::Sent);
        assert!(!dir.path().join("existing (1) (1).bin").exists());
        assert_eq!(tokio::fs::read(&saved).await.unwrap(), blob);
        let history = history::History::load(dir.path());
        let newest = history.entries().remove(0);
        assert!(newest.already_present);
        assert_eq!(history.saved_file(newest.id).unwrap(), saved);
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
            supports_batch: true,
        };
        let code = receiver.share_code().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        tokio::fs::write(&source, b"sample").await.unwrap();
        let draft = Draft::prepare(source, Uuid::new_v4()).await.unwrap();
        let id = Uuid::new_v4();
        let job = sender.begin_send(id, std::slice::from_ref(&draft), peer.name.clone());
        let canceling = async {
            wait_for_offer(&receiver).await;
            assert!(sender.cancel_send(id));
        };
        let (result, ()) = tokio::join!(
            send(
                &peer,
                Some(&code),
                false,
                &local,
                std::slice::from_ref(&draft),
                &job
            ),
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
                    files: None,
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
        let job = sender.begin_send(id, std::slice::from_ref(&draft), peer.name.clone());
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
            send(
                &peer,
                Some(&code),
                false,
                &local,
                std::slice::from_ref(&draft),
                &job
            ),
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
            supports_batch: true,
        };
        let code = receiver.share_code().unwrap();
        let local = test_device();
        let source = sender_dir.path().join("source.txt");
        tokio::fs::write(&source, b"private file").await.unwrap();
        let draft = Draft::prepare(source, peer.id).await.unwrap();
        let job = sender.begin_send(
            Uuid::new_v4(),
            std::slice::from_ref(&draft),
            peer.name.clone(),
        );
        let accept_once = async {
            let offer = wait_for_offer(&receiver).await;
            assert!(offer.can_remember);
            assert!(!offer.sender_verified);
            receiver
                .decide(offer.id, Some(receiver_dir.path().join("first.txt")), true)
                .unwrap();
        };
        let (result, ()) = tokio::join!(
            send(
                &peer,
                Some(&code),
                true,
                &local,
                std::slice::from_ref(&draft),
                &job
            ),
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
        let job = sender.begin_send(
            Uuid::new_v4(),
            std::slice::from_ref(&draft),
            peer.name.clone(),
        );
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
        let (result, ()) = tokio::join!(
            send(
                &peer,
                None,
                false,
                &local,
                std::slice::from_ref(&draft),
                &job
            ),
            approve
        );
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
        assert!(send(
            &peer,
            None,
            false,
            &local,
            std::slice::from_ref(&draft),
            &job
        )
        .await
        .unwrap_err()
        .contains("identity changed"));
        peer.fingerprint = pin;
        assert!(send(
            &peer,
            None,
            false,
            &local,
            std::slice::from_ref(&draft),
            &job
        )
        .await
        .unwrap_err()
        .contains("verify"));
        assert!(impostor.snapshot().offer.is_none());

        receiver.forget_device(local.id).unwrap();
        peer.address.set_port(port);
        tokio::time::sleep(Duration::from_millis(1050)).await;
        assert!(send(
            &peer,
            None,
            false,
            &local,
            std::slice::from_ref(&draft),
            &job
        )
        .await
        .unwrap_err()
        .contains("did not recognize"));
        assert!(receiver.snapshot().offer.is_none());
    }
}
