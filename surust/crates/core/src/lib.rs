//! Tipe fondasi Surust: identitas aplikasi, path XDG, dan model akun.

use std::path::PathBuf;

use thiserror::Error;

pub const APP_ID: &str = "id.fork.surust";
pub const APP_NAME: &str = "surust";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("validasi gagal: {0}")]
    Validation(String),
}

/// Direktori data dan konfigurasi mengikuti spesifikasi XDG Base Directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub config_dir: PathBuf,
}

impl AppPaths {
    pub fn discover() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let data_base =
            std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| format!("{home}/.local/share"));
        let config_base =
            std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{home}/.config"));
        let mut data_dir = PathBuf::from(data_base);
        data_dir.push(APP_NAME);
        let mut config_dir = PathBuf::from(config_base);
        config_dir.push(APP_NAME);
        Self {
            data_dir,
            config_dir,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsMode {
    Implicit,
    StartTls,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImapConfig {
    pub host: String,
    pub port: u16,
    pub tls: TlsMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub tls: TlsMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub email: String,
    pub display_name: Option<String>,
    pub imap: ImapConfig,
    pub smtp: SmtpConfig,
    pub enabled: bool,
    pub is_default: bool,
}

impl Account {
    pub fn validate(&self) -> Result<(), Error> {
        if !is_valid_email(&self.email) {
            return Err(Error::Validation(format!(
                "email tidak valid: {}",
                self.email
            )));
        }
        if self.imap.host.trim().is_empty() {
            return Err(Error::Validation("host IMAP kosong".to_string()));
        }
        if self.smtp.host.trim().is_empty() {
            return Err(Error::Validation("host SMTP kosong".to_string()));
        }
        if self.imap.port == 0 {
            return Err(Error::Validation("port IMAP tidak boleh 0".to_string()));
        }
        if self.smtp.port == 0 {
            return Err(Error::Validation("port SMTP tidak boleh 0".to_string()));
        }
        Ok(())
    }

    pub fn new(
        id: impl Into<String>,
        email: impl Into<String>,
        display_name: Option<String>,
        imap: ImapConfig,
        smtp: SmtpConfig,
    ) -> Self {
        Self {
            id: id.into(),
            email: email.into(),
            display_name,
            imap,
            smtp,
            enabled: true,
            is_default: false,
        }
    }
}

fn is_valid_email(email: &str) -> bool {
    let (local, domain) = match email.split_once('@') {
        Some(pair) => pair,
        None => return false,
    };
    !local.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_account() -> Account {
        Account {
            id: "11111111-2222-4333-8444-555555555555".to_string(),
            email: "budi@fork.id".to_string(),
            display_name: Some("Budi".to_string()),
            imap: ImapConfig {
                host: "mail.fork.id".to_string(),
                port: 993,
                tls: TlsMode::Implicit,
            },
            smtp: SmtpConfig {
                host: "mail.fork.id".to_string(),
                port: 465,
                tls: TlsMode::Implicit,
            },
            enabled: true,
            is_default: true,
        }
    }

    #[test]
    fn valid_account_passes() {
        assert!(sample_account().validate().is_ok());
    }

    #[test]
    fn bad_email_fails() {
        let mut a = sample_account();
        a.email = "bukan-email".to_string();
        assert!(matches!(a.validate(), Err(Error::Validation(_))));
    }

    #[test]
    fn empty_host_fails() {
        let mut a = sample_account();
        a.imap.host = "  ".to_string();
        assert!(a.validate().is_err());
    }

    #[test]
    fn zero_port_fails() {
        let mut a = sample_account();
        a.smtp.port = 0;
        assert!(a.validate().is_err());
    }

    #[test]
    fn paths_end_with_app_name() {
        let p = AppPaths::discover();
        assert!(p.data_dir.ends_with(APP_NAME));
        assert!(p.config_dir.ends_with(APP_NAME));
    }

    #[test]
    fn new_defaults_enabled_not_default() {
        let a = Account::new(
            "id-1",
            "budi@fork.id",
            None,
            ImapConfig {
                host: "mail.fork.id".to_string(),
                port: 993,
                tls: TlsMode::Implicit,
            },
            SmtpConfig {
                host: "mail.fork.id".to_string(),
                port: 465,
                tls: TlsMode::Implicit,
            },
        );
        assert!(a.enabled);
        assert!(!a.is_default);
        assert!(a.validate().is_ok());
    }
}
