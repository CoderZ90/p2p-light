mod draft;
mod history;
mod pair;
mod progress;
mod tls;
mod trust;
mod wire;

use axum_server::tls_rustls::RustlsConfig;
use progress::{Meter, Progress};
use serde::Serialize;
use std::{
    net::TcpListener,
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
    fingerprint: Option<String>,
    pairing: pair::Pairing,
    local_name: String,
    history: history::History,
    storage: Option<PathBuf>,
    trust: trust::Store,
    error: Option<String>,
    incoming: Option<Incoming>,
    sending: Option<Arc<SendStatus>>,
    last_received: Option<Uuid>,
    last_canceled: Option<Uuid>,
    last_canceled_ticket: Option<Uuid>,
    notice: Option<Notice>,
}

impl State {
    fn expire_offer(&mut self) {
        if matches!(&self.incoming, Some(Incoming::Pending { decision, .. }) if decision.is_closed())
        {
            self.incoming = None;
        } else if matches!(&self.incoming, Some(Incoming::Ready { deadline, .. }) if *deadline <= Instant::now())
        {
            self.incoming = None;
            self.notice = Some(Notice::new(
                "The sender did not start the transfer in time.".into(),
                true,
            ));
        }
    }

    fn cancel_incoming(&mut self, id: Uuid) -> bool {
        let Some(incoming) = &self.incoming else {
            return false;
        };
        let offer = match incoming {
            Incoming::Ready { offer, .. }
            | Incoming::Pending { offer, .. }
            | Incoming::Writing { offer, .. } => offer,
        };
        if offer.id != id {
            return false;
        }
        self.last_canceled = Some(id);
        if let Incoming::Writing { cancel, .. } = incoming {
            cancel.cancel();
        } else {
            if let Incoming::Ready { ticket, .. } = incoming {
                self.last_canceled_ticket = Some(*ticket);
            }
            self.notice = Some(Notice::new(
                format!("Canceled receiving {}.", offer.filename),
                false,
            ));
            self.incoming = None;
        }
        true
    }
}

enum Incoming {
    Pending {
        offer: Offer,
        decision: oneshot::Sender<Option<wire::Acceptance>>,
        grant: Option<(Uuid, trust::Secret)>,
    },
    Ready {
        offer: Offer,
        destination: PathBuf,
        ticket: Uuid,
        deadline: Instant,
    },
    Writing {
        offer: Offer,
        meter: Meter,
        cancel: CancellationToken,
    },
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

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SendResult {
    Sent,
    Canceled,
    CancellationUnconfirmed,
}

#[derive(Clone, Serialize)]
pub struct Offer {
    pub id: Uuid,
    pub sender: String,
    pub filename: String,
    pub size: u64,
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
}

#[derive(Clone, Serialize)]
struct Notice {
    id: Uuid,
    text: String,
    error: bool,
}

impl Notice {
    fn new(text: String, error: bool) -> Self {
        Self {
            id: Uuid::new_v4(),
            text,
            error,
        }
    }
}

#[derive(Serialize)]
pub struct HistorySnapshot {
    entries: Vec<history::Entry>,
    error: Option<String>,
}

impl Transfers {
    pub async fn listen(&self, local_name: String) -> Result<(u16, String), String> {
        let storage = self.0.lock().unwrap().storage.clone();
        let (fingerprint, tls) = tls::server(storage.as_deref())?;
        let listener = TcpListener::bind(("0.0.0.0", 0)).map_err(|err| err.to_string())?;
        listener
            .set_nonblocking(true)
            .map_err(|err| err.to_string())?;
        let port = listener.local_addr().map_err(|err| err.to_string())?.port();
        let server =
            axum_server::from_tcp_rustls(listener, RustlsConfig::from_config(Arc::new(tls)))
                .map_err(|err| err.to_string())?;
        {
            let mut state = self.0.lock().unwrap();
            state.fingerprint = Some(fingerprint.clone());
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
                Some(Incoming::Ready { offer, .. }) => Some(Meter::default().snapshot(
                    offer.id,
                    &offer.filename,
                    &offer.sender,
                    offer.size,
                    now,
                )),
                Some(Incoming::Writing { offer, meter, .. }) => {
                    Some(meter.snapshot(offer.id, &offer.filename, &offer.sender, offer.size, now))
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
        }
    }

    pub fn begin_send(&self, id: Uuid, draft: &Draft, peer: String) -> SendJob {
        let status = Arc::new(SendStatus {
            id,
            peer,
            filename: draft.preview.filename.clone(),
            size: draft.preview.size,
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
        let mut state = self.0.lock().unwrap();
        state.storage = Some(dir.to_owned());
        state.trust = trust::Store::new(dir);
        state.history = history::History::load(dir);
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
            entries: state.history.entries(),
            error: state.history.error.clone(),
        }
    }

    pub fn record_sent(&self, filename: String, size: u64, sender: String, recipient: String) {
        self.0.lock().unwrap().history.record(history::Entry::new(
            filename,
            size,
            sender,
            recipient,
            history::Direction::Sent,
        ));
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
        if let Some(path) = &destination {
            if path.try_exists().map_err(|error| error.to_string())? {
                return Err("A file already exists there. Choose a new filename.".into());
            }
        }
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
        let grant_saved =
            if let Some((peer_id, secret)) = grant.filter(|_| remember && destination.is_some()) {
                state
                    .trust
                    .remember_sender(
                        peer_id,
                        &trust::ReceiveTrust {
                            name: offer.sender.clone(),
                            secret,
                        },
                    )
                    .map_err(|_| {
                        "Could not save this pairing. Uncheck Remember this sender to receive once."
                    })?;
                true
            } else {
                false
            };
        if let Some(Incoming::Pending {
            offer, decision, ..
        }) = state.incoming.take()
        {
            if let Some(destination) = destination {
                let ticket = Uuid::new_v4();
                let acceptance = if grant_saved {
                    wire::Acceptance::Remembered { ticket }
                } else {
                    wire::Acceptance::Once(ticket)
                };
                if decision.send(Some(acceptance)).is_err() {
                    return Err("The sender disconnected. Ask them to try again.".into());
                }
                state.incoming = Some(Incoming::Ready {
                    offer,
                    destination,
                    ticket,
                    deadline: Instant::now() + wire::START_TIMEOUT,
                });
            } else {
                let _ = decision.send(None);
            }
        }
        Ok(())
    }
}

pub use draft::{Draft, Preview};
pub use trust::PairedDevice;
pub use wire::send;
