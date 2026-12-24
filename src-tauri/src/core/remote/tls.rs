// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! TLS for FTPS: Windows' own certificate check first, then certificates the
//! user has explicitly accepted for that one server.

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex, PoisonError};

pub trait CertPins: Send + Sync {
    fn pinned(&self, host: &str, port: u16) -> Option<String>;
    fn offered(&self, host: &str, port: u16, fingerprint: &str);
}

/// Filled in when a certificate was refused, so the caller can explain it.
pub type Refused = Arc<Mutex<Option<Refusal>>>;

#[derive(Clone, Debug)]
pub struct Refusal {
    pub fingerprint: String,
    pub reason: String,
    pub previous: Option<String>,
}

#[derive(Debug)]
struct Verifier {
    platform: rustls_platform_verifier::Verifier,
    pinned: Option<String>,
    refused: Refused,
}

pub fn cert_fingerprint(der: &[u8]) -> String {
    let hash = Sha256::digest(der);
    hash.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fp = cert_fingerprint(end);
        if self.pinned.as_ref() == Some(&fp) {
            return Ok(ServerCertVerified::assertion());
        }
        self.platform.verify_server_cert(end, chain, name, ocsp, now).inspect_err(|e| {
            *self.refused.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(Refusal { fingerprint: fp, reason: e.to_string(), previous: self.pinned.clone() });
        })
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.platform.verify_tls12_signature(m, c, d)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.platform.verify_tls13_signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.platform.supported_verify_schemes()
    }
}

pub fn client_config(pinned: Option<String>) -> Result<(ClientConfig, Refused), rustls::Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let refused = Refused::default();
    let verifier =
        Verifier { platform: rustls_platform_verifier::Verifier::new(provider.clone())?, pinned, refused: refused.clone() };
    let cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    Ok((cfg, refused))
}
