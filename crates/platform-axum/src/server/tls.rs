//! TLS in front of the accept loop (feature `tls`): the handshake of each connection, with a time limit, inside the
//! task of that connection.

use std::{io, sync::Arc, time::Duration};

use pravel_core::HttpsOptions;
use rustls::{
    ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use tokio::{net::TcpStream, time::timeout};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

/// The TLS settings of one server.
#[derive(Clone)]
pub(super) struct Tls {
    acceptor: TlsAcceptor,
    /// How long a client may take to complete the handshake.
    limit: Duration,
}

impl Tls {
    /// Reads the certificate and the key. Fails with `InvalidData` when the PEM is not usable.
    pub(super) fn new(options: &HttpsOptions, limit: Duration) -> io::Result<Self> {
        Ok(Self {
            acceptor: TlsAcceptor::from(Arc::new(config(options)?)),
            limit,
        })
    }

    /// Completes the handshake. Returns `None`, after a debug log, when it fails or takes longer than the limit.
    pub(super) async fn accept(&self, stream: TcpStream) -> Option<TlsStream<TcpStream>> {
        match timeout(self.limit, self.acceptor.accept(stream)).await {
            Ok(Ok(secured)) => Some(secured),
            Ok(Err(error)) => {
                tracing::debug!("a TLS handshake failed: {error}");
                None
            }
            Err(_) => {
                tracing::debug!("a TLS handshake did not finish in time");
                None
            }
        }
    }
}

/// Fails with `InvalidData` when `options` cannot make a server configuration.
pub(super) fn check(options: &HttpsOptions) -> io::Result<()> {
    config(options).map(drop)
}

/// Builds the configuration: the certificate chain and key of `options`, HTTP/1.1 only, no client certificates.
fn config(options: &HttpsOptions) -> io::Result<ServerConfig> {
    let invalid = |what: &str, error: &dyn std::fmt::Display| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid HTTPS {what}: {error}"),
        )
    };
    let certificates = CertificateDer::pem_slice_iter(options.cert_pem());
    let certificates: Vec<_> = certificates
        .collect::<Result<_, _>>()
        .map_err(|error| invalid("certificate", &error))?;
    if certificates.is_empty() {
        return Err(invalid("certificate", &"no certificate found"));
    }
    let key = PrivateKeyDer::from_pem_slice(options.key_pem())
        .map_err(|error| invalid("private key", &error))?;
    // Newer rustls marks this as deprecated only because the `ring` provider has no post-quantum key exchange.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| invalid("settings", &error))?;
    let mut config = builder
        .with_no_client_auth()
        .with_single_cert(certificates, key)
        .map_err(|error| invalid("certificate and key", &error))?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}
