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
use tauri::State;

use crate::credentials::CredentialError;
use crate::error::{CommandError, ErrorCode};
use crate::storage::{hosts as host_store, StorageError};
use crate::types::ai::{AiEvent, AiRunHandle, ConversationView};
use crate::types::approval::{ApprovalDecision, ApprovalResult};
use crate::types::audit::{AuditEntry, AuditPage, AuditQuery, AuditVerification};
use crate::types::hosts::{
    AuthKind, CredentialInput, CredentialStatus, HostConnection, HostDetail, HostInput, HostSummary,
};
use crate::types::sessions::{HostKeyDecision, SessionConnectResult, SessionInfo, SessionSummary};
use crate::types::settings::{AppSettings, LlmSettingsInput};
use crate::types::terminal::{RawTerminalChunk, TerminalInfo};
use crate::AppState;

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

/// Maps a storage failure to the contract error model.
///
/// SQLite text never reaches the webview: it can contain file paths and SQL, and
/// the UI cannot act on it. `field` locators come from the validated field name.
fn storage_error(error: StorageError) -> CommandError {
    match error {
        StorageError::InvalidField(field) => {
            CommandError::invalid_argument("主机信息不符合要求，请检查标出的字段。")
                .with_field(field)
        }
        StorageError::Conflict(field) => CommandError::new(
            ErrorCode::Conflict,
            "该主机已存在：名称或主机地址与现有记录重复。",
        )
        .with_field(field),
        StorageError::UnsupportedSchema(_) => {
            CommandError::internal("本地数据版本高于当前程序支持的版本，请更新 SSHAI 后重试。")
        }
        // Deliberately opaque: no path, no SQL, no stack.
        StorageError::Sqlite(_) => CommandError::internal("读取本地主机数据时出错。"),
    }
}

/// Builds the IPC view of one host row.
///
/// `credential` comes from the in-memory store and is only ever booleans. The
/// connection is always `idle` until the session layer exists (P1c), so the UI
/// is never told a host is connected when no transport exists.
fn host_detail(
    row: host_store::HostRow,
    credentials: &crate::credentials::CredentialStore,
) -> HostDetail {
    let credential = credentials.status(&row.host_id);
    HostDetail {
        host_id: row.host_id,
        label: row.label,
        host: row.host,
        port: row.port,
        username: row.username,
        auth_kind: row.auth_kind,
        credential: CredentialStatus {
            configured: credential.configured,
            persisted: credential.persisted,
        },
        known_host_fingerprint: row.known_host_fingerprint,
        connection: HostConnection::idle(),
        last_connected_at: row.last_connected_at,
        updated_at: row.updated_at,
        key_path: row.key_path,
        created_at: row.created_at,
    }
}

fn host_summary(detail: HostDetail) -> HostSummary {
    HostSummary {
        host_id: detail.host_id,
        label: detail.label,
        host: detail.host,
        port: detail.port,
        username: detail.username,
        auth_kind: detail.auth_kind,
        credential: detail.credential,
        known_host_fingerprint: detail.known_host_fingerprint,
        connection: detail.connection,
        last_connected_at: detail.last_connected_at,
        updated_at: detail.updated_at,
    }
}

/// Locks the database. A poisoned lock means a previous panic left the
/// connection in an unknown state, so fail closed instead of guessing.
fn database<'a>(
    state: &'a State<'_, AppState>,
) -> Result<std::sync::MutexGuard<'a, rusqlite::Connection>, CommandError> {
    state
        .database
        .lock()
        .map_err(|_| CommandError::internal("本地主机数据当前不可用。"))
}

