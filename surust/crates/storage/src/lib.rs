//! SQLite persistence: migrasi skema + CRUD akun.
//!
//! Secret (password/token) TIDAK PERNAH di sini — lihat [`secret`].
//! Di database hanya tersimpan `secret_ref` (penunjuk keyring).

pub mod secret;

use std::path::Path;

use rusqlite::{params, Connection, Row};
use surust_core::{Account, ImapConfig, SmtpConfig, TlsMode};
use thiserror::Error;

pub use secret::{MemorySecrets, OsKeyring, SecretError, SecretStore};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Error)]
pub enum Error {
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("validasi: {0}")]
    Validation(#[from] surust_core::Error),
    #[error("akun tidak ditemukan: {0}")]
    NotFound(String),
    #[error("tls tak dikenal: {0}")]
    UnknownTls(String),
    #[error("versi skema tak dikenal: {0} (diharapkan {SCHEMA_VERSION})")]
    UnknownVersion(u32),
    #[error("secret: {0}")]
    Secret(#[from] SecretError),
}

/// DDL skema v1. Dijalankan dalam satu batch saat database dibuat.
pub fn ddl_v1() -> &'static str {
    "
    CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS accounts (
        id TEXT PRIMARY KEY,
        email TEXT NOT NULL,
        display_name TEXT,
        imap_host TEXT NOT NULL,
        imap_port INTEGER NOT NULL,
        imap_tls TEXT NOT NULL,
        smtp_host TEXT NOT NULL,
        smtp_port INTEGER NOT NULL,
        smtp_tls TEXT NOT NULL,
        enabled INTEGER NOT NULL DEFAULT 1,
        is_default INTEGER NOT NULL DEFAULT 0,
        secret_ref TEXT,
        created_at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS folders (
        account_id TEXT NOT NULL,
        name TEXT NOT NULL,
        uidvalidity INTEGER NOT NULL DEFAULT 0,
        uidnext INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (account_id, folder)
    );
    CREATE TABLE IF NOT EXISTS messages_cache (
        account_id TEXT NOT NULL,
        folder TEXT NOT NULL,
        uid INTEGER NOT NULL,
        subject TEXT,
        snippet TEXT,
        PRIMARY KEY (account_id, folder, uid)
    );
    CREATE TABLE IF NOT EXISTS sync_state (
        account_id TEXT NOT NULL,
        folder TEXT NOT NULL,
        last_sync INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (account_id, folder)
    );
    CREATE TABLE IF NOT EXISTS settings_kv (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    "
}

/// Terapkan migrasi ke skema terbaru. Idempoten: aman dipanggil tiap buka DB.
pub fn migrate(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch(ddl_v1())?;
    let found: u32 = conn
        .query_row("SELECT version FROM schema_version LIMIT 1", [], |r| {
            r.get(0)
        })
        .unwrap_or(0);
    if found == 0 {
        conn.execute(
            "INSERT INTO schema_version (version) VALUES (?1)",
            params![SCHEMA_VERSION],
        )?;
    } else if found != SCHEMA_VERSION {
        return Err(Error::UnknownVersion(found));
    }
    Ok(())
}

pub fn open_in_memory() -> Result<Connection, Error> {
    let conn = Connection::open_in_memory()?;
    migrate(&conn)?;
    Ok(conn)
}

pub fn open_file(path: &Path) -> Result<Connection, Error> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(path)?;
    migrate(&conn)?;
    Ok(conn)
}

/// ID akun baru (UUID v4).
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Referensi secret untuk kolom `secret_ref`: hanya penunjuk, bukan secret.
pub fn keyring_ref(account_id: &str) -> String {
    format!("keyring:{account_id}")
}

fn tls_to_str(t: TlsMode) -> &'static str {
    match t {
        TlsMode::Implicit => "implicit",
        TlsMode::StartTls => "starttls",
    }
}

fn tls_from_str(s: &str) -> Result<TlsMode, Error> {
    match s {
        "implicit" => Ok(TlsMode::Implicit),
        "starttls" => Ok(TlsMode::StartTls),
        other => Err(Error::UnknownTls(other.to_string())),
    }
}

/// Akun + referensi secret-nya, sesuai yang tersimpan di database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAccount {
    pub account: Account,
    pub secret_ref: Option<String>,
}

