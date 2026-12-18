#![allow(dead_code)]

//! Secret storage boundary.
//!
//! Production uses the OS keychain. The private device key and platform
//! sessions must never be written to the config file, logs or crash reports.
//! `MemoryStore` exists for tests.

use std::collections::HashMap;

pub const SERVICE: &str = "orbiobot-desktop";
pub const DEVICE_PRIVATE_KEY: &str = "device-private-key";
pub const FANSLY_SESSION: &str = "fansly-session";
pub const ONLYFANS_SESSION: &str = "onlyfans-session";

pub trait SecretStore {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&mut self, key: &str, value: String);
    fn delete(&mut self, key: &str);
}

#[derive(Debug, Default)]
pub struct MemoryStore {
    values: HashMap<String, String>,
}

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Option<String> {
        self.values.get(key).cloned()
    }

    fn set(&mut self, key: &str, value: String) {
        self.values.insert(key.to_string(), value);
    }

    fn delete(&mut self, key: &str) {
        self.values.remove(key);
    }
}

/// OS keychain adapter. Linux uses Secret Service (GNOME Keyring or KWallet),
/// macOS uses Keychain, and Windows uses Credential Manager.
pub struct KeyringStore {
    service: String,
}

impl Default for KeyringStore {
    fn default() -> Self {
        Self::new(SERVICE)
    }
}

impl KeyringStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, key: &str) -> Option<keyring::Entry> {
        match keyring::Entry::new(&self.service, key) {
            Ok(entry) => Some(entry),
            Err(error) => {
                eprintln!("[keychain] could not open entry {key}: {error}");
                None
            }
        }
    }
}

impl SecretStore for KeyringStore {
    fn get(&self, key: &str) -> Option<String> {
        let entry = self.entry(key)?;
        match entry.get_password() {
            Ok(value) => Some(value),
            Err(keyring::Error::NoEntry) => None,
            Err(error) => {
                eprintln!("[keychain] could not read {key}: {error}");
                None
            }
        }
    }

    fn set(&mut self, key: &str, value: String) {
        let Some(entry) = self.entry(key) else {
            return;
        };
        if let Err(error) = entry.set_password(&value) {
            eprintln!("[keychain] could not store {key}: {error}");
        }
    }

    fn delete(&mut self, key: &str) {
        let Some(entry) = self.entry(key) else {
            return;
        };
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {}
            Err(error) => eprintln!("[keychain] could not delete {key}: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trips_values() {
        let mut store = MemoryStore::default();
        assert!(store.get(FANSLY_SESSION).is_none());
        store.set(FANSLY_SESSION, "session".to_string());
        assert_eq!(store.get(FANSLY_SESSION).as_deref(), Some("session"));
        store.delete(FANSLY_SESSION);
        assert!(store.get(FANSLY_SESSION).is_none());
    }
}
