//! Tauri command layer.
//!
//! This file currently contains the full IPC surface with fail-closed stubs for
//! the modules that have not landed yet. Every stub returns `unavailable` and
//! performs no I/O: no SSH connection, no audit write, no approval. That keeps
//! `src/bindings.ts` stable while the trust-critical paths are implemented one
//! submodule at a time.
//!
//! Rules that apply to every command (see `contract.md` §3, §11):
//! - Argument names are part of the contract; Tauri maps `host_id` ↔ `hostId`.
//! - The webview is untrusted. Validate lengths, ranges and enums here; never
//!   trust that the frontend already clamped a value.
//! - No command may return a secret, a raw terminal chunk, or an internal stack
//!   trace in an error message.

use tauri::ipc::Channel;

use crate::error::CommandError;
use crate::types::ai::{AiEvent, AiRunHandle, ConversationView};
use crate::types::approval::{ApprovalDecision, ApprovalResult};
use crate::types::audit::{AuditEntry, AuditPage, AuditQuery, AuditVerification};
use crate::types::hosts::{CredentialInput, CredentialStatus, HostDetail, HostInput, HostSummary};
use crate::types::sessions::{HostKeyDecision, SessionConnectResult, SessionInfo, SessionSummary};
use crate::types::settings::{AppSettings, LlmSettingsInput};
use crate::types::terminal::{RawTerminalChunk, TerminalInfo};

/// Every command registered with Tauri, in contract order.
///
/// `contract_surface` tests compare this list with `contract.md` §6.1 and with
/// the generated `src/bindings.ts`, so the three cannot drift silently.
pub const ALL_COMMANDS: &[&str] = &[
    "hosts_list",
    "hosts_get",
    "hosts_create",
    "hosts_update",
    "hosts_delete",
    "hosts_credentials_set",
    "hosts_credentials_status",
    "hosts_credentials_clear",
    "sessions_list",
    "session_connect",
    "session_resolve_host_key",
    "session_reconnect",
    "session_close",
    "terminal_attach",
    "terminal_write",
    "terminal_resize",
    "terminal_ack",
    "terminal_detach",
    "ai_conversation_get",
    "ai_send_message",
    "ai_cancel_run",
    "approval_decide",
    "audit_list",
    "audit_get",
    "audit_verify",
    "settings_get",
    "settings_update_llm",
    "settings_set_api_key",
    "settings_clear_api_key",
];

// --- Hosts (contract §6.2, delivered in P1b) -------------------------------

