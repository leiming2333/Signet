//! Host credential store (`contract.md` §5.1).
//!
//! Two tiers share one API:
//! - **memory**: one-shot credentials entered for this process;
//! - **OS keychain**: credentials the user explicitly chose to persist.
//!
//! Security properties this module is responsible for:
//! - a secret never appears in `Debug`, error messages, logs or any IPC result;
//! - secrets are zeroized on overwrite, clear and drop;
//! - a persisted secret is read only for a single connect attempt and is
//!   wrapped in `Zeroizing`;
//! - a keychain failure is reported as `credentialStoreUnavailable`; the store
//!   never silently downgrades a persist request to memory.
//!
//! What this module deliberately does not do: return the secret to the webview.
//! The only reads through IPC are `configured` / `persisted` booleans.

use std::collections::HashMap;
use std::sync::Arc;

use zeroize::Zeroizing;

use crate::types::hosts::{AuthKind, CredentialInput};

/// A stored secret. `Zeroizing` wipes the buffer when the value is dropped or
/// replaced, so a long-lived map does not keep plaintext around after a clear.
type Secret = Zeroizing<String>;

/// Keychain account prefix. The suffix is the host UUID, which is not secret.
const HOST_KEYRING_PREFIX: &str = "host-credential-v1-";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CredentialStatusSnapshot {
    pub configured: bool,
    pub persisted: bool,
}

/// Credential store failure. Never carries the secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialError {
    /// `persist: true` was requested but the keychain write failed.
    PersistUnavailable,
    /// A persisted credential exists but the keychain read failed.
    StoreUnavailable,
    /// The credential kind does not match the host's `authKind`.
    Mismatch,
    /// Empty, whitespace-only, or over the length cap.
    InvalidLength,
}

/// Narrow seam over the OS keychain so tests never touch the real credential
/// manager and a failing backend can be exercised deterministically.
trait SecretVault: Send + Sync {
    fn set(&self, host_id: &str, secret: &str) -> Result<(), ()>;
    fn get(&self, host_id: &str) -> Result<Option<Zeroizing<String>>, ()>;
    /// Returns whether an entry existed. `NoEntry` is a successful `false`.
    fn delete(&self, host_id: &str) -> Result<bool, ()>;
}

struct KeychainVault;

impl SecretVault for KeychainVault {
    fn set(&self, host_id: &str, secret: &str) -> Result<(), ()> {
        host_entry(host_id)?.set_password(secret).map_err(|_| ())
    }

    fn get(&self, host_id: &str) -> Result<Option<Zeroizing<String>>, ()> {
        match host_entry(host_id)?.get_password() {
            Ok(value) if value.is_empty() => Ok(None),
            Ok(value) => Ok(Some(Zeroizing::new(value))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(()),
        }
    }

    fn delete(&self, host_id: &str) -> Result<bool, ()> {
        match host_entry(host_id)?.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(_) => Err(()),
        }
    }
}

fn host_entry(host_id: &str) -> Result<keyring::Entry, ()> {
    keyring::Entry::new(
        crate::audit::keys::KEYRING_SERVICE,
        &format!("{HOST_KEYRING_PREFIX}{host_id}"),
    )
    .map_err(|_| ())
}

/// Backend for tests and for `CredentialStore::memory_only`: no secret ever
/// leaves the process, and a persist request fails closed.
struct MemoryOnlyVault;

impl SecretVault for MemoryOnlyVault {
    fn set(&self, _host_id: &str, _secret: &str) -> Result<(), ()> {
        Err(())
    }

    fn get(&self, _host_id: &str) -> Result<Option<Zeroizing<String>>, ()> {
        Ok(None)
    }

    fn delete(&self, _host_id: &str) -> Result<bool, ()> {
        Ok(false)
    }
}

pub struct CredentialStore {
    secrets: HashMap<String, Secret>,
    vault: Arc<dyn SecretVault>,
}

impl Default for CredentialStore {
    fn default() -> Self {
        Self::new()
    }
}

impl CredentialStore {
    /// Production store: persisted credentials go to the OS keychain.
    pub fn new() -> Self {
        Self::with_vault(Arc::new(KeychainVault))
    }

    /// Memory-only store for tests and offline tooling. `persist: true` fails
    /// with `PersistUnavailable`; it never claims a secret was saved.
    pub fn memory_only() -> Self {
        Self::with_vault(Arc::new(MemoryOnlyVault))
    }

    fn with_vault(vault: Arc<dyn SecretVault>) -> Self {
        Self {
            secrets: HashMap::new(),
            vault,
        }
    }

