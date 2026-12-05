//! TLS client: rustls + verifikasi sertifikat memakai trust store OS
//! (`rustls-platform-verifier`), provider kripto `ring`.

use std::{sync::Arc, time::Duration};

use rustls::pki_types::ServerName;
use rustls_platform_verifier::ConfigVerifierExt;
use tokio::{net::TcpStream, time::timeout};
use tokio_rustls::{TlsConnector, client::TlsStream};

use super::Error;

pub(super) fn connector() -> Result<TlsConnector, Error> {
    // rustls 0.23.48 menandai `ring::default_provider()` deprecated (ring
    // tanpa dukungan post-quantum). Tetap dipakai di STAGE_03 karena
    // seluruh tree (reqwest, verifier) sudah menyatu di ring; migrasi
    // provider PQ (mis. aws-lc-rs) ditunda — lihat utang STAGE_03.
    #[allow(deprecated)]
    let installed = rustls::crypto::ring::default_provider().install_default();
    installed.ok();
    let config = rustls::ClientConfig::with_platform_verifier()
        .map_err(|e| Error::Tls(format!("gagal siapkan verifier OS: {e}")))?;
    Ok(TlsConnector::from(Arc::new(config)))
}

pub(super) fn server_name(host: &str) -> Result<ServerName<'static>, Error> {
    ServerName::try_from(host)
        .map(|name| name.to_owned())
        .map_err(|_| Error::Tls(format!("nama host tidak valid: {host}")))
}

pub(super) async fn tcp_connect(
    host: &str,
    port: u16,
    connect_timeout: Duration,
) -> Result<TcpStream, Error> {
    timeout(connect_timeout, TcpStream::connect((host, port)))
        .await
        .map_err(|_| Error::Timeout(connect_timeout))?
        .map_err(|e| Error::Connection(format!("tcp {host}:{port}: {e}")))
}

pub(super) async fn tls_connect(
    connector: &TlsConnector,
    host: &str,
    sock: TcpStream,
    connect_timeout: Duration,
) -> Result<TlsStream<TcpStream>, Error> {
    let name = server_name(host)?;
    timeout(connect_timeout, connector.connect(name, sock))
        .await
        .map_err(|_| Error::Timeout(connect_timeout))?
        .map_err(|e| Error::Tls(format!("handshake TLS {host}: {e}")))
}