#[tauri::command]
#[specta::specta]
pub async fn hosts_list() -> Result<Vec<HostSummary>, CommandError> {
    Err(CommandError::not_delivered("hosts_list"))
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_get(host_id: String) -> Result<HostDetail, CommandError> {
    let _ = host_id;
    Err(CommandError::not_delivered("hosts_get"))
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_create(input: HostInput) -> Result<HostDetail, CommandError> {
    let _ = input;
    Err(CommandError::not_delivered("hosts_create"))
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_update(host_id: String, input: HostInput) -> Result<HostDetail, CommandError> {
    let _ = (host_id, input);
    Err(CommandError::not_delivered("hosts_update"))
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_delete(host_id: String) -> Result<(), CommandError> {
    let _ = host_id;
    Err(CommandError::not_delivered("hosts_delete"))
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_credentials_set(
    host_id: String,
    credential: CredentialInput,
    persist: bool,
) -> Result<CredentialStatus, CommandError> {
    let _ = (host_id, credential, persist);
    Err(CommandError::not_delivered("hosts_credentials_set"))
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_credentials_status(host_id: String) -> Result<CredentialStatus, CommandError> {
    let _ = host_id;
    Err(CommandError::not_delivered("hosts_credentials_status"))
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_credentials_clear(host_id: String) -> Result<(), CommandError> {
    let _ = host_id;
    Err(CommandError::not_delivered("hosts_credentials_clear"))
}

// --- Sessions (contract §6.3, delivered in P1c) ----------------------------

#[tauri::command]
#[specta::specta]
pub async fn sessions_list() -> Result<Vec<SessionSummary>, CommandError> {
    Err(CommandError::not_delivered("sessions_list"))
}

#[tauri::command]
#[specta::specta]
pub async fn session_connect(host_id: String) -> Result<SessionConnectResult, CommandError> {
    let _ = host_id;
    Err(CommandError::not_delivered("session_connect"))
}

#[tauri::command]
#[specta::specta]
pub async fn session_resolve_host_key(
    challenge_id: String,
    decision: HostKeyDecision,
) -> Result<SessionConnectResult, CommandError> {
    let _ = (challenge_id, decision);
    Err(CommandError::not_delivered("session_resolve_host_key"))
}

#[tauri::command]
#[specta::specta]
pub async fn session_reconnect(session_id: String) -> Result<SessionInfo, CommandError> {
    let _ = session_id;
    Err(CommandError::not_delivered("session_reconnect"))
}

#[tauri::command]
#[specta::specta]
pub async fn session_close(session_id: String) -> Result<(), CommandError> {
    let _ = session_id;
    Err(CommandError::not_delivered("session_close"))
}

// --- Terminal (contract §6.3 / §8.1, delivered in P1d) ---------------------

#[tauri::command]
#[specta::specta]
pub async fn terminal_attach(
    session_id: String,
    cols: u16,
    rows: u16,
    output: Channel<RawTerminalChunk>,
) -> Result<TerminalInfo, CommandError> {
    let _ = (session_id, cols, rows, output);
    Err(CommandError::not_delivered("terminal_attach"))
}

#[tauri::command]
#[specta::specta]
pub async fn terminal_write(session_id: String, data: String) -> Result<(), CommandError> {
    let _ = (session_id, data);
    Err(CommandError::not_delivered("terminal_write"))
}

#[tauri::command]
#[specta::specta]
pub async fn terminal_resize(session_id: String, cols: u16, rows: u16) -> Result<(), CommandError> {
    let _ = (session_id, cols, rows);
    Err(CommandError::not_delivered("terminal_resize"))
}

#[tauri::command]
#[specta::specta]
pub async fn terminal_ack(session_id: String, bytes: u64) -> Result<(), CommandError> {
    let _ = (session_id, bytes);
    Err(CommandError::not_delivered("terminal_ack"))
}

#[tauri::command]
#[specta::specta]
pub async fn terminal_detach(session_id: String) -> Result<(), CommandError> {
    let _ = session_id;
    Err(CommandError::not_delivered("terminal_detach"))
}

// --- AI (contract §6.4, delivered in P3) -----------------------------------

#[tauri::command]
#[specta::specta]
pub async fn ai_conversation_get(session_id: String) -> Result<ConversationView, CommandError> {
    let _ = session_id;
    Err(CommandError::not_delivered("ai_conversation_get"))
}

#[tauri::command]
#[specta::specta]
pub async fn ai_send_message(
    session_id: String,
    text: String,
    on_event: Channel<AiEvent>,
) -> Result<AiRunHandle, CommandError> {
    let _ = (session_id, text, on_event);
    Err(CommandError::not_delivered("ai_send_message"))
}

#[tauri::command]
#[specta::specta]
pub async fn ai_cancel_run(run_id: String) -> Result<(), CommandError> {
    let _ = run_id;
    Err(CommandError::not_delivered("ai_cancel_run"))
}

// --- Approval (contract §6.5, delivered in P2) -----------------------------

/// Fail closed until the approval service exists.
///
/// It is deliberately impossible for this stub to return `approved`: callers must
/// not be able to infer that a command was authorized while no native
/// confirmation path exists.
#[tauri::command]
#[specta::specta]
pub async fn approval_decide(
    proposal_id: String,
    decision: ApprovalDecision,
) -> Result<ApprovalResult, CommandError> {
    let _ = (proposal_id, decision);
    Err(CommandError::not_delivered("approval_decide"))
}

// --- Audit (contract §6.6, delivered in P2) --------------------------------

#[tauri::command]
#[specta::specta]
pub async fn audit_list(query: AuditQuery) -> Result<AuditPage, CommandError> {
    let _ = query;
    Err(CommandError::new(
        crate::error::ErrorCode::AuditUnavailable,
        "审计存储尚未启用，无法读取审计记录。",
    ))
}

#[tauri::command]
#[specta::specta]
pub async fn audit_get(entry_id: String) -> Result<AuditEntry, CommandError> {
    let _ = entry_id;
    Err(CommandError::new(
        crate::error::ErrorCode::AuditUnavailable,
        "审计存储尚未启用，无法读取审计记录。",
    ))
}

#[tauri::command]
#[specta::specta]
pub async fn audit_verify() -> Result<AuditVerification, CommandError> {
    Err(CommandError::new(
        crate::error::ErrorCode::AuditUnavailable,
        "审计存储尚未启用，无法校验哈希链。",
    ))
}

// --- Settings (contract §6.6; P1 reads defaults, P3 adds the key) ----------

#[tauri::command]
#[specta::specta]
pub async fn settings_get() -> Result<AppSettings, CommandError> {
    Err(CommandError::not_delivered("settings_get"))
}

#[tauri::command]
#[specta::specta]
pub async fn settings_update_llm(input: LlmSettingsInput) -> Result<AppSettings, CommandError> {
    let _ = input;
    Err(CommandError::not_delivered("settings_update_llm"))
}

#[tauri::command]
#[specta::specta]
pub async fn settings_set_api_key(api_key: String) -> Result<AppSettings, CommandError> {
    let _ = api_key;
    Err(CommandError::new(
        crate::error::ErrorCode::CredentialStoreUnavailable,
        "系统钥匙串尚未接入，无法保存 API Key。请仅在本次运行中使用内存凭据。",
    ))
}

#[tauri::command]
#[specta::specta]
pub async fn settings_clear_api_key() -> Result<AppSettings, CommandError> {
    Err(CommandError::not_delivered("settings_clear_api_key"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn command_surface_has_no_duplicates() {
        let unique: HashSet<&&str> = ALL_COMMANDS.iter().collect();
        assert_eq!(unique.len(), ALL_COMMANDS.len(), "duplicate command name");
    }

    #[test]
    fn command_surface_matches_contract_v1_1() {
        // 29 commands, `contract.md` §6.1.
        assert_eq!(ALL_COMMANDS.len(), 29);

        let expected = [
            "hosts_list",
            "hosts_get",
            "hosts_create",
            "hosts_update",
            "hosts_delete",
            "hosts_credentials_set",
            "hosts_credentials_status",
            "hosts_credentials_clear",
            "sessions_list",
            "session_connect",
            "session_resolve_host_key",
            "session_reconnect",
            "session_close",
            "terminal_attach",
            "terminal_write",
            "terminal_resize",
            "terminal_ack",
            "terminal_detach",
            "ai_conversation_get",
            "ai_send_message",
            "ai_cancel_run",
            "approval_decide",
            "audit_list",
            "audit_get",
            "audit_verify",
            "settings_get",
            "settings_update_llm",
            "settings_set_api_key",
            "settings_clear_api_key",
        ];
        assert_eq!(ALL_COMMANDS, expected);
    }

    #[tokio::test]
    async fn stub_commands_never_approve_and_never_execute() {
        // The approval stub must be incapable of producing an affirmative result.
        let denied = approval_decide("proposal".to_string(), ApprovalDecision::AllowOnce).await;
        let error = denied.expect_err("approval stub must fail closed");
        assert_eq!(error.code, crate::error::ErrorCode::Unavailable);

        let scoped = approval_decide(
            "proposal".to_string(),
            ApprovalDecision::AllowConversationScope,
        )
        .await;
        assert!(scoped.is_err(), "scope stub must fail closed");

        let terminal = terminal_write("session".to_string(), "rm -rf /".to_string()).await;
        assert!(terminal.is_err(), "terminal stub must not write to SSH");
    }
}
