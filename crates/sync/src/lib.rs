//! Orkestrasi sync. Engine penuh (scheduler, delta sync, cancel)
//! diimplementasikan di STAGE_04; tahap ini mengunci bentuk laporan.

use surust_core::Account;

/// Hasil sync satu akun: error per akun tidak menggagalkan akun lain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncReport {
    pub account_id: String,
    pub fetched: u64,
    pub failed: Option<String>,
}

impl SyncReport {
    pub fn ok(account_id: impl Into<String>, fetched: u64) -> Self {
        Self {
            account_id: account_id.into(),
            fetched,
            failed: None,
        }
    }

    pub fn failed(account_id: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            account_id: account_id.into(),
            fetched: 0,
            failed: Some(reason.into()),
        }
    }

    /// Constructor dari [`Account`]: id diambil dari akun, bukan string bebas.
    pub fn ok_for(account: &Account, fetched: u64) -> Self {
        Self::ok(account.id.clone(), fetched)
    }

    pub fn is_ok(&self) -> bool {
        self.failed.is_none()
    }
}

/// Ringkasan: (jumlah akun sukses, jumlah akun gagal).
pub fn summarize(reports: &[SyncReport]) -> (u64, u64) {
    let mut ok = 0;
    let mut failed = 0;
    for r in reports {
        if r.is_ok() {
            ok += 1;
        } else {
            failed += 1;
        }
    }
    (ok, failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_failure_is_isolated() {
        let reports = vec![
            SyncReport::ok("a", 42),
            SyncReport::failed("b", "koneksi putus"),
        ];
        assert_eq!(summarize(&reports), (1, 1));
        assert!(reports[0].is_ok());
        assert!(!reports[1].is_ok());
    }

    #[test]
    fn report_from_account_uses_its_id() {
        let account = Account {
            id: "akun-1".to_string(),
            email: "budi@fork.id".to_string(),
            display_name: None,
            imap: surust_core::ImapConfig {
                host: "mail.fork.id".to_string(),
                port: 993,
                tls: surust_core::TlsMode::Implicit,
            },
            smtp: surust_core::SmtpConfig {
                host: "mail.fork.id".to_string(),
                port: 465,
                tls: surust_core::TlsMode::Implicit,
            },
            enabled: true,
            is_default: true,
        };
        let r = SyncReport::ok_for(&account, 7);
        assert_eq!(r.account_id, "akun-1");
        assert_eq!(r.fetched, 7);
        assert!(r.is_ok());
    }
}
