//! Uji IMAP live: greeting → (STARTTLS) → LOGIN → LOGOUT.
//!
//! Pompa coroutine diadaptasi dari `examples/tokio_session.rs`
//! `pimalaya/io-imap` 0.12 (`MIT OR Apache-2.0`): coroutine yang memutuskan
//! urutan (transport apa, kapan STARTTLS, kapan CAPABILITY ulang),
//! kode ini hanya menjawab transport request dengan socket tokio.

use std::{io, time::Duration};

use io_imap::{
    client::{ImapClientAsync, ImapClientError},
    codec::{fragmentizer::Fragmentizer, imap_types::core::TagGenerator},
    coroutine::{ImapCoroutine, ImapCoroutineState, ImapYield},
    rfc3501::login::ImapLoginOptions,
    session::{
        ImapSessionOpen, ImapSessionOpenOptions, ImapSessionOpenYield, ImapSessionTransport,
    },
};
use io_sasl::mechanism::Sasl;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use tokio_rustls::client::TlsStream;
use url::Url;

use super::{Endpoint, Error, tls};

const FRAGMENTIZER_MAX: u32 = 100 * 1024 * 1024;
const READ_BUF: usize = 16 * 1024;

pub(super) async fn test(
    endpoint: &Endpoint,
    username: &str,
    password: &str,
    connect_timeout: Duration,
    op_timeout: Duration,
) -> Result<(), Error> {
    let url = Url::parse(&format!(
        "{}://{}:{}",
        endpoint.scheme_imap(),
        endpoint.host,
        endpoint.port
    ))
    .map_err(|e| Error::Config(format!("URL imap tidak valid: {e}")))?;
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
    client
        .login(username, password, ImapLoginOptions::default())
        .await
        .map_err(|e| Error::Auth(format!("imap {} (user {username}): {e}", endpoint.host)))?;
    let _ = client.logout().await;
    Ok(())
}

async fn connect(
    url: &Url,
    endpoint: &Endpoint,
    connect_timeout: Duration,
) -> Result<ImapClientTokio, Error> {
    let connector = tls::connector()?;
    let transport = ImapSessionTransport::from_url(url)
        .map_err(|e| Error::Config(format!("skema URL imap tak dikenal: {e}")))?;
    let opts = ImapSessionOpenOptions {
        starttls: endpoint.starttls,
        ..Default::default()
    };
    let mut session = ImapSessionOpen::new(transport, None::<Sasl>, opts);
    let mut fragmentizer = Fragmentizer::new(FRAGMENTIZER_MAX);
    let mut tags = TagGenerator::new();
    let mut stream: Option<TokioStream> = None;
    let mut buf = [0u8; READ_BUF];
    let mut arg: Option<&[u8]> = None;
    let mut tag;

    // WantsTlsUpgrade tidak membawa nama host, jadi host koneksi
    // plaintext disimpan untuk verifikasi sertifikat saat upgrade.
    let mut tls_host = String::new();
    let missing = || Error::Protocol("sesi imap meminta I/O sebelum connect".to_string());

    loop {
        match session.resume(&mut fragmentizer, arg.take()) {
            ImapCoroutineState::Complete(Ok(_)) => {
                let stream = stream.ok_or_else(missing)?;
                return Ok(ImapClientTokio {
                    stream,
                    fragmentizer,
                    tags,
                });
            }
            ImapCoroutineState::Complete(Err(e)) => {
                return Err(Error::Connection(format!(
                    "jabat tangan imap {}: {e}",
                    endpoint.host
                )));
            }
            ImapCoroutineState::Yielded(ImapSessionOpenYield::WantsTcpConnect { host, port }) => {
                let sock = tls::tcp_connect(&host, port, connect_timeout).await?;
                tls_host = host;
                stream = Some(TokioStream::Tcp(sock));
            }
            ImapCoroutineState::Yielded(ImapSessionOpenYield::WantsTlsConnect { host, port }) => {
                let sock = tls::tcp_connect(&host, port, connect_timeout).await?;
                let tls_stream = tls::tls_connect(&connector, &host, sock, connect_timeout).await?;
                stream = Some(TokioStream::Tls(Box::new(tls_stream)));
            }
            ImapCoroutineState::Yielded(ImapSessionOpenYield::WantsUnixConnect(_)) => {
                return Err(Error::Config(
                    "transport unix socket tidak didukung surust".to_string(),
                ));
            }
            ImapCoroutineState::Yielded(ImapSessionOpenYield::WantsTlsUpgrade) => {
                let plain = stream.take().ok_or_else(missing)?;
                let sock = plain.into_tcp()?;
                let tls_stream =
                    tls::tls_connect(&connector, &tls_host, sock, connect_timeout).await?;
                stream = Some(TokioStream::Tls(Box::new(tls_stream)));
            }
            ImapCoroutineState::Yielded(ImapSessionOpenYield::WantsTag) => {
                tag = tags.generate();
                arg = Some(tag.as_ref().as_bytes());
            }
            ImapCoroutineState::Yielded(ImapSessionOpenYield::WantsRead) => {
                let stream = stream.as_mut().ok_or_else(missing)?;
                let n = stream
                    .read(&mut buf)
                    .await
                    .map_err(|e| Error::Connection(format!("baca imap {}: {e}", endpoint.host)))?;
                if n == 0 {
                    return Err(Error::Connection(format!(
                        "server imap {} menutup koneksi",
                        endpoint.host
                    )));
                }
                arg = Some(&buf[..n]);
            }
            ImapCoroutineState::Yielded(ImapSessionOpenYield::WantsWrite(bytes)) => {
                let stream = stream.as_mut().ok_or_else(missing)?;
                stream
                    .write_all(&bytes)
                    .await
                    .map_err(|e| Error::Connection(format!("tulis imap {}: {e}", endpoint.host)))?;
            }
        }
    }
}

