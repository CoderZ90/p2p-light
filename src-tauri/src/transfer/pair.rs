use axum::{extract::State, http::StatusCode, Json};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::time::{Duration, Instant};
use uuid::Uuid;

use super::{trust::Secret, Transfers};

const CODE_LIFETIME: Duration = Duration::from_secs(600);
const CHALLENGE_LIFETIME: Duration = Duration::from_secs(30);
const SERVER_PROOF: &[u8] = b"airmesh v2 receiver confirmation";
const CLIENT_PROOF: &[u8] = b"airmesh v2 sender confirmation";
const REMEMBER_SECRET: &[u8] = b"airmesh v2 remembered device";
const CODE_ATTEMPTS: u8 = 12;

#[derive(Default)]
pub(super) struct Pairing {
    code: Option<(String, Instant)>,
    last_attempt: Option<Instant>,
    attempts: u8,
    challenges: Vec<Challenge>,
}

struct Challenge {
    id: Uuid,
    deadline: Instant,
    key: hmac::Key,
    auth: Auth,
}

pub(super) enum Auth {
    Code(Secret),
    Remembered(Uuid, Secret),
}

pub(super) enum Credential<'a> {
    Code(&'a str),
    Remembered(Uuid, &'a Secret),
}

pub(super) struct Proof {
    pub challenge: Uuid,
    pub confirmation: [u8; 32],
    pub secret: Secret,
}

impl Pairing {
    pub fn discard(&mut self, id: Uuid) -> bool {
        let before = self.challenges.len();
        self.challenges.retain(|challenge| challenge.id != id);
        before != self.challenges.len()
    }

    pub fn active_code(&self) -> Option<&str> {
        let (code, deadline) = self.code.as_ref()?;
        (*deadline > Instant::now()).then_some(code)
    }

    pub fn displayed_code(&self) -> Option<&str> {
        self.active_code().filter(|_| self.attempts < CODE_ATTEMPTS)
    }

    pub fn is_own_code(&self, code: &str) -> bool {
        self.code.as_ref().is_some_and(|(local, _)| local == code)
    }

    pub fn share_code(&mut self) -> Result<String, String> {
        if let Some(code) = self.displayed_code() {
            return Ok(code.to_owned());
        }
        let mut bytes = [0; 4];
        let random = SystemRandom::new();
        let value = loop {
            random
                .fill(&mut bytes)
                .map_err(|_| "Could not generate a device code.")?;
            let value = u32::from_ne_bytes(bytes);
            if value < (u32::MAX / 1_000_000) * 1_000_000 {
                break value % 1_000_000;
            }
        };
        let code = format!("{value:06}");
        self.code = Some((code.clone(), Instant::now() + CODE_LIFETIME));
        self.attempts = 0;
        self.challenges
            .retain(|challenge| matches!(challenge.auth, Auth::Remembered(..)));
        Ok(code)
    }

    pub fn confirm(&mut self, id: Uuid, proof: &[u8; 32]) -> Option<Auth> {
        let index = self
            .challenges
            .iter()
            .position(|challenge| challenge.id == id)?;
        let challenge = self.challenges.swap_remove(index);
        let valid = challenge.deadline > Instant::now()
            && hmac::verify(&challenge.key, CLIENT_PROOF, proof).is_ok()
            && (!matches!(challenge.auth, Auth::Code(_)) || self.active_code().is_some());
        valid.then_some(challenge.auth)
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct PairRequest {
    message: Vec<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remembered_sender: Option<Uuid>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct PairResponse {
    pub id: Uuid,
    message: Vec<u8>,
    proof: [u8; 32],
}

fn identities(fingerprint: &str) -> (Identity, Identity) {
    (
        Identity::new(b"airmesh-v2-sender"),
        Identity::new(fingerprint.as_bytes()),
    )
}

pub(super) async fn pair(
    State(service): State<Transfers>,
    Json(request): Json<PairRequest>,
) -> Result<Json<PairResponse>, StatusCode> {
    let mut state = service.0.lock().unwrap();
    let fingerprint = state
        .fingerprint
        .clone()
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let now = Instant::now();
    if request.message.len() != 33 {
        return Err(StatusCode::BAD_REQUEST);
    }
    if state
        .pairing
        .last_attempt
        .is_some_and(|last| now.duration_since(last) < Duration::from_secs(1))
    {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    let remembered = request
        .remembered_sender
        .map(|id| {
            let peer = state
                .trust
                .inbound(id)
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            let secret = if let Some(peer) = peer {
                peer.secret
            } else {
                let mut dummy = [0; 32];
                SystemRandom::new()
                    .fill(&mut dummy)
                    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
                dummy
            };
            Ok::<_, StatusCode>((id, secret))
        })
        .transpose()?;
    let pairing = &mut state.pairing;
    let password = if let Some((_, secret)) = remembered {
        Password::new(secret)
    } else {
        let code = pairing.displayed_code().ok_or(StatusCode::GONE)?;
        let password = Password::new(code.as_bytes());
        pairing.attempts += 1;
        password
    };
    pairing.last_attempt = Some(now);
    pairing
        .challenges
        .retain(|challenge| challenge.deadline > now);
    if pairing.challenges.len() >= 32 {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }

    let (sender, receiver) = identities(&fingerprint);
    let (exchange, message) = Spake2::<Ed25519Group>::start_b(&password, &sender, &receiver);
    let secret = exchange
        .finish(&request.message)
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let key = hmac::Key::new(hmac::HMAC_SHA256, &secret);
    let proof = tag(&key, SERVER_PROOF);
    let id = Uuid::new_v4();
    pairing.challenges.push(Challenge {
        id,
        deadline: now + CHALLENGE_LIFETIME,
        key,
        auth: remembered.map_or_else(
            || Auth::Code(remember_secret(&secret)),
            |(id, secret)| Auth::Remembered(id, secret),
        ),
    });
    Ok(Json(PairResponse { id, message, proof }))
}

fn tag(key: &hmac::Key, label: &[u8]) -> [u8; 32] {
    hmac::sign(key, label)
        .as_ref()
        .try_into()
        .expect("SHA-256 HMAC length")
}

fn remember_secret(key: &[u8]) -> Secret {
    tag(&hmac::Key::new(hmac::HMAC_SHA256, key), REMEMBER_SECRET)
}

pub(super) async fn connect(
    client: &reqwest::Client,
    base: &str,
    fingerprint: &str,
    credential: Credential<'_>,
) -> Result<Proof, String> {
    let (password, remembered_sender) = match credential {
        Credential::Code(code) => {
            if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err("Enter the six-digit code on the receiving device.".into());
            }
            (Password::new(code.as_bytes()), None)
        }
        Credential::Remembered(id, secret) => (Password::new(secret), Some(id)),
    };
    let (sender, receiver) = identities(fingerprint);
    let (exchange, message) = Spake2::<Ed25519Group>::start_a(&password, &sender, &receiver);
    let response = client
        .post(format!("{base}/pair"))
        .timeout(Duration::from_secs(10))
        .json(&PairRequest {
            message,
            remembered_sender,
        })
        .send()
        .await
        .map_err(|_| "Could not reach or verify the receiving device.")?;
    match response.status() {
        StatusCode::OK => {}
        StatusCode::GONE => {
            return Err("Ask the receiver to open Device ID and get a fresh code.".into())
        }
        StatusCode::TOO_MANY_REQUESTS => {
            return Err("The receiver is checking another code. Try again in a moment.".into())
        }
        status => {
            return Err(format!(
                "The receiver could not verify the code ({status})."
            ))
        }
    }
    let response: PairResponse = super::wire::small_json(response).await?;
    let secret = exchange
        .finish(&response.message)
        .map_err(|_| "The receiver returned an invalid pairing response.")?;
    let key = hmac::Key::new(hmac::HMAC_SHA256, &secret);
    hmac::verify(&key, SERVER_PROOF, &response.proof).map_err(|_| {
        if remembered_sender.is_some() {
            "The receiver did not recognize this pairing. Forget the device and pair again."
        } else {
            "That code does not match the receiving device."
        }
    })?;
    Ok(Proof {
        challenge: response.id,
        confirmation: tag(&key, CLIENT_PROOF),
        secret: remember_secret(&secret),
    })
}
