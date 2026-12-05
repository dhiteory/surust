//! Uji SMTP live: greeting → EHLO → (STARTTLS) → AUTH PLAIN → QUIT.
//! Tanpa mengirim email beneran.
//!
//! Pompa coroutine diadaptasi dari `examples/tokio_session.rs`
//! `pimalaya/io-smtp` 0.10 (`MIT OR Apache-2.0`): coroutine yang memutuskan
//! urutan (transport apa, kapan STARTTLS, kapan EHLO ulang),
//! kode ini hanya menjawab transport request dengan socket tokio.

use std::{io, time::Duration};

use io_sasl::mechanism::Sasl;
use io_smtp::{
    client::{SmtpClientAsync, SmtpClientError},
    coroutine::{SmtpCoroutine, SmtpCoroutineState, SmtpYield},
    rfc5321::SmtpEhloDomain,
    session::{
        SmtpSessionOpen, SmtpSessionOpenOptions, SmtpSessionOpenYield, SmtpSessionTransport,
    },
};
use secrecy::SecretString;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use tokio_rustls::client::TlsStream;
use url::Url;

use super::{Endpoint, Error, tls};

const READ_BUF: usize = 16 * 1024;

/// Domain yang dikirim di EHLO. Nilai default contoh pimalaya; server
/// hanya memakainya untuk sapaan balik, bukan untuk auth.
const EHLO_DOMAIN: &str = "localhost";

pub(super) async fn test(
    endpoint: &Endpoint,
    username: &str,
    password: &str,
    connect_timeout: Duration,
    op_timeout: Duration,
) -> Result<(), Error> {
    let url = Url::parse(&format!(
        "{}://{}:{}",
        endpoint.scheme_smtp(),
        endpoint.host,
        endpoint.port
    ))
    .map_err(|e| Error::Config(format!("URL smtp tidak valid: {e}")))?;
    let op = run(&url, endpoint, username, password, connect_timeout);
    match tokio::time::timeout(op_timeout, op).await {
        Ok(result) => result,
        Err(_) => Err(Error::Timeout(op_timeout)),
    }
}

async fn run(
    url: &Url,
    endpoint: &Endpoint,
    username: &str,
    password: &str,
    connect_timeout: Duration,
) -> Result<(), Error> {
    let mut client = connect(url, endpoint, connect_timeout).await?;
    let secret = SecretString::from(password.to_owned());
    client
        .auth_plain(None, username, &secret, ehlo_domain()?)
        .await
        .map_err(|e| Error::Auth(format!("smtp {} (user {username}): {e}", endpoint.host)))?;
    let _ = client.quit().await;
    Ok(())
}

fn ehlo_domain() -> Result<SmtpEhloDomain<'static>, Error> {
    SmtpEhloDomain::try_from(EHLO_DOMAIN)
        .map_err(|e| Error::Config(format!("domain EHLO tidak valid: {e}")))
}

async fn connect(
    url: &Url,
    endpoint: &Endpoint,
    connect_timeout: Duration,
) -> Result<SmtpClientTokio, Error> {
    let connector = tls::connector()?;
    let transport = SmtpSessionTransport::from_url(url)
        .map_err(|e| Error::Config(format!("skema URL smtp tak dikenal: {e}")))?;
    let opts = SmtpSessionOpenOptions {
        starttls: endpoint.starttls,
        ..Default::default()
    };
    let mut session = SmtpSessionOpen::new(transport, ehlo_domain()?, None::<Sasl>, opts);
    let mut stream: Option<TokioStream> = None;
    let mut buf = [0u8; READ_BUF];
    let mut arg: Option<&[u8]> = None;

    // WantsTlsUpgrade tidak membawa nama host, jadi host koneksi
    // plaintext disimpan untuk verifikasi sertifikat saat upgrade.
    let mut tls_host = String::new();
    let missing = || Error::Protocol("sesi smtp meminta I/O sebelum connect".to_string());

    loop {
        match session.resume(arg.take()) {
            SmtpCoroutineState::Complete(Ok(_)) => {
                let stream = stream.ok_or_else(missing)?;
                return Ok(SmtpClientTokio { stream });
            }
            SmtpCoroutineState::Complete(Err(e)) => {
                return Err(Error::Connection(format!(
                    "jabat tangan smtp {}: {e}",
                    endpoint.host
                )));
            }
            SmtpCoroutineState::Yielded(SmtpSessionOpenYield::WantsTcpConnect { host, port }) => {
                let sock = tls::tcp_connect(&host, port, connect_timeout).await?;
                tls_host = host;
                stream = Some(TokioStream::Tcp(sock));
            }
            SmtpCoroutineState::Yielded(SmtpSessionOpenYield::WantsTlsConnect { host, port }) => {
                let sock = tls::tcp_connect(&host, port, connect_timeout).await?;
                let tls_stream = tls::tls_connect(&connector, &host, sock, connect_timeout).await?;
                stream = Some(TokioStream::Tls(Box::new(tls_stream)));
            }
            SmtpCoroutineState::Yielded(SmtpSessionOpenYield::WantsUnixConnect(_)) => {
                return Err(Error::Config(
                    "transport unix socket tidak didukung surust".to_string(),
                ));
            }
            SmtpCoroutineState::Yielded(SmtpSessionOpenYield::WantsTlsUpgrade) => {
                let plain = stream.take().ok_or_else(missing)?;
                let sock = plain.into_tcp()?;
                let tls_stream =
                    tls::tls_connect(&connector, &tls_host, sock, connect_timeout).await?;
                stream = Some(TokioStream::Tls(Box::new(tls_stream)));
            }
            SmtpCoroutineState::Yielded(SmtpSessionOpenYield::WantsRead) => {
                let stream = stream.as_mut().ok_or_else(missing)?;
                let n = stream
                    .read(&mut buf)
                    .await
                    .map_err(|e| Error::Connection(format!("baca smtp {}: {e}", endpoint.host)))?;
                arg = Some(&buf[..n]);
            }
            SmtpCoroutineState::Yielded(SmtpSessionOpenYield::WantsWrite(bytes)) => {
                let stream = stream.as_mut().ok_or_else(missing)?;
                stream
                    .write_all(&bytes)
                    .await
                    .map_err(|e| Error::Connection(format!("tulis smtp {}: {e}", endpoint.host)))?;
            }
        }
    }
}

