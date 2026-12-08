//! HTTPS: self-signed certificate generation (like sabnzbd's `create_https_certificates`)
//! and a small TLS accept loop serving the axum router.

use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::extract::ConnectInfo;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder;
use hyper_util::service::TowerToHyperService;
use rustls::ServerConfig;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;

/// Installs the process-wide rustls crypto provider (ring). Safe to call repeatedly.
pub fn install_crypto_provider() {
    // The workspace standardises on ring; rustls marks this constructor deprecated only
    // because ring lacks post-quantum key exchange.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// Writes a self-signed certificate and key for `localhost` (and the host name) when either
/// file is missing. Returns whether new files were written.
pub fn ensure_certificate(cert: &Path, key: &Path) -> io::Result<bool> {
    if cert.is_file() && key.is_file() {
        return Ok(false);
    }
    write_certificate(cert, key)?;
    Ok(true)
}

/// (Re)generates the self-signed certificate.
pub fn write_certificate(cert: &Path, key: &Path) -> io::Result<()> {
    let mut names = vec!["localhost".to_owned(), "127.0.0.1".to_owned()];
    if let Ok(h) = std::env::var("HOSTNAME")
        && !h.is_empty()
    {
        names.push(h);
    }
    let ck = rcgen::generate_simple_self_signed(names).map_err(io::Error::other)?;
    for p in [cert, key] {
        if let Some(dir) = p.parent() {
            fs::create_dir_all(dir)?;
        }
    }
    // Write both to temporary files first, then rename them into place, so a failure never
    // leaves a certificate next to a key it does not belong to.
    let cert_tmp = sibling_tmp(cert);
    let key_tmp = sibling_tmp(key);
    let staged = fenzbd_config::write_atomic(&key_tmp, ck.signing_key.serialize_pem().as_bytes())
        .map_err(io::Error::other)
        .and_then(|()| fs::write(&cert_tmp, ck.cert.pem()))
        .and_then(|()| fs::rename(&key_tmp, key))
        .and_then(|()| fs::rename(&cert_tmp, cert));
    if staged.is_err() {
        let _ = fs::remove_file(&cert_tmp);
        let _ = fs::remove_file(&key_tmp);
    }
    staged
}

fn sibling_tmp(p: &Path) -> std::path::PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".new");
    std::path::PathBuf::from(s)
}

/// Loads a rustls server configuration from PEM files (`chain` is appended to the leaf).
pub fn server_config(cert: &Path, key: &Path, chain: Option<&Path>) -> io::Result<ServerConfig> {
    let mut certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(cert)
        .map_err(io::Error::other)?
        .collect::<Result<_, _>>()
        .map_err(io::Error::other)?;
    if let Some(chain) = chain {
        for c in CertificateDer::pem_file_iter(chain).map_err(io::Error::other)? {
            certs.push(c.map_err(io::Error::other)?);
        }
    }
    let key = PrivateKeyDer::from_pem_file(key).map_err(io::Error::other)?;
    let mut cfg = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(io::Error::other)?;
    // HTTP/1.1 only: the API's host check reads the `Host` header, which HTTP/2 replaces
    // with the `:authority` pseudo-header.
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(cfg)
}

/// Serves `router` over TLS until `stop` fires.
pub async fn serve_tls(
    listener: TcpListener,
    router: Router,
    config: ServerConfig,
    stop: CancellationToken,
) {
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let mut conns = tokio::task::JoinSet::new();
    loop {
        // Reap finished connections so the set does not grow.
        while conns.try_join_next().is_some() {}
        let (tcp, addr) = tokio::select! {
            () = stop.cancelled() => {
                // Give open connections a moment to finish their current response.
                let drain = async { while conns.join_next().await.is_some() {} };
                let _ = tokio::time::timeout(std::time::Duration::from_secs(5), drain).await;
                return;
            }
            r = listener.accept() => match r {
                Ok(v) => v,
                Err(e) => {
                    tracing::debug!("https accept failed: {e}");
                    continue;
                }
            },
        };
        let acceptor = acceptor.clone();
        let router = router.clone();
        let stop = stop.clone();
        conns.spawn(async move {
            let tls = match acceptor.accept(tcp).await {
                Ok(t) => t,
                Err(e) => {
                    tracing::debug!("TLS handshake with {addr} failed: {e}");
                    return;
                }
            };
            let svc = router.layer(axum::Extension(ConnectInfo::<SocketAddr>(addr)));
            let builder = Builder::new(TokioExecutor::new());
            let conn = builder
                .serve_connection_with_upgrades(TokioIo::new(tls), TowerToHyperService::new(svc));
            tokio::pin!(conn);
            tokio::select! {
                r = conn.as_mut() => {
                    if let Err(e) = r {
                        tracing::debug!("https connection error: {e}");
                    }
                    return;
                }
                () = stop.cancelled() => conn.as_mut().graceful_shutdown(),
            }
            if let Err(e) = conn.await {
                tracing::debug!("https connection error: {e}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_and_loads() {
        install_crypto_provider();
        let dir = tempfile::tempdir().unwrap();
        let (c, k) = (
            dir.path().join("server.cert"),
            dir.path().join("server.key"),
        );
        assert!(ensure_certificate(&c, &k).unwrap());
        assert!(!ensure_certificate(&c, &k).unwrap());
        server_config(&c, &k, None).unwrap();
        assert!(!dir.path().join("server.cert.new").exists());
    }

    #[test]
    fn mismatched_key_is_rejected() {
        install_crypto_provider();
        let dir = tempfile::tempdir().unwrap();
        let (c1, k1) = (dir.path().join("a.cert"), dir.path().join("a.key"));
        let (c2, k2) = (dir.path().join("b.cert"), dir.path().join("b.key"));
        write_certificate(&c1, &k1).unwrap();
        write_certificate(&c2, &k2).unwrap();
        assert!(server_config(&c1, &k2, None).is_err());
    }
}
