//! Settings global berversion. Migrasi antar versi + settings per-akun
//! diimplementasikan di STAGE_05–06; tahap ini mengunci format + validasi.

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const SETTINGS_VERSION: u32 = 1;

#[derive(Debug, Error)]
pub enum Error {
    #[error("settings tidak valid: {0}")]
    Invalid(String),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalSettings {
    pub version: u32,
    pub sync_interval_min: u32,
    pub notify: bool,
    pub theme: Theme,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            sync_interval_min: 15,
            notify: true,
            theme: Theme::System,
        }
    }
}

impl GlobalSettings {
    pub fn validate(&self) -> Result<(), Error> {
        if self.version != SETTINGS_VERSION {
            return Err(Error::Invalid(format!(
                "version {} tidak didukung",
                self.version
            )));
        }
        if !(1..=1440).contains(&self.sync_interval_min) {
            return Err(Error::Invalid(format!(
                "sync_interval_min {} di luar 1..=1440",
                self.sync_interval_min
            )));
        }
        Ok(())
    }

    pub fn to_json(&self) -> Result<String, Error> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn from_json(s: &str) -> Result<Self, Error> {
        let v: Self = serde_json::from_str(s)?;
        v.validate()?;
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_default() {
        let s = GlobalSettings::default();
        let json = s.to_json().unwrap();
        assert_eq!(GlobalSettings::from_json(&json).unwrap(), s);
    }

    #[test]
    fn bad_interval_rejected() {
        let s = GlobalSettings {
            sync_interval_min: 0,
            ..GlobalSettings::default()
        };
        assert!(s.validate().is_err());
        assert!(GlobalSettings::from_json(&s.to_json().unwrap()).is_err());
    }

    #[test]
    fn wrong_version_rejected() {
        let s = GlobalSettings {
            version: 999,
            ..GlobalSettings::default()
        };
        assert!(s.validate().is_err());
    }

    #[test]
    fn corrupt_json_rejected() {
        assert!(GlobalSettings::from_json("{bukan json").is_err());
    }
}
