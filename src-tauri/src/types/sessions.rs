//! SSH session and host key challenge types (`contract.md` §5.2).

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri_specta::Event;

use crate::error::CommandError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SessionState {
    Connecting,
    Connected,
    Reconnecting,
    Disconnected,
    Closed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub session_id: String,
    pub host_id: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub fingerprint_sha256: Option<String>,
    pub connected_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    pub session_id: String,
    pub host_id: String,
    pub host: String,
    pub username: String,
    pub state: SessionState,
    pub connected_at: String,
    pub last_error: Option<CommandError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum HostKeyDecision {
    TrustAndSave,
    Reject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum HostKeyChallengeReason {
    Unknown,
    Changed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HostKeyChallenge {
    pub challenge_id: String,
    pub host: String,
    pub port: u16,
    pub key_type: String,
    pub fingerprint_sha256: String,
    /// Public key material only. Never contains private key data.
    pub public_key: String,
    pub reason: HostKeyChallengeReason,
    pub allowed_decisions: Vec<HostKeyDecision>,
    pub expires_at: String,
}

/// Result of `session_connect` / `session_resolve_host_key`.
///
/// Tagged by `status`; the frontend must branch on this and never invent a
/// fourth state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum SessionConnectResult {
    Connected { session: SessionInfo },
    HostKeyChallenge { challenge: HostKeyChallenge },
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SessionStatusReason {
    User,
    Network,
    Auth,
    Timeout,
    RemoteClosed,
    HostKeyChanged,
    ServerError,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type, Event)]
#[tauri_specta(event_name = "session-status")]
#[serde(rename_all = "camelCase")]
pub struct SessionStatusEvent {
    pub session_id: String,
    pub host_id: String,
    pub state: SessionState,
    pub reason: Option<SessionStatusReason>,
    pub attempt: u32,
    pub at: String,
    pub error: Option<CommandError>,
}
