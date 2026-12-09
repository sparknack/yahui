//! This device's key pair and the client side of the secure channel
//! (docs/02-gateway/02.07).
//!
//! A device generates one ECDSA P-256 key pair when it pairs. The private
//! key never leaves the device: the app keeps it in the Keychain (this
//! device only, never synced) inside the paired hub's credential
//! ([`crate::Invite::device_key`]); the hub only ever sees the public key.
//! On every connection the device presents a self-signed certificate made
//! from that key, so TLS 1.3 proves it holds the private key, and accepts
//! the hub only when the hub's certificate has the pinned SHA-256.

use base64::Engine;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use std::sync::Arc;

/// A device key pair: PKCS#8 DER of the private key (secret) and the DER
/// SubjectPublicKeyInfo of the public key.
#[derive(Clone)]
pub struct DeviceKey {
    pkcs8: Vec<u8>,
    spki: Vec<u8>,
}

impl std::fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the private key.
        f.debug_struct("DeviceKey")
            .field("key_sha256", &self.key_sha256())
            .finish()
    }
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("device key: {0}")]
pub struct KeyError(pub String);

impl DeviceKey {
    /// A new ECDSA P-256 key pair from the OS's randomness.
    pub fn generate() -> Result<DeviceKey, KeyError> {
        let kp = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
            .map_err(|e| KeyError(e.to_string()))?;
        Ok(DeviceKey {
            pkcs8: kp.serialize_der(),
            spki: kp.public_key_der(),
        })
    }

    /// The key from its PKCS#8 DER.
    pub fn from_pkcs8(der: &[u8]) -> Result<DeviceKey, KeyError> {
        let kp = rcgen::KeyPair::try_from(der).map_err(|e| KeyError(e.to_string()))?;
        Ok(DeviceKey {
            pkcs8: der.to_vec(),
            spki: kp.public_key_der(),
        })
    }

    /// The text form kept in a credential: standard base64 of the PKCS#8 DER.
    pub fn from_base64(text: &str) -> Result<DeviceKey, KeyError> {
        let der = base64::engine::general_purpose::STANDARD
            .decode(text.trim())
            .map_err(|e| KeyError(format!("not base64: {e}")))?;
        DeviceKey::from_pkcs8(&der)
    }

    pub fn to_base64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(&self.pkcs8)
    }

    /// DER SubjectPublicKeyInfo: what the hub records.
    pub fn public_key_der(&self) -> &[u8] {
        &self.spki
    }

    pub fn public_key_base64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(&self.spki)
    }

    /// SHA-256 (hex) of the public key: the device's key id on the hub.
    pub fn key_sha256(&self) -> String {
        crate::conn::sha256_hex(&self.spki)
    }

    /// A self-signed certificate of this key (only its key matters).
    fn certificate(&self) -> Result<CertificateDer<'static>, KeyError> {
        let kp =
            rcgen::KeyPair::try_from(self.pkcs8.as_slice()).map_err(|e| KeyError(e.to_string()))?;
        let params = rcgen::CertificateParams::new(vec!["yahui-device".to_owned()])
            .map_err(|e| KeyError(e.to_string()))?;
        let cert = params
            .self_signed(&kp)
            .map_err(|e| KeyError(e.to_string()))?;
        Ok(cert.der().clone())
    }
}

/// Accepts exactly the hub certificate whose SHA-256 is pinned;
/// handshake signatures are still verified.
#[derive(Debug)]
struct Pinned {
    sha256: String,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if crate::conn::sha256_hex(end_entity.as_ref()).eq_ignore_ascii_case(&self.sha256) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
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

/// The TLS connector: TLS 1.3 only, the hub pinned by `cert_sha256`, this
/// device's certificate presented.
pub fn connector(
    cert_sha256: &str,
    key: &DeviceKey,
) -> Result<tokio_rustls::TlsConnector, KeyError> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cert = key.certificate()?;
    let pk = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.pkcs8.clone()));
    let cfg = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3 is supported")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned {
            sha256: cert_sha256.to_owned(),
            provider,
        }))
        .with_client_auth_cert(vec![cert], pk)
        .map_err(|e| KeyError(e.to_string()))?;
    Ok(tokio_rustls::TlsConnector::from(Arc::new(cfg)))
}

/// The name the hub's certificate carries (never checked: the pin is).
pub fn hub_server_name() -> ServerName<'static> {
    ServerName::try_from("yahui-hub").expect("valid name")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_round_trips_and_debug_shows_no_secret() {
        let k = DeviceKey::generate().unwrap();
        let again = DeviceKey::from_base64(&k.to_base64()).unwrap();
        assert_eq!(again.public_key_der(), k.public_key_der());
        assert_eq!(again.key_sha256(), k.key_sha256());
        let dbg = format!("{k:?}");
        assert!(!dbg.contains(&k.to_base64()));
        assert_ne!(DeviceKey::generate().unwrap().key_sha256(), k.key_sha256());
        assert!(connector(&"00".repeat(32), &k).is_ok());
        assert!(DeviceKey::from_base64("bm90IGEga2V5").is_err());
    }
}
