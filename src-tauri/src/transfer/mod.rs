mod batch;
mod destination;
mod digest;
mod duplicate;
mod draft;
mod history;
mod pair;
mod progress;
mod resume;
mod send_result;
pub use send_result::{FileOutcome, SendResult};
pub(crate) mod tls;
mod trust;
mod wire;

use axum_server::tls_rustls::RustlsConfig;
use progress::{Meter, Progress};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone, Default)]
pub struct Transfers(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    listens_on_ipv6: bool,
    fingerprint: Option<String>,
    pairing: pair::Pairing,
    local_name: String,
    history: history::History,
    storage: Option<PathBuf>,
    trust: trust::Store,
    error: Option<String>,
    incoming: Option<Incoming>,
    #[cfg(any(test, target_os = "android"))]
    incoming_offer: tokio::sync::watch::Sender<Option<Uuid>>,
    sending: Option<Arc<SendStatus>>,
    receipts: std::collections::VecDeque<Receipt>,
    notice: Option<Notice>,
}

struct Receipt {
    offer: Uuid,
    ticket: Option<Uuid>,
    saved: Vec<bool>,
    canceled: bool,
    expires: Instant,
}

impl State {
    fn set_incoming(&mut self, incoming: Option<Incoming>) {
        #[cfg(any(test, target_os = "android"))]
        {
            let next = match &incoming {
                Some(Incoming::Pending { offer, .. }) => Some(offer.id),
                _ => None,
            };
            self.incoming_offer.send_if_modified(|current| {
                if *current == next {
                    return false;
                }
                *current = next;
                true
            });
        }
        self.incoming = incoming;
    }

    fn remember_receipt(&mut self, offer: Uuid, ticket: Option<Uuid>, saved: Vec<bool>, canceled: bool) {
        let now = Instant::now();
        self.receipts.retain(|receipt| receipt.expires > now);
        if self.receipts.len() == 64 {
            self.receipts.pop_front();
        }
        self.receipts.push_back(Receipt { offer, ticket, saved, canceled, expires: now + std::time::Duration::from_secs(300) });
    }

    fn receipt(&self, matches: impl Fn(&Receipt) -> bool) -> Option<&Receipt> {
        let now = Instant::now();
        self.receipts.iter().rev().find(|receipt| receipt.expires > now && matches(receipt))
    }

    fn ticket_canceled(&self, ticket: Uuid) -> bool {
        matches!(&self.incoming, Some(Incoming::Active(batch)) if batch.ticket == ticket && batch.cancel.is_cancelled())
            || self.receipt(|receipt| receipt.ticket == Some(ticket)).is_some_and(|receipt| receipt.canceled)
    }

    fn confirm_pairing_grant(&mut self, ticket: Uuid) -> std::io::Result<()> {
        let Some(batch) = self.active_batch(ticket) else { return Ok(()); };
        if let Some((id, secret)) = batch.pairing_grant {
            let grant = trust::ReceiveTrust { name: batch.offer.sender.clone(), secret };
            self.trust.remember_sender(id, &grant)?;
            if let Some(batch) = self.active_batch(ticket) {
                batch.pairing_grant = None;
            }
        }
        Ok(())
    }

    fn expire_offer(&mut self) {
        if matches!(&self.incoming, Some(Incoming::Pending { decision, .. }) if decision.is_closed())
        {
            self.set_incoming(None);
        } else {
            self.finish_batch();
        }
    }

    fn cancel_incoming(&mut self, id: Uuid) -> bool {
        let Some(incoming) = &self.incoming else {
            return false;
        };
        let offer = match incoming {
            Incoming::Pending { offer, .. } => offer,
            Incoming::Active(batch) => &batch.offer,
        };
        if offer.id != id {
            return false;
        }
        if let Incoming::Active(batch) = incoming {
            batch.cancel.cancel();
            self.finish_batch();
        } else {
            self.notice = Some(Notice::new(
                format!("Canceled receiving {}.", offer.filename),
                false,
            ));
            self.set_incoming(None);
            self.remember_receipt(id, None, Vec::new(), true);
        }
        true
    }
}

enum Incoming {
    Pending {
        offer: Offer,
        decision: oneshot::Sender<Option<wire::Approval>>,
        grant: Option<(Uuid, trust::Secret)>,
    },
    Active(batch::Batch),
}

