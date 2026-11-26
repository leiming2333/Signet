//! Host metadata and credential lifecycle types (`contract.md` §5.1).

use std::fmt;

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::ErrorCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AuthKind {
    Password,
    PrivateKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionState {
    Idle,
    Connecting,
    Connected,
    Disconnected,
    Failed,
}

/// One-shot credential input.
///
/// The custom `Debug` impl is deliberate: this type must never leak a password
/// or passphrase through `tracing`, panic messages or error formatting.
#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum CredentialInput {
    Password { password: String },
    PrivateKeyPassphrase { passphrase: String },
}

impl fmt::Debug for CredentialInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CredentialInput::Password { .. } => {
                f.write_str("CredentialInput::Password(<redacted>)")
            }
            CredentialInput::PrivateKeyPassphrase { .. } => {
                f.write_str("CredentialInput::PrivateKeyPassphrase(<redacted>)")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CredentialStatus {
    /// A usable secret exists in this process or in the OS keychain.
    pub configured: bool,
    /// The secret has been written to the OS keychain; `false` means memory only.
    pub persisted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HostConnection {
    pub state: ConnectionState,
    pub session_id: Option<String>,
    pub error_code: Option<ErrorCode>,
    pub error_message: Option<String>,
}

#[allow(dead_code)] // Producer side lands with host listing (P1b).
impl HostConnection {
    pub fn idle() -> Self {
        Self {
            state: ConnectionState::Idle,
            session_id: None,
            error_code: None,
            error_message: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HostSummary {
    pub host_id: String,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_kind: AuthKind,
    pub credential: CredentialStatus,
    pub known_host_fingerprint: Option<String>,
    pub connection: HostConnection,
    pub last_connected_at: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HostDetail {
    pub host_id: String,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_kind: AuthKind,
    pub credential: CredentialStatus,
    pub known_host_fingerprint: Option<String>,
    pub connection: HostConnection,
    pub last_connected_at: Option<String>,
    pub updated_at: String,
    /// Private key path, never private key material.
    pub key_path: Option<String>,
    pub created_at: String,
}

/// Create/update payload. `deny_unknown_fields` prevents the webview from
/// smuggling fields that the Rust side would otherwise ignore (for example a
/// credential) into a metadata write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostInput {
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_kind: AuthKind,
    pub key_path: Option<String>,
}