/// Socket tokio untuk sesi IMAP: plain, TLS (implisit/STARTTLS).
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

struct ImapClientTokio {
    stream: TokioStream,
    fragmentizer: Fragmentizer,
    tags: TagGenerator,
}

impl ImapClientAsync for ImapClientTokio {
    // Bukan `async fn`: trait butuh batas `Send` eksplisit pada future
    // agar command bisa pindah ke task lain via `tokio::spawn`.
    #[allow(clippy::manual_async_fn)]
    fn run<C, T, E>(
        &mut self,
        mut coroutine: C,
    ) -> impl Future<Output = Result<T, ImapClientError>> + Send
    where
        C: ImapCoroutine<Yield = ImapYield, Return = Result<T, E>> + Send,
        T: Send,
        E: Send,
        ImapClientError: From<E>,
    {
        async move {
            let mut buf = [0u8; READ_BUF];
            let mut arg: Option<&[u8]> = None;
            let mut tag;

            loop {
                match coroutine.resume(&mut self.fragmentizer, arg.take()) {
                    ImapCoroutineState::Complete(Ok(out)) => return Ok(out),
                    ImapCoroutineState::Complete(Err(err)) => return Err(err.into()),
                    ImapCoroutineState::Yielded(ImapYield::WantsTag) => {
                        tag = self.tags.generate();
                        arg = Some(tag.as_ref().as_bytes());
                    }
                    ImapCoroutineState::Yielded(ImapYield::WantsRead) => {
                        let n = self.stream.read(&mut buf).await?;

                        if n == 0 {
                            let kind = io::ErrorKind::UnexpectedEof;
                            let err = io::Error::new(kind, "server imap menutup koneksi");

                            return Err(err.into());
                        }

                        arg = Some(&buf[..n]);
                    }
                    ImapCoroutineState::Yielded(ImapYield::WantsWrite(bytes)) => {
                        self.stream.write_all(&bytes).await?;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fakes::FakeImap;

    const CT: Duration = Duration::from_secs(2);
    const OP: Duration = Duration::from_secs(10);

    fn plain(port: u16) -> Endpoint {
        Endpoint::plaintext("127.0.0.1", port)
    }

    #[tokio::test]
    async fn login_ok() {
        let fake = FakeImap::spawn("alice", "s3cr3t", false).await;
        let result = test(&plain(fake.addr.port()), "alice", "s3cr3t", CT, OP).await;
        assert!(result.is_ok(), "login valid harus lolos: {result:?}");
    }

    #[tokio::test]
    async fn login_salah_jadi_auth_error() {
        let fake = FakeImap::spawn("alice", "s3cr3t", false).await;
        let result = test(&plain(fake.addr.port()), "alice", "salah", CT, OP).await;
        assert!(
            matches!(result, Err(Error::Auth(_))),
            "password salah harus jadi Auth, bukan koneksi: {result:?}"
        );
    }

    #[tokio::test]
    async fn starttls_tanpa_cap_gagal_fail_closed() {
        // Fake TIDAK mengiklankan STARTTLS: handshake harus gagal dan
        // perintah LOGIN tidak boleh pernah terkirim (fail closed).
        let fake = FakeImap::spawn("alice", "s3cr3t", false).await;
        let endpoint = Endpoint {
            host: "127.0.0.1".to_string(),
            port: fake.addr.port(),
            implicit_tls: false,
            starttls: true,
        };
        let result = test(&endpoint, "alice", "s3cr3t", CT, OP).await;
        assert!(result.is_err(), "tanpa STARTTLS harus gagal");
        assert!(
            !fake.login_seen(),
            "LOGIN tidak boleh terkirim lewat kanal plaintext"
        );
    }
}
