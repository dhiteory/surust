//! Skema SQLite Surust. Eksekusi via rusqlite diwiring di STAGE_02;
//! tahap ini hanya mengunci DDL + versi skema agar bisa di-review.

use thiserror::Error;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("versi skema tak dikenal: {0} (diharapkan {SCHEMA_VERSION})")]
    UnknownVersion(u32),
}

/// DDL skema v1. Dijalankan dalam satu transaksi saat database dibuat.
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
        PRIMARY KEY (account_id, name)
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
}
