use axum::{extract::State, http::StatusCode, Json};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::time::{Duration, Instant};
use uuid::Uuid;

use super::Transfers;

const CODE_LIFETIME: Duration = Duration::from_secs(600);
const CHALLENGE_LIFETIME: Duration = Duration::from_secs(30);
const SERVER_PROOF: &[u8] = b"airmesh v2 receiver confirmation";
const CLIENT_PROOF: &[u8] = b"airmesh v2 sender confirmation";

#[derive(Default)]
pub(super) struct Pairing {
    code: Option<(String, Instant)>,
    last_attempt: Option<Instant>,
    challenges: Vec<Challenge>,
}

struct Challenge {
    id: Uuid,
    deadline: Instant,
    key: hmac::Key,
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

    pub fn is_own_code(&self, code: &str) -> bool {
        self.code.as_ref().is_some_and(|(local, _)| local == code)
    }

    pub fn share_code(&mut self) -> Result<String, String> {
        if let Some(code) = self.active_code() {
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
        self.challenges.clear();
        Ok(code)
    }

    pub fn confirm(&mut self, id: Uuid, proof: &[u8; 32]) -> bool {
        let Some(index) = self
            .challenges
            .iter()
            .position(|challenge| challenge.id == id)
        else {
            return false;
        };
        let challenge = self.challenges.swap_remove(index);
        self.active_code().is_some()
            && challenge.deadline > Instant::now()
            && hmac::verify(&challenge.key, CLIENT_PROOF, proof).is_ok()
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct PairRequest {
    message: Vec<u8>,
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
    let pairing = &mut state.pairing;
    let now = Instant::now();
    if request.message.len() != 33 {
        return Err(StatusCode::BAD_REQUEST);
    }
    if pairing
        .last_attempt
        .is_some_and(|last| now.duration_since(last) < Duration::from_secs(1))
    {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    let code = pairing.active_code().ok_or(StatusCode::GONE)?.to_owned();
    pairing.last_attempt = Some(now);
    pairing
        .challenges
        .retain(|challenge| challenge.deadline > now);

    let (sender, receiver) = identities(&fingerprint);
    let (exchange, message) =
        Spake2::<Ed25519Group>::start_b(&Password::new(code.as_bytes()), &sender, &receiver);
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
    });
    Ok(Json(PairResponse { id, message, proof }))
}

fn tag(key: &hmac::Key, label: &[u8]) -> [u8; 32] {
    hmac::sign(key, label)
        .as_ref()
        .try_into()
        .expect("SHA-256 HMAC length")
}

pub(super) async fn connect(
    client: &reqwest::Client,
    base: &str,
    fingerprint: &str,
    code: &str,
) -> Result<(Uuid, [u8; 32]), String> {
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("Enter the six-digit code on the receiving device.".into());
    }
    let (sender, receiver) = identities(fingerprint);
    let (exchange, message) =
        Spake2::<Ed25519Group>::start_a(&Password::new(code.as_bytes()), &sender, &receiver);
    let response = client
        .post(format!("{base}/pair"))
        .timeout(Duration::from_secs(10))
        .json(&PairRequest { message })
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
    hmac::verify(&key, SERVER_PROOF, &response.proof)
        .map_err(|_| "That code does not match the receiving device.")?;
    Ok((response.id, tag(&key, CLIENT_PROOF)))
}
