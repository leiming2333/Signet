//! Audit ledger: append-only storage, HMAC chain, encrypted commands, redaction
//! and verification (`contract.md` §10).
//!
//! Layout:
//! - `keys` — master key from the OS keychain and HKDF purpose keys;
//! - `canonical` — deterministic JSON for the chain payload;
//! - `redact` — display-safe command text;
//! - `store` — SQLite append/list/get/verify plus the `audit.head` anchor.

pub mod canonical;
pub mod keys;
pub mod record;
pub mod redact;
pub mod store;

pub use keys::{AuditKeys, KeyringKeyProvider};
pub use store::{AuditError, NewEntry};
