//! The secure channel on the network side (docs/02-gateway/02.07):
//! TLS 1.3 with mutual authentication by pinned keys, no certificate
//! authority anywhere.
//!
//! - The hub presents its self-signed certificate; a device accepts it only
//!   when its SHA-256 equals the fingerprint learned at pairing.
//! - A device must present a certificate too (self-signed, made from its
//!   own key pair). The handshake proves the device holds the private key
//!   (TLS 1.3 CertificateVerify); the certificate's own signature, names
//!   and dates mean nothing here. The hub then looks the public key up in
//!   its device registry ([`crate::store::DeviceFile::authenticate_key`]).
//!
//! TLS gives integrity and replay protection for the whole stream. The
//! channel only needs a byte stream, so the same layer runs over plain TCP
//! (LAN, Tailscale) today and inside a relayed WebSocket later (step 3).

use crate::store::{sha256_hex, HubStore, StoreError};
use rustls::client::danger::HandshakeSignatureValid;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
use std::path::Path;
use std::sync::Arc;

pub fn load_cert_der(path: &Path) -> Result<Vec<u8>, StoreError> {
    let c = CertificateDer::from_pem_file(path)
        .map_err(|e| StoreError::Invalid(path.to_owned(), e.to_string()))?;
    Ok(c.to_vec())
}

/// The DER SubjectPublicKeyInfo of a certificate.
pub fn spki_of(cert: &[u8]) -> Option<Vec<u8>> {
    let der = CertificateDer::from(cert);
    let ee = webpki::EndEntityCert::try_from(&der).ok()?;
    Some(ee.subject_public_key_info().as_ref().to_vec())
}

/// SHA-256 (hex) of a certificate's public key: the device's key id.
pub fn key_sha256_of(cert: &[u8]) -> Option<String> {
    spki_of(cert).map(|s| sha256_hex(&s))
}

/// Which device keys may finish the TLS handshake. A key the hub does not
/// know is refused inside the handshake (no application data ever flows),
/// except while a pairing window is open: then an unknown key may send its
/// one `pairing.claim`. Set once the hub exists.
#[derive(Default)]
pub struct KeyGate(std::sync::OnceLock<Box<dyn Fn(&str) -> bool + Send + Sync>>);

impl std::fmt::Debug for KeyGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeyGate")
    }
}

impl KeyGate {
    pub fn set(&self, admit: impl Fn(&str) -> bool + Send + Sync + 'static) {
        let _ = self.0.set(Box::new(admit));
    }

    /// Unset (tests of the acceptor alone): every key passes to the hello.
    fn admits(&self, key_sha256: &str) -> bool {
        self.0.get().is_none_or(|f| f(key_sha256))
    }
}

/// Requires a client certificate, checks that the peer holds its key and
/// that the key is one the hub admits ([`KeyGate`]).
#[derive(Debug)]
struct DeviceKeyVerifier {
    provider: Arc<CryptoProvider>,
    gate: Arc<KeyGate>,
}

impl ClientCertVerifier for DeviceKeyVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        // Only a certificate whose key can be read, and a key the hub admits.
        // (The handshake signature is checked after this, by rustls.)
        match spki_of(end_entity.as_ref()) {
            Some(spki) if self.gate.admits(&sha256_hex(&spki)) => {
                Ok(ClientCertVerified::assertion())
            }
            Some(_) => Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            )),
            None => Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::BadEncoding,
            )),
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        // TLS 1.3 only (the configuration offers nothing else).
        Err(rustls::Error::PeerIncompatible(
            rustls::PeerIncompatible::Tls12NotOffered,
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// The acceptor for device connections: TLS 1.3, the hub's certificate,
/// a device certificate required.
pub fn acceptor(
    store: &HubStore,
    gate: Arc<KeyGate>,
) -> Result<tokio_rustls::TlsAcceptor, StoreError> {
    let cert = CertificateDer::from_pem_file(store.cert_path())
        .map_err(|e| StoreError::Invalid(store.cert_path(), e.to_string()))?;
    let key = PrivateKeyDer::from_pem_file(store.key_path())
        .map_err(|e| StoreError::Invalid(store.key_path(), e.to_string()))?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| StoreError::Other(e.to_string()))?
        .with_client_cert_verifier(Arc::new(DeviceKeyVerifier { provider, gate }))
        .with_single_cert(vec![cert], key)
        .map_err(|e| StoreError::Other(format!("tls config: {e}")))?;
    Ok(tokio_rustls::TlsAcceptor::from(Arc::new(cfg)))
}