struct AccountRow {
    id: String,
    email: String,
    display_name: Option<String>,
    imap_host: String,
    imap_port: i64,
    imap_tls: String,
    smtp_host: String,
    smtp_port: i64,
    smtp_tls: String,
    enabled: bool,
    is_default: bool,
    secret_ref: Option<String>,
}

fn row_to_account(row: &Row<'_>) -> rusqlite::Result<AccountRow> {
    Ok(AccountRow {
        id: row.get(0)?,
        email: row.get(1)?,
        display_name: row.get(2)?,
        imap_host: row.get(3)?,
        imap_port: row.get(4)?,
        imap_tls: row.get(5)?,
        smtp_host: row.get(6)?,
        smtp_port: row.get(7)?,
        smtp_tls: row.get(8)?,
        enabled: row.get::<_, i64>(9)? != 0,
        is_default: row.get::<_, i64>(10)? != 0,
        secret_ref: row.get(11)?,
    })
}

fn account_row_to_stored(r: AccountRow) -> Result<StoredAccount, Error> {
    Ok(StoredAccount {
        account: Account {
            id: r.id,
            email: r.email,
            display_name: r.display_name,
            imap: ImapConfig {
                host: r.imap_host,
                port: r.imap_port as u16,
                tls: tls_from_str(&r.imap_tls)?,
            },
            smtp: SmtpConfig {
                host: r.smtp_host,
                port: r.smtp_port as u16,
                tls: tls_from_str(&r.smtp_tls)?,
            },
            enabled: r.enabled,
            is_default: r.is_default,
        },
        secret_ref: r.secret_ref,
    })
}

const SELECT_ALL: &str = "SELECT id, email, display_name, imap_host, imap_port, imap_tls, smtp_host, smtp_port, smtp_tls, enabled, is_default, secret_ref FROM accounts ORDER BY email";

/// CRUD akun di atas satu koneksi SQLite.
pub struct AccountRepo<'c> {
    conn: &'c Connection,
}

impl<'c> AccountRepo<'c> {
    pub fn new(conn: &'c Connection) -> Self {
        Self { conn }
    }

    pub fn all(&self) -> Result<Vec<StoredAccount>, Error> {
        let mut stmt = self.conn.prepare(SELECT_ALL)?;
        let rows: Vec<AccountRow> = stmt
            .query_map([], row_to_account)?
            .collect::<Result<_, _>>()?;
        rows.into_iter().map(account_row_to_stored).collect()
    }

    pub fn get(&self, id: &str) -> Result<Option<StoredAccount>, Error> {
        let mut stmt = self.conn.prepare(&format!("{SELECT_ALL} WHERE id = ?1"))?;
        let mut rows = stmt.query_map(params![id], row_to_account)?;
        match rows.next() {
            None => Ok(None),
            Some(r) => Ok(Some(account_row_to_stored(r?)?)),
        }
    }

