//! Audit key management (`contract.md` §10.3).
//!
//! One 32-byte master key lives in the OS keychain. Two purpose-bound keys are
//! derived from it with HKDF-SHA256, so a leaked chain key cannot decrypt command
//! ciphertext and vice versa.
//!
//! A provider is injected instead of calling the keychain directly: tests use
//! in-memory keys, and a machine without a usable keychain degrades to
//! `auditKeyUnavailable` instead of fabricating a key on disk.

use aes_gcm::aead::Generate;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

/// Keychain service name for every Signet secret (audit master key, host
/// credentials, LLM API key).
///
/// This is an *address*, not key material: the legacy `com.sshai.app` service is
/// read once by [`crate::migration`] and copied here, so existing secrets keep
/// working after the rename.
pub const KEYRING_SERVICE: &str = "com.signet.app";
/// Service name used by the pre-rename `SSHAI` build. Read-only: the migration
/// copies from here and never deletes the original.
pub const LEGACY_KEYRING_SERVICE: &str = "com.sshai.app";
pub const KEYRING_ACCOUNT: &str = "audit-master-v1";

// Frozen HKDF `info` strings. They bind the master key to the two derived
// purpose keys; changing them re-derives different keys and makes every existing
// audit row unverifiable. Product renaming must not touch these.
const CHAIN_INFO: &[u8] = b"sshai-audit-chain-v1";
const COMMAND_INFO: &[u8] = b"sshai-audit-command-v1";

/// Key material failure. The message is deliberately generic: a keychain error
/// can name the account or the credential backend, which is not for the webview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyError;

impl std::fmt::Display for KeyError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("audit key unavailable")
    }
}

impl std::error::Error for KeyError {}

pub trait AuditKeyProvider: Send + Sync {
    fn master_key(&self) -> Result<Zeroizing<Vec<u8>>, KeyError>;
}

/// OS keychain backed provider.
///
/// The master key is generated on first use and stored as base64 text, because
/// credential stores hold strings. It is never written to the database, a log or
/// an IPC payload.
pub struct KeyringKeyProvider;

impl AuditKeyProvider for KeyringKeyProvider {
    fn master_key(&self) -> Result<Zeroizing<Vec<u8>>, KeyError> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT).map_err(|_| KeyError)?;
        match entry.get_password() {
            Ok(encoded) => {
                let bytes = BASE64.decode(encoded.as_bytes()).map_err(|_| KeyError)?;
                if bytes.len() != 32 {
                    return Err(KeyError);
                }
                Ok(Zeroizing::new(bytes))
            }
            Err(keyring::Error::NoEntry) => {
                // Still 32 raw bytes from the OS CSPRNG; only the entry point
                // moved, because aead 0.6 no longer re-exports `OsRng`.
                let key = Zeroizing::new(<[u8; 32]>::generate().to_vec());
                entry
                    .set_password(&BASE64.encode(key.as_slice()))
                    .map_err(|_| KeyError)?;
                Ok(key)
            }
            Err(_) => Err(KeyError),
        }
    }
}

/// Deterministic provider for tests. Never used by the running app.
#[allow(dead_code)] // test double; the app always uses the keychain provider
pub struct MemoryKeyProvider(pub [u8; 32]);

impl AuditKeyProvider for MemoryKeyProvider {
    fn master_key(&self) -> Result<Zeroizing<Vec<u8>>, KeyError> {
        Ok(Zeroizing::new(self.0.to_vec()))
    }
}

/// Derived keys for one process.
///
/// `Debug` is intentionally not derived: key bytes must not reach a log line or
/// a panic message.
pub struct AuditKeys {
    chain_key: [u8; 32],
    command_key: [u8; 32],
}

impl AuditKeys {
    /// Derives both purpose keys from the master key.
    pub fn derive(master: &[u8]) -> Result<Self, KeyError> {
        if master.len() != 32 {
            return Err(KeyError);
        }
        let hkdf = Hkdf::<Sha256>::new(None, master);

        let mut chain_key = [0u8; 32];
        hkdf.expand(CHAIN_INFO, &mut chain_key)
            .map_err(|_| KeyError)?;

        let mut command_key = [0u8; 32];
        hkdf.expand(COMMAND_INFO, &mut command_key)
            .map_err(|_| KeyError)?;

        Ok(Self {
            chain_key,
            command_key,
        })
    }

    pub(crate) fn chain_key(&self) -> &[u8; 32] {
        &self.chain_key
    }

    pub(crate) fn command_key(&self) -> &[u8; 32] {
        &self.command_key
    }
}

/// Loads the master key and derives the audit keys.
///
/// Failure is reported, never worked around: an app that invents an ephemeral
/// key would silently produce an unverifiable chain after every restart.
pub fn load(provider: &dyn AuditKeyProvider) -> Result<AuditKeys, KeyError> {
    let master = provider.master_key()?;
    AuditKeys::derive(master.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derivation_is_deterministic_and_separates_purposes() {
        let first = AuditKeys::derive(&[7u8; 32]).expect("derive");
        let second = AuditKeys::derive(&[7u8; 32]).expect("derive");
        assert_eq!(first.chain_key(), second.chain_key());
        assert_eq!(first.command_key(), second.command_key());
        // The two purpose keys must never coincide.
        assert_ne!(first.chain_key(), first.command_key());
    }

    #[test]
    fn a_different_master_key_produces_a_different_chain_key() {
        let one = AuditKeys::derive(&[1u8; 32]).expect("derive");
        let two = AuditKeys::derive(&[2u8; 32]).expect("derive");
        assert_ne!(one.chain_key(), two.chain_key());
        assert_ne!(one.command_key(), two.command_key());
    }

    #[test]
    fn wrong_key_length_is_rejected() {
        assert!(AuditKeys::derive(&[0u8; 16]).is_err());
        assert!(AuditKeys::derive(&[]).is_err());
    }

    #[test]
    fn the_memory_provider_yields_the_same_keys() {
        let provider = MemoryKeyProvider([9u8; 32]);
        let derived = load(&provider).expect("load");
        let direct = AuditKeys::derive(&[9u8; 32]).expect("derive");
        assert_eq!(derived.chain_key(), direct.chain_key());
    }

    /// Frozen vectors. The HKDF `info` strings and the HMAC domain separators are
    /// part of every existing audit row, so upgrading sha2 / hkdf / hmac must not
    /// shift a single derived byte. The expected values were produced by an
    /// independent HKDF-SHA256 implementation (Python `hmac` / `hashlib`), not by
    /// this crate, so the test fails if the dependency upgrade changes derivation.
    #[test]
    fn derived_keys_match_the_frozen_vectors() {
        let keys = AuditKeys::derive(&[0x2a; 32]).expect("derive");
        assert_eq!(
            hex(keys.chain_key()),
            "e4037abcb44de3b92bd019432c12c5b9340cb9a0f7d3336dfd47fa0c50a5ac9d"
        );
        assert_eq!(
            hex(keys.command_key()),
            "e66abf515212d0e50365d008aecb31cab6e801d8228c18e7dce5f2d6e5518096"
        );
    }

    fn hex(bytes: &[u8]) -> String {
        let mut output = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            use std::fmt::Write;
            let _ = write!(output, "{byte:02x}");
        }
        output
    }
}
