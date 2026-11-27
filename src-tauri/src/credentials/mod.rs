//! In-memory credential store (`contract.md` §5.1, P1b).
//!
//! Scope for this phase: one-shot credentials live **only** in this process.
//! There is no keychain backend yet, so `persist: true` must fail with
//! `credentialStoreUnavailable` rather than silently keeping the secret in RAM
//! and calling it "saved".
//!
//! Security properties this module is responsible for:
//! - a secret never appears in `Debug`, error messages, logs or any IPC result;
//! - secrets are zeroized on overwrite, clear and drop;
//! - the map is keyed by `hostId` and cleared when a host's auth method or key
//!   path changes, because a stale secret would authenticate with the wrong
//!   material.
//!
//! What this module deliberately does not do: return the secret to the webview.
//! The only reads are `configured()` / `persisted()`, which expose booleans.

use std::collections::HashMap;

use zeroize::Zeroizing;

use crate::types::hosts::{AuthKind, CredentialInput};

/// A stored secret. `Zeroizing` wipes the buffer when the value is dropped or
/// replaced, so a long-lived map does not keep plaintext around after a clear.
type Secret = Zeroizing<String>;

/// Where a credential came from. Kept separate from the secret itself so a
/// status read never has to touch the bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialOrigin {
    /// Entered in this process; gone on exit.
    Memory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CredentialStatusSnapshot {
    pub configured: bool,
    pub persisted: bool,
}

/// Credential store failure. Never carries the secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialError {
    /// `persist: true` requested while no keychain backend exists (P1b).
    PersistUnavailable,
    /// The credential kind does not match the host's `authKind`.
    Mismatch,
    /// Empty, whitespace-only, or over the length cap.
    InvalidLength,
}

#[derive(Default)]
pub struct CredentialStore {
    secrets: HashMap<String, (Secret, CredentialOrigin)>,
}

impl CredentialStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Stores a one-shot credential for a host.
    ///
    /// `auth_kind` is the host's persisted auth method; a `Password` input for a
    /// private-key host (or vice versa) is rejected instead of being stored and
    /// used later with the wrong material.
    ///
    /// `persist: true` is rejected while only the memory backend exists.
    pub fn set(
        &mut self,
        host_id: &str,
        auth_kind: AuthKind,
        credential: CredentialInput,
        persist: bool,
    ) -> Result<CredentialStatusSnapshot, CredentialError> {
        if persist {
            // Fail closed: do not keep the secret and claim it was saved.
            return Err(CredentialError::PersistUnavailable);
        }

        let value = match (auth_kind, credential) {
            (AuthKind::Password, CredentialInput::Password { password }) => password,
            (AuthKind::PrivateKey, CredentialInput::PrivateKeyPassphrase { passphrase }) => {
                passphrase
            }
            // Kind mismatch: never store material that cannot authenticate this
            // host, and never "fix" it up by guessing.
            _ => return Err(CredentialError::Mismatch),
        };

        if value.trim().is_empty() || value.chars().count() > MAX_SECRET_CHARS {
            // `value` is dropped here; no copy has been made.
            return Err(CredentialError::InvalidLength);
        }

        // Overwriting replaces the previous value; the old `Zeroizing` string is
        // dropped (and wiped) here.
        self.secrets.insert(
            host_id.to_string(),
            (Secret::new(value), CredentialOrigin::Memory),
        );

        Ok(CredentialStatusSnapshot {
            configured: true,
            persisted: false,
        })
    }

    /// Status for a host. Never touches or copies the secret.
    pub fn status(&self, host_id: &str) -> CredentialStatusSnapshot {
        CredentialStatusSnapshot {
            configured: self.secrets.contains_key(host_id),
            // The memory backend never persists anything.
            persisted: false,
        }
    }

    /// True when a usable secret exists. Used by the connect flow in P1c.
    pub fn is_configured(&self, host_id: &str) -> bool {
        self.secrets.contains_key(host_id)
    }

    /// Removes and zeroizes a host's credential. Returns whether one existed.
    pub fn clear(&mut self, host_id: &str) -> bool {
        self.secrets.remove(host_id).is_some()
    }

    /// Drops every credential. Called on shutdown and when the runtime resets.
    pub fn clear_all(&mut self) {
        self.secrets.clear();
    }

    /// Number of hosts with a stored secret. Diagnostics only; no secret data.
    pub fn len(&self) -> usize {
        self.secrets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.secrets.is_empty()
    }
}

/// Upper bound mirrors the command-layer validation so a huge paste cannot be
/// parked in memory even if the IPC layer is bypassed.
const MAX_SECRET_CHARS: usize = 4096;