    /// Stores a credential for a host.
    ///
    /// `auth_kind` is the host's persisted auth method; a `Password` input for a
    /// private-key host (or vice versa) is rejected instead of being stored and
    /// used later with the wrong material.
    ///
    /// With `persist: true` the secret goes to the OS keychain and is not kept
    /// in memory; a write failure is returned as `PersistUnavailable`.
    pub fn set(
        &mut self,
        host_id: &str,
        auth_kind: AuthKind,
        credential: CredentialInput,
        persist: bool,
    ) -> Result<CredentialStatusSnapshot, CredentialError> {
        let (value, provided_kind) = match credential {
            CredentialInput::Password { password } => {
                (Zeroizing::new(password), AuthKind::Password)
            }
            CredentialInput::PrivateKeyPassphrase { passphrase } => {
                (Zeroizing::new(passphrase), AuthKind::PrivateKey)
            }
        };

        // Kind mismatch: never store material that cannot authenticate this
        // host, and never "fix" it up by guessing. The value is zeroized on drop.
        if auth_kind != provided_kind {
            return Err(CredentialError::Mismatch);
        }

        if value.trim().is_empty() || value.chars().count() > MAX_SECRET_CHARS {
            // `value` is zeroized when the early return drops it.
            return Err(CredentialError::InvalidLength);
        }

        if persist {
            self.vault
                .set(host_id, value.as_str())
                .map_err(|_| CredentialError::PersistUnavailable)?;
            // One copy only: the keychain is now authoritative. Removing a
            // previous memory value also wipes it.
            self.secrets.remove(host_id);
            return Ok(CredentialStatusSnapshot {
                configured: true,
                persisted: true,
            });
        }

        // A new memory credential replaces any persisted one. Deleting the
        // keychain entry prevents an old secret from resurfacing after restart.
        let _ = self.vault.delete(host_id);
        self.secrets.insert(host_id.to_string(), value);

        Ok(CredentialStatusSnapshot {
            configured: true,
            persisted: false,
        })
    }

    /// Status for a host. Never exposes the secret itself.
    ///
    /// A keychain read failure is treated as "not configured" so the UI asks
    /// for a credential again; the connect path reports the failure explicitly.
    pub fn status(&self, host_id: &str) -> CredentialStatusSnapshot {
        if self.secrets.contains_key(host_id) {
            return CredentialStatusSnapshot {
                configured: true,
                persisted: false,
            };
        }
        match self.vault.get(host_id) {
            Ok(Some(_)) => CredentialStatusSnapshot {
                configured: true,
                persisted: true,
            },
            _ => CredentialStatusSnapshot {
                configured: false,
                persisted: false,
            },
        }
    }

    /// True when a usable secret exists. Used by the connect flow.
    pub fn is_configured(&self, host_id: &str) -> bool {
        self.status(host_id).configured
    }

    /// Copies a secret out for a single connect attempt.
    ///
    /// The caller receives a `Zeroizing` wrapper, so the copy is wiped when the
    /// attempt ends. This is the only read path that yields secret bytes; it must
    /// never be routed into an IPC result or an error message.
    pub fn copy_secret(&self, host_id: &str) -> Result<Option<Zeroizing<String>>, CredentialError> {
        if let Some(secret) = self.secrets.get(host_id) {
            return Ok(Some(Zeroizing::new(secret.as_str().to_string())));
        }
        self.vault
            .get(host_id)
            .map_err(|_| CredentialError::StoreUnavailable)
    }

    /// Removes a host's credential from both tiers. Returns whether one existed.
    pub fn clear(&mut self, host_id: &str) -> bool {
        let removed_memory = self.secrets.remove(host_id).is_some();
        // Best effort: host management must not be blocked by a keychain
        // outage. If the backend recovers, the entry may still be visible in
        // status; a later set/clear retries the deletion.
        let removed_keychain = self.vault.delete(host_id).unwrap_or(false);
        removed_memory || removed_keychain
    }

    /// Drops in-memory credentials. Persisted keychain entries intentionally
    /// survive restarts; use `clear(host_id)` to delete one.
    pub fn clear_all(&mut self) {
        self.secrets.clear();
    }

    /// Number of hosts with an in-memory secret. Diagnostics only.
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

/// LLM API keys in the OS keychain (`contract.md` §5.5, v2.0).
///
/// Every saved provider owns one account. Keys are never returned to the
/// webview, never logged, and never kept in SQLite. Only `configured` is
/// exposed.
///
/// The pre-v2 build used one fixed account. A provider migrated from those
/// settings keeps that account (`llm-api-key-v1`) so the existing key does not
/// have to be read or copied; new providers use `llm-api-key-v2-{providerId}`.
pub const LEGACY_LLM_KEYRING_ACCOUNT: &str = "llm-api-key-v1";
const LLM_KEYRING_PREFIX: &str = "llm-api-key-v2-";

/// Keychain account for one provider. The id is a UUID, not a secret.
pub fn llm_provider_key_account(provider_id: &str) -> String {
    format!("{LLM_KEYRING_PREFIX}{provider_id}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmKeyError {
    /// The OS keychain is not usable; the caller must fail as
    /// `credentialStoreUnavailable` instead of pretending the key is stored.
    Unavailable,
    /// Empty, whitespace-only, control characters or over the length cap.
    InvalidLength,
}

impl std::fmt::Display for LlmKeyError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("LLM key unavailable")
    }
}