struct SendStatus {
    id: Uuid,
    peer: String,
    filename: String,
    size: u64,
    meter: Arc<Mutex<Meter>>,
    cancel: CancellationToken,
}

pub struct SendJob {
    service: Transfers,
    status: Arc<SendStatus>,
}

impl Drop for SendJob {
    fn drop(&mut self) {
        self.service.0.lock().unwrap().sending = None;
    }
}

#[derive(Clone, Serialize)]
pub struct Offer {
    pub id: Uuid,
    pub sender: String,
    pub filename: String,
    pub size: u64,
    pub files: Vec<batch::FileSpec>,
    pub sender_verified: bool,
    pub can_remember: bool,
}

#[derive(Serialize)]
pub struct TrustStatus {
    mode: &'static str,
    pub name: Option<String>,
}

#[derive(Serialize)]
pub struct TransferSnapshot {
    code: Option<String>,
    error: Option<String>,
    offer: Option<Offer>,
    receiving: Option<Progress>,
    sending: Option<Progress>,
    notice: Option<Notice>,
    history_revision: u32,
}

#[derive(Clone, Serialize)]
struct Notice {
    id: Uuid,
    text: String,
    error: bool,
    history_id: Option<Uuid>,
    receive_complete: bool,
}

impl Notice {
    fn new(text: String, error: bool) -> Self {
        Self {
            id: Uuid::new_v4(),
            text,
            error,
            history_id: None,
            receive_complete: false,
        }
    }

    fn with_location(mut self, id: Option<Uuid>) -> Self {
        self.history_id = id;
        self
    }
}

#[derive(Serialize)]
pub struct HistorySnapshot {
    entries: Vec<history::HistoryRow>,
    error: Option<String>,
}

impl Transfers {
    #[cfg(any(test, target_os = "android"))]
    pub(crate) fn watch_incoming_offers(&self) -> tokio::sync::watch::Receiver<Option<Uuid>> {
        self.0.lock().unwrap().incoming_offer.subscribe()
    }

    pub fn listens_on_ipv6(&self) -> bool {
        self.0.lock().unwrap().listens_on_ipv6
    }

    pub async fn listen(&self, local_name: String) -> Result<(u16, String), String> {
        let storage = self.0.lock().unwrap().storage.clone();
        let (fingerprint, tls) = tls::server(storage.as_deref())?;
        let listener = crate::net::listen(0).map_err(|err| err.to_string())?;
        listener
            .set_nonblocking(true)
            .map_err(|err| err.to_string())?;
        let address = listener.local_addr().map_err(|err| err.to_string())?;
        let port = address.port();
        let server =
            axum_server::from_tcp_rustls(listener, RustlsConfig::from_config(Arc::new(tls)))
                .map_err(|err| err.to_string())?;
        {
            let mut state = self.0.lock().unwrap();
            state.fingerprint = Some(fingerprint.clone());
            state.listens_on_ipv6 = address.is_ipv6();
            state.local_name = local_name;
        }
        let service = self.clone();
        tauri::async_runtime::spawn(async move {
            let result = server
                .serve(wire::router(service.clone()).into_make_service())
                .await;
            service.fail(format!("Transfer listener stopped: {:?}", result.err()));
        });
        Ok((port, fingerprint))
    }

    pub fn fail(&self, error: String) {
        let mut state = self.0.lock().unwrap();
        state.fingerprint = None;
        state.error = Some(error);
    }

    #[cfg(any(desktop, target_os = "android"))]
    pub fn is_busy(&self) -> bool {
        let state = self.0.lock().unwrap();
        state.sending.is_some() || state.incoming.is_some()
    }

