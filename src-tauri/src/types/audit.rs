//! Audit read models and the `audit-appended` event (`contract.md` §5.5).
//!
//! These are display projections only. The authoritative record, its HMAC chain
//! and the command ciphertext live in the backend audit store and are never
//! exposed through IPC.

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri_specta::Event;

use crate::types::approval::{
    ApprovalDecisionKind, CapabilityTag, ConfirmationSource, EffectiveScope, RiskLevel,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AuditKind {
    Proposal,
    Approval,
    Execution,
    ToolCall,
    Connection,
    Policy,
    /// Human-initiated file transfer (contract v1.7 §10.1). Never produced by an
    /// AI proposal, so it has no approval row next to it.
    FileTransfer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AuditOutcome {
    Proposed,
    Approved,
    Denied,
    Expired,
    Started,
    Executed,
    Failed,
    Blocked,
    Cancelled,
    Connected,
    Disconnected,
    Evaluated,
    /// File transfer completed (contract v1.7 §10.1).
    Transferred,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AuditActor {
    Human,
    Agent,
    System,
}

/// One audit row as returned to the UI.
///
/// `command` is the redacted form. The encrypted original stays in the store and
/// has no IPC representation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub entry_id: String,
    pub seq: u32,
    pub at: String,
    pub kind: AuditKind,
    pub actor: AuditActor,
    pub session_id: Option<String>,
    pub host_id: Option<String>,
    pub conversation_id: Option<String>,
    pub proposal_id: Option<String>,
    pub command: Option<String>,
    pub command_hash: Option<String>,
    pub risk_level: Option<RiskLevel>,
    pub capabilities: Vec<CapabilityTag>,
    pub decision: Option<ApprovalDecisionKind>,
    pub effective_scope: Option<EffectiveScope>,
    pub confirmed_by: Option<ConfirmationSource>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u32>,
    pub outcome: AuditOutcome,
    pub hash_version: u32,
    pub prev_hash: String,
    pub hash: String,
}

/// Query filters. All fields are optional in the contract, so the struct must
/// accept a payload that omits them (`serde(default)`); unknown fields are
/// rejected instead of being silently ignored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct AuditQuery {
    pub host_id: Option<String>,
    pub session_id: Option<String>,
    pub kind: Option<AuditKind>,
    pub outcome: Option<AuditOutcome>,
    pub from: Option<String>,
    pub to: Option<String>,
    /// Opaque backend cursor. The frontend must not parse or build it.
    pub cursor: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AuditPage {
    pub entries: Vec<AuditEntry>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AuditVerification {
    pub valid: bool,
    pub checked_entries: u32,
    pub first_broken_seq: Option<u32>,
    pub key_available: bool,
    pub checked_at: String,
}

/// Emitted after the audit transaction commits. Deliberately carries no command
/// text, no result preview and no secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
#[tauri_specta(event_name = "audit-appended")]
#[serde(rename_all = "camelCase")]
pub struct AuditAppendedEvent {
    pub entry_id: String,
    pub seq: u32,
    pub at: String,
}
