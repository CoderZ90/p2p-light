mod tls;
mod wire;

use axum_server::tls_rustls::RustlsConfig;
use serde::Serialize;
use std::{
    net::TcpListener,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};
use tokio::sync::oneshot;
use uuid::Uuid;

#[derive(Clone, Default)]
pub struct Transfers(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    code: Option<String>,
    error: Option<String>,
    incoming: Option<Incoming>,
    notice: Option<String>,
}

impl State {
    fn expire_offer(&mut self) {
        if matches!(&self.incoming, Some(Incoming::Pending { decision, .. }) if decision.is_closed())
        {
            self.incoming = None;
        } else if matches!(&self.incoming, Some(Incoming::Ready { deadline, .. }) if *deadline <= Instant::now())
        {
            self.incoming = None;
            self.notice = Some("The sender did not start the transfer in time.".into());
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
    notice: Option<String>,
}

impl Transfers {
    pub async fn listen(&self) -> Result<u16, String> {
        let (code, tls) = tls::server()?;
        let listener = TcpListener::bind(("0.0.0.0", 0)).map_err(|err| err.to_string())?;
        listener
            .set_nonblocking(true)
            .map_err(|err| err.to_string())?;
        let port = listener.local_addr().map_err(|err| err.to_string())?.port();
        let server =
            axum_server::from_tcp_rustls(listener, RustlsConfig::from_config(Arc::new(tls)))
                .map_err(|err| err.to_string())?;
        self.0.lock().unwrap().code = Some(code);
        let service = self.clone();
        tauri::async_runtime::spawn(async move {
            let result = server
                .serve(wire::router(service.clone()).into_make_service())
                .await;
            service.fail(format!("Transfer listener stopped: {:?}", result.err()));
        });
        Ok(port)
    }

    pub fn fail(&self, error: String) {
        let mut state = self.0.lock().unwrap();
        state.code = None;
        state.error = Some(error);
    }

    pub fn snapshot(&self) -> TransferSnapshot {
        let mut state = self.0.lock().unwrap();
        state.expire_offer();
        TransferSnapshot {
            code: state.code.clone(),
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

pub use wire::send;