    pub fn snapshot(&self) -> TransferSnapshot {
        let mut state = self.0.lock().unwrap();
        state.expire_offer();
        let now = Instant::now();
        TransferSnapshot {
            code: state
                .fingerprint
                .as_ref()
                .and_then(|_| state.pairing.displayed_code())
                .map(str::to_owned),
            error: state.error.clone(),
            offer: match &state.incoming {
                Some(Incoming::Pending { offer, .. }) => Some(offer.clone()),
                _ => None,
            },
            receiving: match &state.incoming {
                Some(Incoming::Active(batch)) => {
                    let offer = &batch.offer;
                    Some(batch.meter.snapshot(
                        offer.id,
                        &offer.filename,
                        &offer.sender,
                        offer.size,
                        now,
                    ))
                }
                _ => None,
            },
            sending: state.sending.as_ref().map(|transfer| {
                transfer.meter.lock().unwrap().snapshot(
                    transfer.id,
                    &transfer.filename,
                    &transfer.peer,
                    transfer.size,
                    now,
                )
            }),
            notice: state.notice.clone(),
            history_revision: state.history.revision,
        }
    }

    pub fn begin_send(&self, id: Uuid, files: &[Draft], peer: String) -> SendJob {
        let status = Arc::new(SendStatus {
            id,
            peer,
            filename: batch_label(files.len(), &files[0].preview.filename),
            size: files.iter().map(|file| file.preview.size).sum(),
            meter: Arc::new(Mutex::new(Meter::default())),
            cancel: CancellationToken::new(),
        });
        self.0.lock().unwrap().sending = Some(status.clone());
        SendJob {
            service: self.clone(),
            status,
        }
    }

    pub fn cancel_send(&self, id: Uuid) -> bool {
        let state = self.0.lock().unwrap();
        let Some(transfer) = state.sending.as_ref().filter(|transfer| transfer.id == id) else {
            return false;
        };
        transfer.cancel.cancel();
        true
    }

    pub fn cancel_receive(&self, id: Uuid) -> bool {
        self.0.lock().unwrap().cancel_incoming(id)
    }

    pub fn share_code(&self) -> Result<String, String> {
        let mut state = self.0.lock().unwrap();
        if state.fingerprint.is_none() {
            return Err("File transfers are unavailable.".into());
        }
        state.pairing.share_code()
    }

