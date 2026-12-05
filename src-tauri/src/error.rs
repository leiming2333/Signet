//! IPC error model.
//!
//! `ErrorCode` is a closed set defined by `contract.md` §4. `CommandError` is
//! the only value a Tauri command may reject with. Messages are user facing,
//! Chinese, and must never contain secrets, stack traces or raw terminal output.
//!
//! `retryable` is derived from the code, not chosen by call sites. This keeps the
//! contract table (§4.1–§4.4) mechanically true and prevents one command from
//! making a non-retryable failure look retryable.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use specta::Type;

/// Closed set of IPC error codes. Mirrors `contract.md` §4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ErrorCode {
    // Generic and validation (§4.1)
    InvalidArgument,
    NotFound,
    Conflict,
    Internal,
    Unavailable,
    Timeout,
    Cancelled,
    ChallengeExpired,
    ChallengeNotFound,

    // Credentials, SSH and hosts (§4.2)
    CredentialRequired,
    CredentialInvalid,
    CredentialStoreUnavailable,
    AuthFailed,
    HostUnreachable,
    HostKeyChanged,
    NotConnected,
    SessionBusy,
    ReconnectFailed,
    TerminalAlreadyAttached,
    TerminalNotAttached,
    PtyUnavailable,
    HostInUse,

    // File transfer (§4.2, v1.7)
    SftpUnavailable,
    RemotePathDenied,
    TransferBusy,

    // Approval and policy (§4.3)
    ApprovalRequired,
    ApprovalNotFound,
    ApprovalExpired,
    ApprovalAlreadyDecided,
    DecisionNotAllowed,
    ScopeNotAllowed,
    PolicyDenied,
    CommandChanged,

    // AI and settings (§4.4)
    RunNotFound,
    RunBusy,
    RunCancelled,
    ProviderNotConfigured,
    ProviderAuthFailed,
    ProviderRateLimited,
    ProviderUnavailable,
    ModelRefused,
    ContextTooLarge,
    AuditUnavailable,
    AuditKeyUnavailable,
    InvalidProvider,
}

impl ErrorCode {
    /// Mirrors the "可重试" column in `contract.md` §4.
    ///
    /// `internal` is documented as "视情况". It is fixed to `false` here so a
    /// generic failure never turns into an automatic retry loop; the UI may
    /// still offer an explicit, user driven retry.
    pub const fn retryable(self) -> bool {
        match self {
            ErrorCode::InvalidArgument
            | ErrorCode::NotFound
            | ErrorCode::Conflict
            | ErrorCode::Internal
            | ErrorCode::ChallengeNotFound
            | ErrorCode::CredentialRequired
            | ErrorCode::CredentialInvalid
            | ErrorCode::AuthFailed
            | ErrorCode::HostKeyChanged
            | ErrorCode::TerminalAlreadyAttached
            | ErrorCode::PtyUnavailable
            | ErrorCode::HostInUse
            | ErrorCode::SftpUnavailable
            | ErrorCode::RemotePathDenied
            | ErrorCode::ApprovalRequired
            | ErrorCode::ApprovalNotFound
            | ErrorCode::ApprovalAlreadyDecided
            | ErrorCode::DecisionNotAllowed
            | ErrorCode::ScopeNotAllowed
            | ErrorCode::PolicyDenied
            | ErrorCode::CommandChanged
            | ErrorCode::RunNotFound
            | ErrorCode::ProviderNotConfigured
            | ErrorCode::ProviderAuthFailed
            | ErrorCode::ModelRefused
            | ErrorCode::ContextTooLarge
            | ErrorCode::InvalidProvider => false,

            ErrorCode::Unavailable
            | ErrorCode::Timeout
            | ErrorCode::Cancelled
            | ErrorCode::ChallengeExpired
            | ErrorCode::CredentialStoreUnavailable
            | ErrorCode::HostUnreachable
            | ErrorCode::NotConnected
            | ErrorCode::SessionBusy
            | ErrorCode::ReconnectFailed
            | ErrorCode::TerminalNotAttached
            | ErrorCode::TransferBusy
            | ErrorCode::ApprovalExpired
            | ErrorCode::RunBusy
            | ErrorCode::RunCancelled
            | ErrorCode::ProviderRateLimited
            | ErrorCode::ProviderUnavailable
            | ErrorCode::AuditUnavailable
            | ErrorCode::AuditKeyUnavailable => true,
        }
    }
}