fn llm_entry(account: &str) -> Result<keyring::Entry, LlmKeyError> {
    keyring::Entry::new(crate::audit::keys::KEYRING_SERVICE, account)
        .map_err(|_| LlmKeyError::Unavailable)
}

/// Whether an API key is stored for one provider account. No bytes leave the
/// keychain.
pub fn llm_api_key_configured(account: &str) -> Result<bool, LlmKeyError> {
    let entry = llm_entry(account)?;
    match entry.get_password() {
        Ok(value) => Ok(!value.is_empty()),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(_) => Err(LlmKeyError::Unavailable),
    }
}

/// Reads the stored API key for one provider request.
///
/// The caller wraps it in `Zeroizing` and drops it when the request ends. This
/// is the only path that yields the key; it must never reach an IPC result, an
/// error message or a log line.
pub fn llm_api_key(account: &str) -> Result<Option<Zeroizing<String>>, LlmKeyError> {
    let entry = llm_entry(account)?;
    match entry.get_password() {
        Ok(value) if value.is_empty() => Ok(None),
        Ok(value) => Ok(Some(Zeroizing::new(value))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err(LlmKeyError::Unavailable),
    }
}

/// Validates and stores one API key under one provider account.
pub fn set_llm_api_key(account: &str, api_key: &str) -> Result<(), LlmKeyError> {
    let value = api_key.trim();
    if value.is_empty()
        || value.chars().count() > MAX_SECRET_CHARS
        || value.chars().any(|character| character.is_control())
    {
        return Err(LlmKeyError::InvalidLength);
    }
    llm_entry(account)?
        .set_password(value)
        .map_err(|_| LlmKeyError::Unavailable)
}

/// Deletes the stored API key for one provider. Idempotent.
pub fn clear_llm_api_key(account: &str) -> Result<(), LlmKeyError> {
    match llm_entry(account)?.delete_credential() {
        Ok(()) => Ok(()),
        // Nothing stored: clearing is still a success.
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err(LlmKeyError::Unavailable),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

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

    /// Deterministic stand-in for the OS keychain. Never used in production.
    #[derive(Default)]
    struct FakeVault {
        entries: Mutex<HashMap<String, String>>,
        fail_reads: bool,
        fail_writes: bool,
    }

    impl FakeVault {
        fn stored(&self, host_id: &str) -> Option<String> {
            self.entries.lock().unwrap().get(host_id).cloned()
        }
    }

    impl SecretVault for FakeVault {
        fn set(&self, host_id: &str, secret: &str) -> Result<(), ()> {
            if self.fail_writes {
                return Err(());
            }
            self.entries
                .lock()
                .unwrap()
                .insert(host_id.to_string(), secret.to_string());
            Ok(())
        }

        fn get(&self, host_id: &str) -> Result<Option<Zeroizing<String>>, ()> {
            if self.fail_reads {
                return Err(());
            }
            Ok(self
                .entries
                .lock()
                .unwrap()
                .get(host_id)
                .cloned()
                .map(Zeroizing::new))
        }

        fn delete(&self, host_id: &str) -> Result<bool, ()> {
            Ok(self.entries.lock().unwrap().remove(host_id).is_some())
        }
    }

    fn store_with(vault: Arc<FakeVault>) -> CredentialStore {
        CredentialStore::with_vault(vault)
    }

    #[test]
    fn memory_credential_reports_configured_but_not_persisted() {
        let mut store = CredentialStore::memory_only();
        let status = store
            .set("host-1", AuthKind::Password, password("hunter2"), false)
            .unwrap();

        assert!(status.configured);
        assert!(!status.persisted);
        assert!(store.is_configured("host-1"));
    }

    #[test]
    fn status_of_unknown_host_is_not_configured() {
        let store = CredentialStore::memory_only();
        let status = store.status("missing");
        assert!(!status.configured);
        assert!(!status.persisted);
    }

    #[test]
    fn memory_only_backend_rejects_persist_and_stores_nothing() {
        let mut store = CredentialStore::memory_only();
        let error = store
            .set("host-1", AuthKind::Password, password("hunter2"), true)
            .unwrap_err();

        assert_eq!(error, CredentialError::PersistUnavailable);
        // The secret must not be retained when the persist request is refused.
        assert!(!store.is_configured("host-1"));
        assert!(store.is_empty());
    }

    #[test]
    fn persisted_credential_survives_a_restart_and_never_lives_in_memory() {
        let vault = Arc::new(FakeVault::default());
        let mut store = store_with(Arc::clone(&vault));
        let status = store
            .set("host-1", AuthKind::Password, password("hunter2"), true)
            .unwrap();

        assert!(status.configured);
        assert!(status.persisted);
        assert_eq!(vault.stored("host-1").as_deref(), Some("hunter2"));
        // Only the keychain holds the secret; the process map stays empty.
        assert!(store.is_empty());
        assert_eq!(
            store
                .copy_secret("host-1")
                .unwrap()
                .expect("secret")
                .as_str(),
            "hunter2"
        );

        // A fresh store over the same vault models an application restart.
        let restarted = store_with(Arc::clone(&vault));
        let status = restarted.status("host-1");
        assert!(status.configured);
        assert!(status.persisted);
        assert_eq!(
            restarted
                .copy_secret("host-1")
                .unwrap()
                .expect("secret")
                .as_str(),
            "hunter2"
        );
    }

    #[test]
    fn persist_write_failure_fails_closed() {
        let vault = Arc::new(FakeVault {
            fail_writes: true,
            ..FakeVault::default()
        });
        let mut store = store_with(Arc::clone(&vault));

        assert_eq!(
            store
                .set("host-1", AuthKind::Password, password("hunter2"), true)
                .unwrap_err(),
            CredentialError::PersistUnavailable
        );
        assert!(!store.is_configured("host-1"));
        assert!(store.is_empty());
        assert_eq!(vault.stored("host-1"), None);
    }

    #[test]
    fn keychain_read_failure_is_reported_instead_of_hidden() {
        let vault = Arc::new(FakeVault {
            fail_reads: true,
            ..FakeVault::default()
        });
        let store = store_with(vault);

        assert_eq!(
            store.copy_secret("host-1").unwrap_err(),
            CredentialError::StoreUnavailable
        );
        // Status degrades to "not configured" so the UI asks again.
        assert!(!store.status("host-1").configured);
    }

    #[test]
    fn clear_removes_a_persisted_entry() {
        let vault = Arc::new(FakeVault::default());
        let mut store = store_with(Arc::clone(&vault));
        store
            .set("host-1", AuthKind::Password, password("hunter2"), true)
            .unwrap();

        assert!(store.clear("host-1"));
        assert_eq!(vault.stored("host-1"), None);
        assert!(!store_with(Arc::clone(&vault)).is_configured("host-1"));
    }

    #[test]
    fn memory_credential_replaces_a_persisted_entry() {
        let vault = Arc::new(FakeVault::default());
        let mut store = store_with(Arc::clone(&vault));
        store
            .set("host-1", AuthKind::Password, password("old"), true)
            .unwrap();
        store
            .set("host-1", AuthKind::Password, password("new"), false)
            .unwrap();

        let status = store.status("host-1");
        assert!(status.configured);
        assert!(!status.persisted);
        assert_eq!(
            store
                .copy_secret("host-1")
                .unwrap()
                .expect("secret")
                .as_str(),
            "new"
        );
        // The old persisted value must not resurface after restart.
        assert_eq!(vault.stored("host-1"), None);
        assert!(!store_with(Arc::clone(&vault)).is_configured("host-1"));
    }

    #[test]
    fn clear_all_keeps_persisted_entries() {
        let vault = Arc::new(FakeVault::default());
        let mut store = store_with(Arc::clone(&vault));
        store
            .set("host-1", AuthKind::Password, password("hunter2"), true)
            .unwrap();
        store.clear_all();

        assert!(store.is_empty());
        assert!(store.is_configured("host-1"));
        assert_eq!(vault.stored("host-1").as_deref(), Some("hunter2"));
    }

    #[test]
    fn password_for_private_key_host_is_rejected() {
        let mut store = CredentialStore::memory_only();
        let error = store
            .set("host-1", AuthKind::PrivateKey, password("hunter2"), false)
            .unwrap_err();
        assert_eq!(error, CredentialError::Mismatch);
        assert!(!store.is_configured("host-1"));
    }

    #[test]
    fn passphrase_for_password_host_is_rejected() {
        let mut store = CredentialStore::memory_only();
        let error = store
            .set("host-1", AuthKind::Password, passphrase("secret"), false)
            .unwrap_err();
        assert_eq!(error, CredentialError::Mismatch);
    }

    #[test]
    fn empty_or_blank_secret_is_rejected() {
        let mut store = CredentialStore::memory_only();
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
        let mut store = CredentialStore::memory_only();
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
        let mut store = CredentialStore::memory_only();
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
    fn overwrite_replaces_the_previous_secret() {
        let mut store = CredentialStore::memory_only();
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
        let mut store = CredentialStore::memory_only();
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