    pub fn check_send_code(&self, code: &str) -> Result<(), String> {
        if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("Enter the six-digit code on the receiving device.".into());
        }
        if self.0.lock().unwrap().pairing.is_own_code(code) {
            return Err("That is this device’s code. Enter the receiving device’s code.".into());
        }
        Ok(())
    }

    pub fn load_data(&self, dir: &Path) {
        let history = history::History::load(dir);
        let mut state = self.0.lock().unwrap();
        state.storage = Some(dir.to_owned());
        state.trust = trust::Store::new(dir);
        state.history = history;
    }

    pub fn trust_status(&self, id: Uuid, fingerprint: &str) -> TrustStatus {
        let state = self.0.lock().unwrap();
        let (mode, name) = match state.trust.outbound(id) {
            Ok(Some(peer)) if peer.fingerprint == fingerprint => ("remembered", Some(peer.name)),
            Ok(None) => ("code", None),
            Ok(Some(peer)) => ("changed", Some(peer.name)),
            _ => ("changed", None),
        };
        TrustStatus { mode, name }
    }

    pub fn forget_device(&self, id: Uuid) -> Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .trust
            .forget(id)
            .map_err(|_| "Could not forget the saved pairing.".into())
    }

    pub fn paired_devices(&self) -> Result<Vec<PairedDevice>, String> {
        self.0
            .lock()
            .unwrap()
            .trust
            .paired_devices()
            .map_err(|_| "Could not read the saved pairings.".into())
    }

    pub fn history(&self) -> HistorySnapshot {
        let state = self.0.lock().unwrap();
        HistorySnapshot {
            entries: state.history.rows(),
            error: state.history.error.clone(),
        }
    }

    #[cfg(desktop)]
    pub(crate) fn resend_sources(&self, id: Uuid, batch: bool) -> Option<(Uuid, String, Vec<PathBuf>)> {
        let (receiver, paths) = self.0.lock().unwrap().history.resend(id, batch)?;
        Some((receiver.peer_id, receiver.fingerprint, paths))
    }

    #[cfg(desktop)]
    pub fn last_saved_directory(&self) -> Option<PathBuf> {
        self.0.lock().unwrap().history.last_saved_directory()
    }

    #[cfg(any(desktop, target_os = "android"))]
    pub fn saved_file(&self, id: Uuid) -> Result<PathBuf, String> {
        self.0
            .lock()
            .unwrap()
            .history
            .saved_file(id)
            .ok_or_else(|| "The received file is no longer available.".into())
    }

    #[cfg(target_os = "android")]
    pub fn received_batch(&self, id: Uuid) -> Vec<Option<PathBuf>> {
        self.0.lock().unwrap().history.received_batch(id)
    }

    #[cfg(any(desktop, test))]
    pub fn saved_directory(&self, id: Uuid) -> Result<PathBuf, String> {
        self.0
            .lock()
            .unwrap()
            .history
            .saved_directory(id)
            .ok_or_else(|| "There is no saved folder for this transfer.".into())
    }

    pub fn pending(&self, id: Uuid) -> Option<Offer> {
        match &self.0.lock().unwrap().incoming {
            Some(Incoming::Pending { offer, .. }) if offer.id == id => Some(offer.clone()),
            _ => None,
        }
    }

    pub fn decide(
        &self,
        id: Uuid,
        destination: Option<PathBuf>,
        remember: bool,
    ) -> Result<(), String> {
        self.decide_with_conflicts(id, destination, remember, false, false)
    }

    pub fn decide_with_conflicts(
        &self,
        id: Uuid,
        destination: Option<PathBuf>,
        remember: bool,
        keep_both: bool,
        skip_identical: bool,
    ) -> Result<(), String> {
        self.decide_with_duplicate_root(id, destination, remember, keep_both, skip_identical, None)
    }

    pub fn decide_with_duplicate_root(
        &self,
        id: Uuid,
        destination: Option<PathBuf>,
        remember: bool,
        keep_both: bool,
        skip_identical: bool,
        duplicate_root: Option<&Path>,
    ) -> Result<(), String> {
        let mut state = self.0.lock().unwrap();
        let Some(Incoming::Pending {
            offer,
            decision,
            grant,
        }) = &state.incoming
        else {
            return Err("This transfer request has already expired.".into());
        };
        if offer.id != id || decision.is_closed() {
            return Err("This transfer request has already expired.".into());
        }
        let paths = if let Some(destination) = &destination {
            let paths = if offer.files.len() == 1 {
                vec![destination.clone()]
            } else {
                if !destination.is_dir() {
                    return Err("Choose a folder for the incoming files.".into());
                }
                offer
                    .files
                    .iter()
                    .map(|file| destination.join(&file.filename))
                    .collect()
            };
            if !keep_both && !skip_identical {
                for path in &paths {
                    if path.try_exists().map_err(|error| error.to_string())? {
                        return Err("A file already exists there. Choose a different location.".into());
                    }
                }
            }
            Some(paths)
        } else {
            None
        };
        let pairing_grant = grant.filter(|_| remember && destination.is_some());
        if let Some(Incoming::Pending {
            offer, decision, ..
        }) = state.incoming.take()
        {
            state.set_incoming(None);
            if let Some(paths) = paths {
                let ticket = Uuid::new_v4();
                let acceptance = if pairing_grant.is_some() {
                    wire::Acceptance::Remembered { ticket }
                } else {
                    wire::Acceptance::Once(ticket)
                };
                let mut batch = batch::Batch::new(offer, ticket, paths);
                batch.keep_both = keep_both || skip_identical;
                let duplicate_checks = if skip_identical {
                    batch.prepare_duplicate_checks(|file, path| {
                        if let Some(root) = duplicate_root {
                            state.history.previous_receive(root, &file.filename, file.size)
                        } else {
                            Some(path.to_owned())
                        }
                    })
                } else {
                    Vec::new()
                };
                let approval = wire::Approval { acceptance, duplicate_checks };
                if decision.send(Some(approval)).is_err() {
                    return Err("The sender disconnected. Ask them to try again.".into());
                }
                // The first upload or duplicate check proves the sender received the ticket.
                batch.pairing_grant = pairing_grant;
                state.set_incoming(Some(Incoming::Active(batch)));
            } else {
                let _ = decision.send(None);
            }
        }
        Ok(())
    }
}

fn batch_label(count: usize, single_name: &str) -> String {
    if count == 1 {
        single_name.to_owned()
    } else {
        format!("{count} files")
    }
}

pub use batch::MAX_FILES;
pub use draft::{Draft, Preview};
pub use trust::PairedDevice;
pub use wire::send;