/// Value type accepted inside `CommandError.details`.
///
/// `contract.md` only allows locator data (`hostId`, `sessionId`, `proposalId`,
/// `field`, `authKind`, `retryAfterMs`). Keeping the value set this small makes
/// it hard to smuggle terminal output or secrets through the error channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(untagged)]
pub enum DetailValue {
    Bool(bool),
    Number(f64),
    Text(String),
    Null,
}

/// Error returned to the frontend.
///
/// Tauri serializes this struct as the rejection value of `invoke(...)`; with
/// `ErrorHandlingMode::Throw`, generated bindings type the rejection as
/// `CommandError`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: ErrorCode,
    pub message: String,
    pub retryable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<BTreeMap<String, DetailValue>>,
}

#[allow(dead_code)] // Several constructors are first used by the P1b/P2 services.
impl CommandError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: code.retryable(),
            details: None,
        }
    }

    pub fn with_details(mut self, details: BTreeMap<String, DetailValue>) -> Self {
        self.details = Some(details);
        self
    }

    /// Attach a `field` locator so the UI can highlight an input.
    pub fn with_field(mut self, field: impl Into<String>) -> Self {
        let details = self.details.get_or_insert_with(BTreeMap::new);
        details.insert("field".to_string(), DetailValue::Text(field.into()));
        self
    }

    /// Attach a `retryAfterMs` hint for rate limited providers.
    pub fn with_retry_after_ms(mut self, retry_after_ms: u64) -> Self {
        let details = self.details.get_or_insert_with(BTreeMap::new);
        details.insert(
            "retryAfterMs".to_string(),
            DetailValue::Number(retry_after_ms as f64),
        );
        self
    }

    /// Fail-closed response for a command that is registered but not delivered
    /// yet. Used during the staged migration so the IPC surface stays stable
    /// while business modules land incrementally.
    pub fn not_delivered(command: &str) -> Self {
        let _ = command;
        Self::new(
            ErrorCode::Unavailable,
            "该功能尚未在当前后端版本中启用。请等待后端模块交付，或继续使用已支持的终端功能。",
        )
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidArgument, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{:?}] {}", self.code, self.message)
    }
}

impl std::error::Error for CommandError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retryable_matches_contract_table() {
        assert!(!ErrorCode::InvalidArgument.retryable());
        assert!(!ErrorCode::HostKeyChanged.retryable());
        assert!(!ErrorCode::PolicyDenied.retryable());
        assert!(!ErrorCode::CommandChanged.retryable());
        assert!(ErrorCode::Timeout.retryable());
        assert!(ErrorCode::HostUnreachable.retryable());
        assert!(ErrorCode::AuditKeyUnavailable.retryable());
        assert!(ErrorCode::RunCancelled.retryable());
        assert!(!ErrorCode::Internal.retryable());
    }

    #[test]
    fn serde_uses_camel_case_codes() {
        let value = serde_json::to_value(ErrorCode::DecisionNotAllowed).unwrap();
        assert_eq!(value, serde_json::json!("decisionNotAllowed"));
        let value = serde_json::to_value(ErrorCode::AuditKeyUnavailable).unwrap();
        assert_eq!(value, serde_json::json!("auditKeyUnavailable"));
    }

    #[test]
    fn details_are_optional_and_camel_case() {
        let error = CommandError::new(ErrorCode::InvalidArgument, "invalid").with_field("label");
        let value = serde_json::to_value(&error).unwrap();
        assert_eq!(value["code"], serde_json::json!("invalidArgument"));
        assert_eq!(value["retryable"], serde_json::json!(false));
        assert_eq!(value["details"]["field"], serde_json::json!("label"));
    }

    #[test]
    fn error_without_details_omits_the_field() {
        let error = CommandError::new(ErrorCode::NotFound, "missing");
        let json = serde_json::to_string(&error).unwrap();
        assert!(!json.contains("details"));
    }
}