/// Socket tokio untuk sesi SMTP: plain atau TLS (implisit/STARTTLS).
enum TokioStream {
    Tcp(TcpStream),
    // Sesi rustls jauh lebih besar dari socket polos; enum selebar
    // varian terlebarnya, jadi yang besar di-Box.
    Tls(Box<TlsStream<TcpStream>>),
}

impl TokioStream {
    async fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(stream) => stream.read(buf).await,
            Self::Tls(stream) => stream.read(buf).await,
        }
    }

    async fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        match self {
            Self::Tcp(stream) => stream.write_all(bytes).await,
            Self::Tls(stream) => stream.write_all(bytes).await,
        }
    }

    fn into_tcp(self) -> Result<TcpStream, Error> {
        match self {
            Self::Tcp(sock) => Ok(sock),
            Self::Tls(_) => Err(Error::Protocol(
                "upgrade STARTTLS di atas kanal yang sudah terenkripsi".to_string(),
            )),
        }
    }
}

struct SmtpClientTokio {
    stream: TokioStream,
}

impl SmtpClientAsync for SmtpClientTokio {
    // Bukan `async fn`: trait butuh batas `Send` eksplisit pada future
    // agar command bisa pindah ke task lain via `tokio::spawn`.
    #[allow(clippy::manual_async_fn)]
    fn run<C, T, E>(
        &mut self,
        mut coroutine: C,
    ) -> impl Future<Output = Result<T, SmtpClientError>> + Send
    where
        C: SmtpCoroutine<Yield = SmtpYield, Return = Result<T, E>> + Send,
        T: Send,
        E: Send,
        SmtpClientError: From<E>,
    {
        async move {
            let mut buf = [0u8; READ_BUF];
            let mut arg: Option<&[u8]> = None;

            loop {
                match coroutine.resume(arg.take()) {
                    SmtpCoroutineState::Complete(Ok(out)) => return Ok(out),
                    SmtpCoroutineState::Complete(Err(err)) => return Err(err.into()),
                    SmtpCoroutineState::Yielded(SmtpYield::WantsRead) => {
                        let n = self.stream.read(&mut buf).await?;

                        // Coroutine membaca potongan nol sebagai EOF-nya
                        // sendiri, jadi teruskan apa adanya.
                        arg = Some(&buf[..n]);
                    }
                    SmtpCoroutineState::Yielded(SmtpYield::WantsWrite(bytes)) => {
                        self.stream.write_all(&bytes).await?;
                        arg = None;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fakes::FakeSmtp;

    const CT: Duration = Duration::from_secs(2);
    const OP: Duration = Duration::from_secs(10);

    fn plain(port: u16) -> Endpoint {
        Endpoint::plaintext("127.0.0.1", port)
    }

    #[tokio::test]
    async fn auth_ok() {
        let fake = FakeSmtp::spawn("alice", "s3cr3t").await;
        let result = test(&plain(fake.addr.port()), "alice", "s3cr3t", CT, OP).await;
        assert!(result.is_ok(), "auth valid harus lolos: {result:?}");
    }

    #[tokio::test]
    async fn auth_salah_jadi_auth_error() {
        let fake = FakeSmtp::spawn("alice", "s3cr3t").await;
        let result = test(&plain(fake.addr.port()), "alice", "salah", CT, OP).await;
        assert!(
            matches!(result, Err(Error::Auth(_))),
            "password salah harus jadi Auth, bukan koneksi: {result:?}"
        );
    }
}
