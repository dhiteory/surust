//! Penyimpanan secret (password/token).
//!
//! - [`SecretStore`]: batas agar kode aplikasi tidak terkunci ke backend.
//! - [`OsKeyring`]: implementasi produksi — Secret Service (Linux),
//!   Keychain (macOS), Credential Manager (Windows) via crate `keyring`.
//! - [`MemorySecrets`]: implementasi in-memory untuk test.
//!
//! Catatan desain (divergensi dari pimalaya, ADR-006): Himalaya memakai
//! `password.command` (shell-out ke `pass` dsb.) atau `password.raw`
//! (plaintext di config). Surust memilih OS keyring agar UX desktop
//! (tambah akun → tersimpan aman, impor settings → minta password ulang)
//! bekerja tanpa tool eksternal.

use std::collections::HashMap;
use std::sync::Mutex;

use surust_core::APP_ID;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SecretError {
    #[error("backend secret gagal: {0}")]
    Backend(String),
}

/// Batas penyimpanan secret. Semua method sinkron dan ringan.
pub trait SecretStore: Send + Sync {
    fn put(&self, account_id: &str, password: &str) -> Result<(), SecretError>;
    fn get(&self, account_id: &str) -> Result<Option<String>, SecretError>;
    fn delete(&self, account_id: &str) -> Result<(), SecretError>;
}

/// Penyimpanan in-memory (test; JANGAN dipakai produksi).
pub struct MemorySecrets {
    inner: Mutex<HashMap<String, String>>,
}

impl MemorySecrets {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, HashMap<String, String>>, SecretError> {
        self.inner
            .lock()
            .map_err(|e| SecretError::Backend(e.to_string()))
    }
}

impl Default for MemorySecrets {
    fn default() -> Self {
        Self::new()
    }
}

impl SecretStore for MemorySecrets {
    fn put(&self, account_id: &str, password: &str) -> Result<(), SecretError> {
        self.lock()?
            .insert(account_id.to_string(), password.to_string());
        Ok(())
    }

    fn get(&self, account_id: &str) -> Result<Option<String>, SecretError> {
        Ok(self.lock()?.get(account_id).cloned())
    }

    fn delete(&self, account_id: &str) -> Result<(), SecretError> {
        self.lock()?.remove(account_id);
        Ok(())
    }
}

/// Penyimpanan OS keyring. `service` = [`APP_ID`](surust_core::APP_ID),
/// `user` = id akun.
pub struct OsKeyring {
    service: String,
}

impl OsKeyring {
    pub fn new() -> Self {
        Self {
            service: APP_ID.to_string(),
        }
    }

    fn entry(&self, account_id: &str) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(&self.service, account_id)
            .map_err(|e| SecretError::Backend(e.to_string()))
    }
}

impl Default for OsKeyring {
    fn default() -> Self {
        Self::new()
    }
}

impl SecretStore for OsKeyring {
    fn put(&self, account_id: &str, password: &str) -> Result<(), SecretError> {
        self.entry(account_id)?
            .set_password(password)
            .map_err(|e| SecretError::Backend(e.to_string()))
    }

    fn get(&self, account_id: &str) -> Result<Option<String>, SecretError> {
        match self.entry(account_id)?.get_password() {
            Ok(pw) => Ok(Some(pw)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(other) => Err(SecretError::Backend(other.to_string())),
        }
    }

    fn delete(&self, account_id: &str) -> Result<(), SecretError> {
        match self.entry(account_id)?.delete_credential() {
            Ok(()) => Ok(()),
            Err(keyring::Error::NoEntry) => Ok(()),
            Err(other) => Err(SecretError::Backend(other.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_roundtrip() {
        let s = MemorySecrets::new();
        assert_eq!(s.get("a").unwrap(), None);
        s.put("a", "rahasia").unwrap();
        assert_eq!(s.get("a").unwrap(), Some("rahasia".to_string()));
        s.delete("a").unwrap();
        assert_eq!(s.get("a").unwrap(), None);
    }

    /// Butuh Secret Service (mis. gnome-keyring di sesi desktop).
    /// Jalan manual: `cargo test -p surust-storage -- --ignored`
    #[test]
    #[ignore = "butuh Secret Service (gnome-keyring)"]
    fn os_keyring_roundtrip() {
        let id = format!("surust-test-{}", crate::new_id());
        let s = OsKeyring::new();
        s.put(&id, "rahasia-test").unwrap();
        assert_eq!(s.get(&id).unwrap(), Some("rahasia-test".to_string()));
        s.delete(&id).unwrap();
        assert_eq!(s.get(&id).unwrap(), None);
    }
}
