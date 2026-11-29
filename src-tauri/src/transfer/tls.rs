use super::trust;
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{verify_tls12_signature, verify_tls13_signature, WebPkiSupportedAlgorithms},
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    ClientConfig, DigitallySignedStruct, Error, ServerConfig, SignatureScheme,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{io, path::Path, sync::Arc, time::Duration};

fn code(cert: &CertificateDer<'_>) -> String {
    Sha256::digest(cert.as_ref())[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[derive(Deserialize, Serialize)]
struct Identity {
    certificate: Vec<u8>,
    key: Vec<u8>,
}

impl Identity {
    fn generate() -> io::Result<Self> {
        let generated = rcgen::generate_simple_self_signed(vec!["airmesh.local".into()])
            .map_err(io::Error::other)?;
        Ok(Self {
            certificate: generated.cert.der().to_vec(),
            key: generated.signing_key.serialize_der(),
        })
    }

    fn load(dir: &Path) -> io::Result<Self> {
        let path = dir.join("transfer-identity.json");
        if let Some(identity) = trust::read(&path)? {
            return Ok(identity);
        }
        let identity = Self::generate()?;
        match trust::stage(&path, &identity)?.persist_noclobber(&path) {
            Ok(_) => Ok(identity),
            Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => {
                trust::read(&path)?.ok_or(io::ErrorKind::NotFound.into())
            }
            Err(err) => Err(err.error),
        }
    }
}

pub fn server(dir: Option<&Path>) -> Result<(String, ServerConfig), String> {
    let identity = dir
        .map_or_else(Identity::generate, Identity::load)
        .map_err(|err| format!("Could not load the transfer identity: {err}"))?;
    let cert = CertificateDer::from(identity.certificate);
    let fingerprint = code(&cert);
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(identity.key));
    let config =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .and_then(|builder| {
                builder
                    .with_no_client_auth()
                    .with_single_cert(vec![cert], key)
            })
            .map_err(|err| err.to_string())?;
    Ok((fingerprint, config))
}

#[derive(Debug)]
struct PinnedCertificate {
    expected: String,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for PinnedCertificate {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if code(cert) == self.expected {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, cert, signature, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, signature, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

pub fn client(fingerprint: &str) -> Result<reqwest::Client, String> {
    let provider = rustls::crypto::ring::default_provider();
    let algorithms = provider.signature_verification_algorithms;
    let config = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|err| err.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedCertificate {
            expected: fingerprint.to_owned(),
            algorithms,
        }))
        .with_no_client_auth();
    reqwest::Client::builder()
        .tls_backend_preconfigured(config)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .build()
        .map_err(|err| err.to_string())
}
