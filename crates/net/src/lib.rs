//! Batas trait jaringan Surust + implementasi live di atas crate pimalaya
//! (`io-imap` 0.12 / `io-smtp` 0.10, ADR-006).
//!
//! Pola pemompaan coroutine tokio di [`imap`] dan [`smtp`] diadaptasi dari
//! contoh `tokio_session.rs` milik repo `pimalaya/io-imap` dan
//! `pimalaya/io-smtp` (keduanya `MIT OR Apache-2.0`; yang diambil hanya
//! polanya — urutan menjawab transport request — bukan kodenya).

pub mod autodiscover;
#[cfg(test)]
mod fakes;
mod imap;
mod smtp;
mod tls;

use std::time::Duration;

use surust_core::{Account, ImapConfig, SmtpConfig, TlsMode};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("koneksi gagal: {0}")]
    Connection(String),
    #[error("auth gagal untuk {0}")]
    Auth(String),
    #[error("timeout setelah {0:?}")]
    Timeout(Duration),
    #[error("TLS gagal: {0}")]
    Tls(String),
    #[error("protokol gagal: {0}")]
    Protocol(String),
    #[error("konfigurasi salah: {0}")]
    Config(String),
}

/// Timeout tiap tahap koneksi TCP/TLS (DoD STAGE_03: 10 dtk).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Timeout keseluruhan satu operasi uji (ARCHITECTURE §4: IO 30 dtk).
pub const OP_TIMEOUT: Duration = Duration::from_secs(30);

/// Uji koneksi akun.
///
/// Bentuk desugar `impl Future` (bukan `async fn`) disengaja: batas `Send`
/// eksplisit agar future bisa dijalankan executor multi-thread, dan bebas
/// dari lint `async_fn_in_trait`.
pub trait ConnectionTester {
    fn test_imap(
        &self,
        cfg: &ImapConfig,
        password: &str,
    ) -> impl std::future::Future<Output = Result<(), Error>> + Send;
    fn test_smtp(
        &self,
        cfg: &SmtpConfig,
        password: &str,
    ) -> impl std::future::Future<Output = Result<(), Error>> + Send;
}

/// Endpoint yang sudah dinormalisasi untuk pemompa coroutine.
///
/// Tidak ada varian plaintext: jalur produksi selalu TLS (implisit atau
/// STARTTLS). Plaintext hanya ada via konstruktor `plaintext` yang
/// khusus `cfg(test)` untuk fake loopback.
#[derive(Debug, Clone)]
pub(crate) struct Endpoint {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) implicit_tls: bool,
    pub(crate) starttls: bool,
}

impl Endpoint {
    fn from_imap(cfg: &ImapConfig) -> Self {
        match cfg.tls {
            TlsMode::Implicit => Self {
                host: cfg.host.clone(),
                port: cfg.port,
                implicit_tls: true,
                starttls: false,
            },
            TlsMode::StartTls => Self {
                host: cfg.host.clone(),
                port: cfg.port,
                implicit_tls: false,
                starttls: true,
            },
        }
    }

    fn from_smtp(cfg: &SmtpConfig) -> Self {
        match cfg.tls {
            TlsMode::Implicit => Self {
                host: cfg.host.clone(),
                port: cfg.port,
                implicit_tls: true,
                starttls: false,
            },
            TlsMode::StartTls => Self {
                host: cfg.host.clone(),
                port: cfg.port,
                implicit_tls: false,
                starttls: true,
            },
        }
    }

    #[cfg(test)]
    fn plaintext(host: &str, port: u16) -> Self {
        Self {
            host: host.to_string(),
            port,
            implicit_tls: false,
            starttls: false,
        }
    }

    fn scheme_imap(&self) -> &'static str {
        if self.implicit_tls { "imaps" } else { "imap" }
    }

    fn scheme_smtp(&self) -> &'static str {
        if self.implicit_tls { "smtps" } else { "smtp" }
    }
}

/// Implementasi live: LOGIN IMAP + AUTH PLAIN SMTP di atas pimalaya.
///
/// Username auth = alamat email (konvensi umum Gmail/Outlook/provider lain;
/// override username custom ditunda — lihat utang STAGE_03).
pub struct RealTester {
    username: String,
    connect_timeout: Duration,
    op_timeout: Duration,
}

impl RealTester {
    pub fn new(username: impl Into<String>) -> Self {
        Self {
            username: username.into(),
            connect_timeout: CONNECT_TIMEOUT,
            op_timeout: OP_TIMEOUT,
        }
    }

    pub fn for_account(account: &Account) -> Self {
        Self::new(account.email.clone())
    }

    pub fn with_timeouts(
        username: impl Into<String>,
        connect_timeout: Duration,
        op_timeout: Duration,
    ) -> Self {
        Self {
            username: username.into(),
            connect_timeout,
            op_timeout,
        }
    }
}

impl ConnectionTester for RealTester {
    async fn test_imap(&self, cfg: &ImapConfig, password: &str) -> Result<(), Error> {
        let endpoint = Endpoint::from_imap(cfg);
        imap::test(
            &endpoint,
            &self.username,
            password,
            self.connect_timeout,
            self.op_timeout,
        )
        .await
    }

    async fn test_smtp(&self, cfg: &SmtpConfig, password: &str) -> Result<(), Error> {
        let endpoint = Endpoint::from_smtp(cfg);
        smtp::test(
            &endpoint,
            &self.username,
            password,
            self.connect_timeout,
            self.op_timeout,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeTester {
        imap_ok: bool,
        smtp_ok: bool,
    }

    impl ConnectionTester for FakeTester {
        async fn test_imap(&self, _cfg: &ImapConfig, _password: &str) -> Result<(), Error> {
            if self.imap_ok {
                Ok(())
            } else {
                Err(Error::Connection("imap down".to_string()))
            }
        }

        async fn test_smtp(&self, _cfg: &SmtpConfig, _password: &str) -> Result<(), Error> {
            if self.smtp_ok {
                Ok(())
            } else {
                Err(Error::Auth("user".to_string()))
            }
        }
    }

    fn sample_imap() -> ImapConfig {
        ImapConfig {
            host: "mail.fork.id".to_string(),
            port: 993,
            tls: surust_core::TlsMode::Implicit,
        }
    }

    fn sample_smtp() -> SmtpConfig {
        SmtpConfig {
            host: "mail.fork.id".to_string(),
            port: 465,
            tls: surust_core::TlsMode::Implicit,
        }
    }

    #[tokio::test]
    async fn fake_tester_ok() {
        let t = FakeTester {
            imap_ok: true,
            smtp_ok: true,
        };
        assert!(t.test_imap(&sample_imap(), "pw").await.is_ok());
        assert!(t.test_smtp(&sample_smtp(), "pw").await.is_ok());
    }

    #[tokio::test]
    async fn fake_tester_fails() {
        let t = FakeTester {
            imap_ok: false,
            smtp_ok: false,
        };
        assert!(t.test_imap(&sample_imap(), "pw").await.is_err());
        assert!(t.test_smtp(&sample_smtp(), "pw").await.is_err());
    }
}
