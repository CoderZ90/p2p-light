mod draft;
mod history;
mod pair;
mod tls;
mod wire;

use axum_server::tls_rustls::RustlsConfig;
use serde::Serialize;
use std::{
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};
use tokio::sync::oneshot;
use uuid::Uuid;

#[derive(Clone, Default)]
pub struct Transfers(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    fingerprint: Option<String>,
    pairing: pair::Pairing,
    local_name: String,
    history: history::History,
    error: Option<String>,
    incoming: Option<Incoming>,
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
}

enum Incoming {
    Pending {
        offer: Offer,
        decision: oneshot::Sender<Option<Uuid>>,
    },
    Ready {
        offer: Offer,
        destination: PathBuf,
        ticket: Uuid,
        deadline: Instant,
    },
    Writing {
        offer: Offer,
        received: u64,
    },
}

#[derive(Clone, Serialize)]
pub struct Offer {
    pub id: Uuid,
    pub sender: String,
    pub filename: String,
    pub size: u64,
}

#[derive(Serialize)]
pub struct TransferSnapshot {
    code: Option<String>,
    error: Option<String>,
    offer: Option<Offer>,
    receiving: Option<(Offer, u64)>,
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
        let (fingerprint, tls) = tls::server()?;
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
        TransferSnapshot {
            code: state
                .fingerprint
                .as_ref()
                .and_then(|_| state.pairing.active_code())
                .map(str::to_owned),
            error: state.error.clone(),
            offer: match &state.incoming {
                Some(Incoming::Pending { offer, .. }) => Some(offer.clone()),
                _ => None,
            },
            receiving: match &state.incoming {
                Some(Incoming::Ready { offer, .. }) => Some((offer.clone(), 0)),
                Some(Incoming::Writing { offer, received }) => Some((offer.clone(), *received)),
                _ => None,
            },
            notice: state.notice.clone(),
        }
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

    pub fn load_history(&self, dir: &Path) {
        self.0.lock().unwrap().history = history::History::load(dir);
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

    pub fn decide(&self, id: Uuid, destination: Option<PathBuf>) -> Result<(), String> {
        if let Some(path) = &destination {
            if path.try_exists().map_err(|error| error.to_string())? {
                return Err("A file already exists there. Choose a new filename.".into());
            }
        }
        let mut state = self.0.lock().unwrap();
        if !matches!(&state.incoming, Some(Incoming::Pending { offer, .. }) if offer.id == id) {
            return Err("This transfer request has already expired.".into());
        }
        let Some(Incoming::Pending { offer, decision }) = state.incoming.take() else {
            unreachable!();
        };
        if let Some(destination) = destination {
            let ticket = Uuid::new_v4();
            if decision.send(Some(ticket)).is_err() {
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
        Ok(())
    }
}

pub use draft::{Draft, Preview};
pub use wire::send;
