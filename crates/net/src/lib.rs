//! Batas trait jaringan. Implementasi konkret memakai crate pimalaya
//! (`io-imap`/`io-smtp`, ADR-006) diwiring di STAGE_02 agar kode aplikasi
//! tidak terkunci ke satu library protokol.

use surust_core::{ImapConfig, SmtpConfig};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("koneksi gagal: {0}")]
    Connection(String),
    #[error("auth gagal untuk {0}")]
    Auth(String),
    #[error("timeout setelah {0:?}")]
    Timeout(std::time::Duration),
}

/// Uji koneksi akun. Implementasi nyata (pimalaya) di STAGE_02–03.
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