#[cfg(test)]
mod tests {
    use super::*;

    fn password(value: &str) -> CredentialInput {
        CredentialInput::Password {
            password: value.to_string(),
        }
    }

    fn passphrase(value: &str) -> CredentialInput {
        CredentialInput::PrivateKeyPassphrase {
            passphrase: value.to_string(),
        }
    }

    #[test]
    fn set_then_status_reports_configured_but_never_persisted() {
        let mut store = CredentialStore::new();
        let status = store
            .set("host-1", AuthKind::Password, password("hunter2"), false)
            .unwrap();

        assert!(status.configured);
        // P1b has no keychain: a memory credential must never claim persistence.
        assert!(!status.persisted);
        assert!(store.is_configured("host-1"));
    }

    #[test]
    fn status_of_unknown_host_is_not_configured() {
        let store = CredentialStore::new();
        let status = store.status("missing");
        assert!(!status.configured);
        assert!(!status.persisted);
    }

    #[test]
    fn persist_true_fails_closed_and_stores_nothing() {
        let mut store = CredentialStore::new();
        let error = store
            .set("host-1", AuthKind::Password, password("hunter2"), true)
            .unwrap_err();

        assert_eq!(error, CredentialError::PersistUnavailable);
        // The secret must not be retained when the persist request is refused.
        assert!(!store.is_configured("host-1"));
        assert!(store.is_empty());
    }

    #[test]
    fn password_for_private_key_host_is_rejected() {
        let mut store = CredentialStore::new();
        let error = store
            .set("host-1", AuthKind::PrivateKey, password("hunter2"), false)
            .unwrap_err();
        assert_eq!(error, CredentialError::Mismatch);
        assert!(!store.is_configured("host-1"));
    }

    #[test]
    fn passphrase_for_password_host_is_rejected() {
        let mut store = CredentialStore::new();
        let error = store
            .set("host-1", AuthKind::Password, passphrase("secret"), false)
            .unwrap_err();
        assert_eq!(error, CredentialError::Mismatch);
    }

    #[test]
    fn empty_or_blank_secret_is_rejected() {
        let mut store = CredentialStore::new();
        assert_eq!(
            store
                .set("h", AuthKind::Password, password(""), false)
                .unwrap_err(),
            CredentialError::InvalidLength
        );
        assert_eq!(
            store
                .set("h", AuthKind::Password, password("    "), false)
                .unwrap_err(),
            CredentialError::InvalidLength
        );
        assert!(!store.is_configured("h"));
    }

    #[test]
    fn overlong_secret_is_rejected() {
        let mut store = CredentialStore::new();
        let too_long = "a".repeat(MAX_SECRET_CHARS + 1);
        assert_eq!(
            store
                .set("h", AuthKind::Password, password(&too_long), false)
                .unwrap_err(),
            CredentialError::InvalidLength
        );
    }

    #[test]
    fn clear_removes_one_host_only() {
        let mut store = CredentialStore::new();
        store
            .set("a", AuthKind::Password, password("one"), false)
            .unwrap();
        store
            .set("b", AuthKind::Password, password("two"), false)
            .unwrap();

        assert!(store.clear("a"));
        assert!(!store.is_configured("a"));
        assert!(store.is_configured("b"));
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn clear_all_empties_the_store() {
        let mut store = CredentialStore::new();
        store
            .set("a", AuthKind::Password, password("one"), false)
            .unwrap();
        store
            .set("b", AuthKind::PrivateKey, passphrase("two"), false)
            .unwrap();
        store.clear_all();
        assert!(store.is_empty());
    }

    #[test]
    fn overwrite_replaces_the_previous_secret() {
        let mut store = CredentialStore::new();
        store
            .set("h", AuthKind::Password, password("first"), false)
            .unwrap();
        store
            .set("h", AuthKind::Password, password("second"), false)
            .unwrap();
        // Still configured, and only one entry remains for the host.
        assert!(store.is_configured("h"));
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn debug_output_never_contains_the_secret() {
        let mut store = CredentialStore::new();
        store
            .set(
                "h",
                AuthKind::Password,
                password("super-secret-value"),
                false,
            )
            .unwrap();

        // The store holds no `Debug` field that prints secrets, but assert the
        // observable surface explicitly so a future derive cannot regress it.
        let debug = format!("{:?}", store.status("h"));
        assert!(!debug.contains("super-secret-value"));

        let input = password("super-secret-value");
        let input_debug = format!("{:?}", input);
        assert!(!input_debug.contains("super-secret-value"));
    }
}
