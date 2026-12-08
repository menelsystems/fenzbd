//! TLS client configuration (rustls, `ring` provider, webpki roots).

use std::sync::{Arc, OnceLock};

use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, ring};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
};

use crate::error::Error;
use crate::options::Verify;

// The deprecation only concerns missing post-quantum key exchange, which NNTP servers
// do not need; the `ring` provider is chosen deliberately (no C toolchain needed).
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    static P: OnceLock<Arc<CryptoProvider>> = OnceLock::new();
    P.get_or_init(|| Arc::new(ring::default_provider())).clone()
}

/// Installs `ring` as the process-wide default rustls crypto provider.
///
/// The workspace builds rustls (and reqwest, lettre) without a bundled provider, so anything
/// that calls `ClientConfig::builder()` / `ServerConfig::builder()` needs a default installed
/// first. Idempotent: an already installed provider is left alone. The daemon calls this once at
/// startup; tests and services that build TLS clients call it too.
pub fn install_crypto_provider() {
    #[allow(deprecated)]
    let provider = ring::default_provider();
    let _ = provider.install_default();
}

fn builtin_roots() -> &'static RootCertStore {
    static R: OnceLock<RootCertStore> = OnceLock::new();
    R.get_or_init(|| RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    })
}

/// Verifier implementing the `Medium` and `None` levels on top of webpki.
#[derive(Debug)]
struct Lenient {
    /// `Some` = verify the chain (Medium); `None` = accept anything.
    inner: Option<Arc<WebPkiServerVerifier>>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Lenient {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let Some(inner) = &self.inner else {
            return Ok(ServerCertVerified::assertion());
        };
        match inner.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now) {
            Err(rustls::Error::InvalidCertificate(
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
            )) => Ok(ServerCertVerified::assertion()),
            other => other,
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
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

/// Build a rustls client config for the given verification level.
pub(crate) fn client_config(
    verify: Verify,
    extra_roots: &[CertificateDer<'static>],
) -> Result<Arc<ClientConfig>, Error> {
    let provider = provider();
    let tls = |e: rustls::Error| Error::Tls(e.to_string());

    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(tls)?;

    let config = if verify == Verify::None {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Lenient {
                inner: None,
                provider,
            }))
            .with_no_client_auth()
    } else {
        let mut roots = builtin_roots().clone();
        for cert in extra_roots {
            roots.add(cert.clone()).map_err(tls)?;
        }
        if verify == Verify::Strict {
            builder.with_root_certificates(roots).with_no_client_auth()
        } else {
            let inner =
                WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
                    .build()
                    .map_err(|e| Error::Tls(e.to_string()))?;
            builder
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(Lenient {
                    inner: Some(inner),
                    provider,
                }))
                .with_no_client_auth()
        }
    };
    Ok(Arc::new(config))
}