fn credential_lock<'a>(
    state: &'a State<'_, AppState>,
) -> Result<std::sync::MutexGuard<'a, crate::credentials::CredentialStore>, CommandError> {
    state
        .credentials
        .lock()
        .map_err(|_| CommandError::internal("凭据存储当前不可用。"))
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_list(state: State<'_, AppState>) -> Result<Vec<HostSummary>, CommandError> {
    let connection = database(&state)?;
    let credentials = credential_lock(&state)?;
    let rows = host_store::list(&connection).map_err(storage_error)?;
    Ok(rows
        .into_iter()
        .map(|row| host_summary(host_detail(row, &credentials)))
        .collect())
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_get(
    host_id: String,
    state: State<'_, AppState>,
) -> Result<HostDetail, CommandError> {
    let connection = database(&state)?;
    let credentials = credential_lock(&state)?;
    let row = host_store::get(&connection, &host_id)
        .map_err(storage_error)?
        .ok_or_else(|| CommandError::not_found("该主机不存在，可能已被删除。"))?;
    Ok(host_detail(row, &credentials))
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_create(
    input: HostInput,
    state: State<'_, AppState>,
) -> Result<HostDetail, CommandError> {
    let connection = database(&state)?;
    let credentials = credential_lock(&state)?;
    let row = host_store::create(&connection, &input).map_err(storage_error)?;
    Ok(host_detail(row, &credentials))
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_update(
    host_id: String,
    input: HostInput,
    state: State<'_, AppState>,
) -> Result<HostDetail, CommandError> {
    let connection = database(&state)?;
    let mut credentials = credential_lock(&state)?;

    // Read the previous row first: changing authKind or keyPath invalidates any
    // stored secret, and that decision must be based on what is actually stored.
    let previous = host_store::get(&connection, &host_id).map_err(storage_error)?;

    let row = host_store::update(&connection, &host_id, &input)
        .map_err(storage_error)?
        .ok_or_else(|| CommandError::not_found("该主机不存在，可能已被删除。"))?;

    if let Some(previous) = previous {
        if previous.auth_kind != row.auth_kind || previous.key_path != row.key_path {
            // The old secret can no longer authenticate this host. Clear it so
            // the UI must ask for new credentials instead of reusing stale ones.
            credentials.clear(&host_id);
        }
    }

    Ok(host_detail(row, &credentials))
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_delete(host_id: String, state: State<'_, AppState>) -> Result<(), CommandError> {
    let connection = database(&state)?;
    let mut credentials = credential_lock(&state)?;

    let deleted = host_store::delete(&connection, &host_id).map_err(storage_error)?;
    if !deleted {
        return Err(CommandError::not_found("该主机不存在，可能已被删除。"));
    }
    // Deleting metadata must also drop the in-memory secret for that host.
    credentials.clear(&host_id);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_credentials_set(
    host_id: String,
    credential: CredentialInput,
    persist: bool,
    state: State<'_, AppState>,
) -> Result<CredentialStatus, CommandError> {
    // The host's authKind decides which credential kind is valid. Reading it
    // first also rejects credentials for hosts that do not exist.
    let auth_kind: AuthKind = {
        let connection = database(&state)?;
        host_store::get(&connection, &host_id)
            .map_err(storage_error)?
            .ok_or_else(|| CommandError::not_found("该主机不存在，可能已被删除。"))?
            .auth_kind
    };

    let mut credentials = credential_lock(&state)?;
    let status = credentials
        .set(&host_id, auth_kind, credential, persist)
        .map_err(|error| match error {
            CredentialError::PersistUnavailable => CommandError::new(
                ErrorCode::CredentialStoreUnavailable,
                "系统钥匙串尚未接入，无法持久保存凭据。请改用「仅本次」输入。",
            ),
            CredentialError::Mismatch => CommandError::new(
                ErrorCode::CredentialInvalid,
                "凭据类型与主机认证方式不匹配。",
            )
            .with_field("credential"),
            CredentialError::InvalidLength => CommandError::new(
                ErrorCode::CredentialInvalid,
                "凭据不能为空，且长度不能超过 4096 个字符。",
            )
            .with_field("credential"),
        })?;

    Ok(CredentialStatus {
        configured: status.configured,
        persisted: status.persisted,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_credentials_status(
    host_id: String,
    state: State<'_, AppState>,
) -> Result<CredentialStatus, CommandError> {
    // Existence is checked against the database so a deleted host cannot keep
    // reporting a credential forever.
    {
        let connection = database(&state)?;
        if host_store::get(&connection, &host_id)
            .map_err(storage_error)?
            .is_none()
        {
            return Err(CommandError::not_found("该主机不存在，可能已被删除。"));
        }
    }

    let credentials = credential_lock(&state)?;
    let status = credentials.status(&host_id);
    Ok(CredentialStatus {
        configured: status.configured,
        persisted: status.persisted,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_credentials_clear(
    host_id: String,
    state: State<'_, AppState>,
) -> Result<(), CommandError> {
    {
        let connection = database(&state)?;
        if host_store::get(&connection, &host_id)
            .map_err(storage_error)?
            .is_none()
        {
            return Err(CommandError::not_found("该主机不存在，可能已被删除。"));
        }
    }

    let mut credentials = credential_lock(&state)?;
    credentials.clear(&host_id);
    Ok(())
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

    /// P1b is still not wired to `sessions_*`, so those must keep failing closed
    /// even though the host layer now works.
    #[tokio::test]
    async fn session_and_terminal_commands_still_fail_closed() {
        let connect = session_connect("host".to_string()).await;
        assert_eq!(
            connect.expect_err("session_connect is P1c").code,
            crate::error::ErrorCode::Unavailable
        );

        let attach = terminal_attach("s".to_string(), 80, 24, Channel::new(|_| Ok(()))).await;
        assert!(attach.is_err());
    }

    // --- P1b host layer ---------------------------------------------------
    //
    // The Tauri `State` wrapper is not constructible in a unit test, so these
    // exercise the same storage + credential composition the commands perform.
    // Command-level wiring is covered by the browser smoke run.

    use crate::credentials::CredentialStore;
    use crate::storage::open_in_memory;
    use crate::types::hosts::ConnectionState;

    fn sample_input(label: &str, host: &str) -> HostInput {
        HostInput {
            label: label.to_string(),
            host: host.to_string(),
            port: 22,
            username: "tester".to_string(),
            auth_kind: AuthKind::Password,
            key_path: None,
        }
    }

    #[test]
    fn created_host_reports_idle_connection_and_no_credential() {
        let connection = open_in_memory().unwrap();
        let credentials = CredentialStore::new();
        let row = host_store::create(&connection, &sample_input("demo", "demo.example")).unwrap();
        let detail = host_detail(row, &credentials);

        assert_eq!(detail.connection.state, ConnectionState::Idle);
        assert_eq!(detail.connection.session_id, None);
        // A brand new host has no credential: the UI must prompt, not assume.
        assert!(!detail.credential.configured);
        assert!(!detail.credential.persisted);
    }

    #[test]
    fn changing_auth_kind_clears_the_stored_credential() {
        let connection = open_in_memory().unwrap();
        let mut credentials = CredentialStore::new();
        let row = host_store::create(&connection, &sample_input("demo", "demo.example")).unwrap();

        credentials
            .set(
                &row.host_id,
                AuthKind::Password,
                CredentialInput::Password {
                    password: "secret".to_string(),
                },
                false,
            )
            .unwrap();
        assert!(credentials.is_configured(&row.host_id));

        // Switch to privateKey; the password can no longer authenticate.
        let mut change = sample_input("demo", "demo.example");
        change.auth_kind = AuthKind::PrivateKey;
        change.key_path = Some("~/.ssh/id_ed25519".to_string());
        let updated = host_store::update(&connection, &row.host_id, &change)
            .unwrap()
            .unwrap();
        assert_ne!(updated.auth_kind, row.auth_kind);

        // This is what `hosts_update` does when auth material changed.
        credentials.clear(&row.host_id);
        assert!(!credentials.is_configured(&row.host_id));
    }

    #[test]
    fn host_summary_never_carries_key_path_or_created_at() {
        let connection = open_in_memory().unwrap();
        let credentials = CredentialStore::new();
        let mut input = sample_input("demo", "demo.example");
        input.auth_kind = AuthKind::PrivateKey;
        input.key_path = Some("~/.ssh/id_ed25519".to_string());

        let row = host_store::create(&connection, &input).unwrap();
        let detail = host_detail(row, &credentials);
        assert_eq!(detail.key_path.as_deref(), Some("~/.ssh/id_ed25519"));

        // The list view drops the path and the creation time.
        let summary = host_summary(detail);
        let json = serde_json::to_string(&summary).unwrap();
        assert!(!json.contains("keyPath"));
        assert!(!json.contains("createdAt"));
        assert!(!json.contains(".ssh"));
    }

    #[test]
    fn storage_errors_map_to_contract_codes_without_leaking_sql() {
        let conflict = storage_error(StorageError::Conflict("label"));
        assert_eq!(conflict.code, ErrorCode::Conflict);
        assert_eq!(
            conflict.details.unwrap().get("field"),
            Some(&crate::error::DetailValue::Text("label".to_string()))
        );

        let invalid = storage_error(StorageError::InvalidField("port"));
        assert_eq!(invalid.code, ErrorCode::InvalidArgument);

        // A raw SQLite failure must not surface the SQL text or a file path.
        let internal = storage_error(StorageError::Sqlite(
            "no such table: hosts at D:\\secret\\path".to_string(),
        ));
        assert_eq!(internal.code, ErrorCode::Internal);
        assert!(!internal.message.contains("hosts"));
        assert!(!internal.message.contains("secret"));
        assert!(!internal.message.contains("D:"));
    }

    #[test]
    fn deleting_a_host_removes_its_credential() {
        let connection = open_in_memory().unwrap();
        let mut credentials = CredentialStore::new();
        let row = host_store::create(&connection, &sample_input("demo", "demo.example")).unwrap();
        credentials
            .set(
                &row.host_id,
                AuthKind::Password,
                CredentialInput::Password {
                    password: "secret".to_string(),
                },
                false,
            )
            .unwrap();

        assert!(host_store::delete(&connection, &row.host_id).unwrap());
        credentials.clear(&row.host_id);

        assert!(host_store::get(&connection, &row.host_id)
            .unwrap()
            .is_none());
        assert!(!credentials.is_configured(&row.host_id));
    }

    #[test]
    fn duplicate_label_maps_to_conflict_with_field_locator() {
        let connection = open_in_memory().unwrap();
        host_store::create(&connection, &sample_input("prod", "a.example")).unwrap();
        let error =
            host_store::create(&connection, &sample_input("PROD", "b.example")).unwrap_err();

        let mapped = storage_error(error);
        assert_eq!(mapped.code, ErrorCode::Conflict);
        assert_eq!(
            mapped.details.unwrap().get("field"),
            Some(&crate::error::DetailValue::Text("label".to_string()))
        );
    }

    #[test]
    fn short_host_id_is_not_found_rather_than_internal() {
        let connection = open_in_memory().unwrap();
        let credentials = CredentialStore::new();
        // Mirrors `hosts_get`: missing row becomes `notFound`, never a panic.
        let row = host_store::get(&connection, "missing").unwrap();
        assert!(row.is_none());
        let _ = &credentials;
    }
}