    pub fn exists(&self, id: &str) -> Result<bool, Error> {
        Ok(self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM accounts WHERE id = ?1",
                params![id],
                |r| r.get::<_, i64>(0),
            )?
            > 0)
    }

    pub fn insert(&self, stored: &StoredAccount) -> Result<(), Error> {
        stored.account.validate()?;
        self.conn.execute(
            "INSERT INTO accounts (id, email, display_name, imap_host, imap_port, imap_tls, smtp_host, smtp_port, smtp_tls, enabled, is_default, secret_ref, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                stored.account.id,
                stored.account.email,
                stored.account.display_name,
                stored.account.imap.host,
                stored.account.imap.port as i64,
                tls_to_str(stored.account.imap.tls),
                stored.account.smtp.host,
                stored.account.smtp.port as i64,
                tls_to_str(stored.account.smtp.tls),
                stored.account.enabled as i64,
                stored.account.is_default as i64,
                stored.secret_ref,
                unix_now(),
            ],
        )?;
        Ok(())
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<(), Error> {
        let n = self.conn.execute(
            "UPDATE accounts SET enabled = ?1 WHERE id = ?2",
            params![enabled as i64, id],
        )?;
        if n == 0 {
            return Err(Error::NotFound(id.to_string()));
        }
        Ok(())
    }

    pub fn set_default(&self, id: &str) -> Result<(), Error> {
        if !self.exists(id)? {
            return Err(Error::NotFound(id.to_string()));
        }
        self.conn
            .execute("UPDATE accounts SET is_default = 0", [])?;
        self.conn.execute(
            "UPDATE accounts SET is_default = 1 WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn remove(&self, id: &str) -> Result<(), Error> {
        let n = self
            .conn
            .execute("DELETE FROM accounts WHERE id = ?1", params![id])?;
        if n == 0 {
            return Err(Error::NotFound(id.to_string()));
        }
        Ok(())
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn check_schema_version(found: u32) -> Result<(), Error> {
    if found == SCHEMA_VERSION {
        Ok(())
    } else {
        Err(Error::UnknownVersion(found))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_stored(id: &str, email: &str) -> StoredAccount {
        StoredAccount {
            account: Account::new(
                id,
                email,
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
            ),
            secret_ref: Some(keyring_ref(id)),
        }
    }

    #[test]
    fn ddl_contains_all_tables() {
        let ddl = ddl_v1();
        for table in [
            "schema_version",
            "accounts",
            "folders",
            "messages_cache",
            "sync_state",
            "settings_kv",
        ] {
            assert!(ddl.contains(table), "DDL tidak memuat tabel {table}");
        }
    }

    #[test]
    fn version_check() {
        assert!(check_schema_version(SCHEMA_VERSION).is_ok());
        assert!(matches!(
            check_schema_version(999),
            Err(Error::UnknownVersion(999))
        ));
    }

    #[test]
    fn migrate_is_idempotent() {
        let conn = open_in_memory().unwrap();
        migrate(&conn).unwrap();
        migrate(&conn).unwrap();
    }

    #[test]
    fn migrate_rejects_newer_version() {
        let conn = open_in_memory().unwrap();
        conn.execute(
            "UPDATE schema_version SET version = 999",
            [],
        )
        .unwrap();
        assert!(matches!(migrate(&conn), Err(Error::UnknownVersion(999))));
    }

    #[test]
    fn insert_and_list_roundtrip() {
        let conn = open_in_memory().unwrap();
        let repo = AccountRepo::new(&conn);
        repo.insert(&sample_stored("id-1", "budi@fork.id")).unwrap();
        repo.insert(&sample_stored("id-2", "ani@fork.id")).unwrap();
        let all = repo.all().unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].account.email, "ani@fork.id"); // ORDER BY email
        assert_eq!(all[1].secret_ref, Some("keyring:id-1".to_string()));
    }

    #[test]
    fn enable_disable_and_default_are_exclusive() {
        let conn = open_in_memory().unwrap();
        let repo = AccountRepo::new(&conn);
        repo.insert(&sample_stored("id-1", "budi@fork.id")).unwrap();
        repo.insert(&sample_stored("id-2", "ani@fork.id")).unwrap();
        repo.set_enabled("id-1", false).unwrap();
        assert!(!repo.get("id-1").unwrap().unwrap().account.enabled);
        repo.set_default("id-2").unwrap();
        repo.set_default("id-1").unwrap();
        assert!(repo.get("id-1").unwrap().unwrap().account.is_default);
        assert!(!repo.get("id-2").unwrap().unwrap().account.is_default);
    }

    #[test]
    fn missing_account_errors() {
        let conn = open_in_memory().unwrap();
        let repo = AccountRepo::new(&conn);
        assert!(repo.get("x").unwrap().is_none());
        assert!(matches!(
            repo.set_enabled("x", true),
            Err(Error::NotFound(_))
        ));
        assert!(matches!(repo.set_default("x"), Err(Error::NotFound(_))));
        assert!(matches!(repo.remove("x"), Err(Error::NotFound(_))));
    }

    #[test]
    fn remove_deletes() {
        let conn = open_in_memory().unwrap();
        let repo = AccountRepo::new(&conn);
        repo.insert(&sample_stored("id-1", "budi@fork.id")).unwrap();
        repo.remove("id-1").unwrap();
        assert!(repo.get("id-1").unwrap().is_none());
    }

    #[test]
    fn invalid_account_rejected() {
        let conn = open_in_memory().unwrap();
        let repo = AccountRepo::new(&conn);
        let mut bad = sample_stored("id-9", "bukan-email");
        bad.account.email = "bukan-email".to_string();
        assert!(repo.insert(&bad).is_err());
    }
}
