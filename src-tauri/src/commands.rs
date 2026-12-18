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

use std::sync::Arc;

use tauri::ipc::Channel;
use tauri::{Manager, State};

use crate::credentials::CredentialError;
use crate::error::{CommandError, ErrorCode};
use crate::storage::{hosts as host_store, StorageError};
use crate::types::ai::{AiEvent, AiRunHandle, ConversationView};
use crate::types::approval::{ApprovalDecision, ApprovalResult};
use crate::types::audit::{AuditEntry, AuditPage, AuditQuery, AuditVerification};
use crate::types::hosts::{
    AuthKind, ConnectionState, CredentialInput, CredentialStatus, HostConnection, HostDetail,
    HostInput, HostSummary, SshConfigImportEntry, SshConfigImportPreview,
};
use crate::types::sessions::{
    HostKeyDecision, SessionConnectResult, SessionInfo, SessionState, SessionSummary,
};
use crate::types::settings::{
    AppSettings, LlmDefaultInput, LlmModelCatalog, LlmProviderInput, LlmTestResult,
};
use crate::types::terminal::{RawTerminalChunk, TerminalInfo};
use crate::types::transfer::{
    DownloadEvent, DownloadInfo, LocalFileSelection, LocalSaveSelection, RemoteDirListing,
    UploadEvent, UploadInfo,
};
use crate::types::update::AppUpdateInfo;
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
    "hosts_pick_key_file",
    "hosts_import_ssh_config",
    "transfer_pick_local_file",
    "upload_start",
    "upload_cancel",
    "remote_list_dir",
    "transfer_pick_save_path",
    "download_start",
    "download_cancel",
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
    "settings_create_provider",
    "settings_update_provider",
    "settings_delete_provider",
    "settings_set_provider_api_key",
    "settings_clear_provider_api_key",
    "settings_update_provider_models",
    "settings_update_llm",
    "settings_test_llm",
    "settings_list_models",
    "app_check_update",
    "app_open_release_page",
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
            CommandError::internal("本地数据版本高于当前程序支持的版本，请更新 Signet 后重试。")
        }
        // Deliberately opaque: no path, no SQL, no stack.
        StorageError::Sqlite(_) => CommandError::internal("读取本地主机数据时出错。"),
    }
}

/// Builds the IPC view of one host row.
///
/// `credential` comes from the in-memory store and is only ever booleans.
/// `session_id` is set only when a live session exists, so the UI is never told
/// a host is connected when no transport is held.
fn host_detail(
    row: host_store::HostRow,
    credentials: &crate::credentials::CredentialStore,
    session_id: Option<String>,
) -> HostDetail {
    let credential = credentials.status(&row.host_id);
    let connection = match session_id {
        Some(session_id) => HostConnection {
            state: ConnectionState::Connected,
            session_id: Some(session_id),
            error_code: None,
            error_message: None,
        },
        None => HostConnection::idle(),
    };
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
        connection,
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
    let live = active_sessions(&state)?;
    let connection = database(&state)?;
    let credentials = credential_lock(&state)?;
    let rows = host_store::list(&connection).map_err(storage_error)?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let session_id = live
                .iter()
                .find(|(host_id, _)| *host_id == row.host_id)
                .map(|(_, session_id)| session_id.clone());
            host_summary(host_detail(row, &credentials, session_id))
        })
        .collect())
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_get(
    host_id: String,
    state: State<'_, AppState>,
) -> Result<HostDetail, CommandError> {
    let live = active_sessions(&state)?;
    let connection = database(&state)?;
    let credentials = credential_lock(&state)?;
    let row = host_store::get(&connection, &host_id)
        .map_err(storage_error)?
        .ok_or_else(|| CommandError::not_found("该主机不存在，可能已被删除。"))?;
    let session_id = live
        .into_iter()
        .find(|(live_host_id, _)| *live_host_id == host_id)
        .map(|(_, session_id)| session_id);
    Ok(host_detail(row, &credentials, session_id))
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
    Ok(host_detail(row, &credentials, None))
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

    Ok(host_detail(row, &credentials, None))
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_delete(host_id: String, state: State<'_, AppState>) -> Result<(), CommandError> {
    // A host with a live SSH session must not be deleted: the session would keep
    // a transport open to a target the user believes is gone.
    {
        let sessions = session_lock(&state)?;
        if sessions.in_use(&host_id) {
            return Err(CommandError::new(
                ErrorCode::HostInUse,
                "该主机仍有活动会话，请先断开后再删除。",
            ));
        }
    }

    let (host, port) = {
        let connection = database(&state)?;
        let row = host_store::get(&connection, &host_id)
            .map_err(storage_error)?
            .ok_or_else(|| CommandError::not_found("该主机不存在，可能已被删除。"))?;
        (row.host, row.port)
    };

    {
        let connection = database(&state)?;
        // Removing the host must also forget its trusted key: re-adding it has to
        // produce a fresh unknown-host challenge instead of silently reusing trust.
        crate::storage::known_hosts::delete_for_host(&connection, &host, port)
            .map_err(storage_error)?;
        let deleted = host_store::delete(&connection, &host_id).map_err(storage_error)?;
        if !deleted {
            return Err(CommandError::not_found("该主机不存在，可能已被删除。"));
        }
    }

    // Drop any in-flight challenge, stale session entries and the in-memory
    // secret for this host. A disconnected session has no live transport, so it
    // must not keep the host undeletable.
    {
        let removed = {
            let mut sessions = session_lock(&state)?;
            sessions.drop_challenges_for_host(&host_id);
            sessions.remove_sessions_for_host(&host_id)
        };
        // Deleting the host removes its sessions, so their in-flight transfers,
        // conversations, pending proposals and scope grants go too.
        for session_id in removed {
            crate::ssh::sftp::cancel_session_transfer(&state.transfers, &session_id);
            state.ai.drop_session(&session_id);
            state.approvals.clear_session(&session_id);
        }
    }
    let mut credentials = credential_lock(&state)?;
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
                "系统钥匙串不可用，无法持久保存凭据。请改用「仅本次」输入。",
            ),
            CredentialError::StoreUnavailable => CommandError::new(
                ErrorCode::CredentialStoreUnavailable,
                "系统钥匙串不可用，无法更新该主机的已保存凭据。",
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

/// Shortest plausible human interaction with a modal file dialog.
///
/// `rfd::FileDialog::pick_file()` returns `Option<PathBuf>` and maps **every**
/// failure to `None`, so a broken dialog is indistinguishable from the user
/// pressing Cancel. A dialog that closes in a few milliseconds was never shown;
/// a person needs at least a moment to dismiss one. The threshold only decides
/// whether to report an error, never whether a file was selected.
const MIN_DIALOG_INTERACTION: std::time::Duration = std::time::Duration::from_millis(150);

/// Opens a native file dialog owned by the app window, on its own thread.
///
/// Two Windows-specific problems make `spawn_blocking(|| rfd::pick_file())`
/// unreliable, and both look like "the button does nothing":
///
/// 1. rfd's Windows backend calls `CoInitializeEx`/`CoUninitialize` per call.
///    Tauri's blocking pool reuses threads, so a reused thread can reach the
///    dialog with an unbalanced COM apartment and the dialog fails to create.
///    A dedicated thread per dialog gives each one a clean, balanced apartment.
/// 2. Without a parent `HWND` the dialog is unowned: it can open *behind* the
///    app window, so the click appears to do nothing. `set_parent` fixes that.
///
/// A failure is reported as `unavailable` instead of being silently folded into
/// "cancelled", so the user learns the picker is broken rather than assuming
/// they mis-clicked.
async fn pick_file_owned(
    app: &tauri::AppHandle,
    build: impl FnOnce() -> rfd::FileDialog + Send + 'static,
) -> Result<Option<std::path::PathBuf>, CommandError> {
    pick_owned(app, build, DialogMode::Open).await
}

/// Native save dialog, with the same Windows handling as [`pick_file_owned`].
///
/// `rfd` chooses between "open" and "save" inside the blocking call, so the
/// shared helper has to be told which one to run on its dedicated thread.
async fn pick_save_owned(
    app: &tauri::AppHandle,
    build: impl FnOnce() -> rfd::FileDialog + Send + 'static,
) -> Result<Option<std::path::PathBuf>, CommandError> {
    pick_owned(app, build, DialogMode::Save).await
}

#[derive(Clone, Copy)]
enum DialogMode {
    Open,
    Save,
}

async fn pick_owned(
    app: &tauri::AppHandle,
    build: impl FnOnce() -> rfd::FileDialog + Send + 'static,
    mode: DialogMode,
) -> Result<Option<std::path::PathBuf>, CommandError> {
    let parent = app.get_webview_window("main");
    if parent.is_none() {
        // Without a parent the dialog is unowned and can open behind the app;
        // this warning is the first thing to look for when "nothing happens".
        tracing::warn!("main window not found; opening the file dialog without a parent");
    }
    let (tx, rx) = tokio::sync::oneshot::channel();

    std::thread::Builder::new()
        .name("signet-file-dialog".to_string())
        .spawn(move || {
            let started = std::time::Instant::now();
            let mut dialog = build();
            if let Some(window) = parent.as_ref() {
                dialog = dialog.set_parent(window);
            }
            // Logged before the call so a crash inside the dialog is still
            // attributable, and after it so the duration classifies the result.
            tracing::info!("native file dialog opening");
            let picked = match mode {
                DialogMode::Open => dialog.pick_file(),
                DialogMode::Save => dialog.save_file(),
            };
            tracing::info!(
                elapsed_ms = started.elapsed().as_millis() as u64,
                picked = picked.is_some(),
                "native file dialog closed"
            );
            // The receiver may be gone if the command was dropped; ignore that.
            let _ = tx.send((picked, started.elapsed()));
        })
        .map_err(|_| {
            CommandError::new(ErrorCode::Unavailable, "无法创建文件选择线程，请稍后重试。")
        })?;

    let (picked, elapsed) = rx.await.map_err(|_| {
        CommandError::new(ErrorCode::Unavailable, "文件选择框异常关闭，请稍后重试。")
    })?;

    classify_pick_result(picked, elapsed, mode)
}

/// Decides what a finished picker call means.
///
/// Split out because it is the only part that can be unit tested: the dialog
/// itself needs a real desktop session.
fn classify_pick_result(
    picked: Option<std::path::PathBuf>,
    elapsed: std::time::Duration,
    mode: DialogMode,
) -> Result<Option<std::path::PathBuf>, CommandError> {
    match picked {
        Some(path) => Ok(Some(path)),
        None if elapsed < MIN_DIALOG_INTERACTION => {
            tracing::warn!(
                elapsed_ms = elapsed.as_millis() as u64,
                "native file dialog closed without user interaction; treating as unavailable"
            );
            // The upload/open dialog has a manual fallback elsewhere (the key
            // path field); a download target does not, because the webview must
            // never submit a local path. Do not promise one.
            let message = match mode {
                DialogMode::Open => "文件选择框没有打开，请重试；仍失败时请手动填写路径。",
                DialogMode::Save => "保存位置选择框没有打开，请重试。",
            };
            Err(CommandError::new(ErrorCode::Unavailable, message))
        }
        // A real Cancel: not an error.
        None => Ok(None),
    }
}

/// Opens the native file picker and returns **only the path** of the private
/// key file the user selected.
///
/// `keyPath` is metadata (contract §5.1): this command never opens, reads,
/// stats, hashes or validates the file. The picker itself only returns paths of
/// files the user chose, and nothing about the key bytes ever reaches the
/// webview or this process. `None` means the user cancelled, which is not an
/// error — the caller keeps whatever path it already had.
#[tauri::command]
#[specta::specta]
pub async fn hosts_pick_key_file(
    state: State<'_, AppState>,
) -> Result<Option<String>, CommandError> {
    let picked = pick_file_owned(&state.app, || {
        rfd::FileDialog::new()
            .set_title("选择 SSH 私钥文件")
            .add_filter(
                "SSH 私钥",
                &["pem", "key", "ed25519", "rsa", "ppk", "openssh"],
            )
            .add_filter("所有文件", &["*"])
    })
    .await?;

    Ok(picked.map(|path| path.to_string_lossy().into_owned()))
}

/// 用户主目录。只用于读取固定的 `~/.ssh/config`，不接受前端传入路径。
fn user_home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("USERPROFILE")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("HOME").filter(|value| !value.is_empty()))
        .map(std::path::PathBuf::from)
}

/// 本机登录名，仅作为 SSH 配置缺少 `User` 时的回退值。
fn local_username() -> Option<String> {
    ["USERNAME", "USER", "LOGNAME"]
        .iter()
        .find_map(|name| std::env::var(name).ok())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn truncate_label(value: &str, max: usize) -> String {
    let value = value.trim();
    if value.chars().count() <= max {
        return value.to_string();
    }
    value
        .chars()
        .take(max)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// 只读预览 `~/.ssh/config`，返回可导入候选；不写数据库、不建立连接。
///
/// 文件不存在返回 `found: false`；读取失败返回 `internal`，不把路径或
/// 系统错误原文带进 webview。私钥只回传路径，内容永不读取。
#[tauri::command]
#[specta::specta]
pub async fn hosts_import_ssh_config(
    state: State<'_, AppState>,
) -> Result<SshConfigImportPreview, CommandError> {
    let home = user_home_dir()
        .ok_or_else(|| CommandError::internal("无法定位用户主目录，暂时不能读取 SSH 配置。"))?;
    let local_user = local_username();
    let loaded = crate::ssh_config::load(&home, local_user.as_deref())
        .map_err(|_| CommandError::internal("读取 SSH 配置时出错。"))?;

    let rows = {
        let connection = database(&state)?;
        host_store::list(&connection).map_err(storage_error)?
    };

    let mut labels: std::collections::HashSet<String> =
        rows.iter().map(|row| row.label.to_lowercase()).collect();

    let entries = loaded
        .entries
        .into_iter()
        .map(|entry| {
            let existing_host_id = entry.username.as_ref().and_then(|username| {
                rows.iter()
                    .find(|row| {
                        row.host.to_lowercase() == entry.host.to_lowercase()
                            && row.port == entry.port
                            && row.username == *username
                    })
                    .map(|row| row.host_id.clone())
            });

            let base = {
                let candidate = truncate_label(&entry.alias, 64);
                if candidate.is_empty() {
                    truncate_label(&entry.host, 64)
                } else {
                    candidate
                }
            };
            let base = if base.is_empty() {
                "导入主机".to_string()
            } else {
                base
            };

            let mut suggested_label = base.clone();
            let mut suffix = 2;
            while labels.contains(&suggested_label.to_lowercase()) {
                suggested_label = format!("{} ({suffix})", truncate_label(&base, 56));
                suffix += 1;
            }
            labels.insert(suggested_label.to_lowercase());

            SshConfigImportEntry {
                alias: entry.alias,
                host: entry.host,
                port: entry.port,
                username: entry.username,
                auth_kind: entry.auth_kind,
                key_path: entry.key_path,
                source: entry.source,
                line: entry.line,
                suggested_label,
                existing_host_id,
                warnings: entry.warnings,
            }
        })
        .collect();

    Ok(SshConfigImportPreview {
        found: loaded.found,
        path: loaded.path,
        entries,
        warnings: loaded.warnings,
    })
}

// --- Sessions (contract §6.3, delivered in P1c) ----------------------------

fn session_lock<'a>(
    state: &'a State<'_, AppState>,
) -> Result<std::sync::MutexGuard<'a, crate::ssh::SessionRegistry>, CommandError> {
    state
        .sessions
        .lock()
        .map_err(|_| CommandError::internal("会话状态当前不可用。"))
}

/// Maps audit-store failures onto the contract error codes.
///
/// Query shape errors are the caller's fault; everything else is "the audit
/// store is unavailable", never a silently empty page.
fn audit_error(error: crate::audit::AuditError) -> CommandError {
    use crate::audit::AuditError;
    match error {
        AuditError::InvalidQuery(field) => {
            CommandError::new(ErrorCode::InvalidArgument, "审计查询参数不合法。").with_field(field)
        }
        AuditError::Corrupt(_) | AuditError::Json(_) => {
            CommandError::internal("审计记录无法解析，哈希链可能已损坏。")
        }
        AuditError::Truncated => CommandError::internal(
            "审计链尾部缺失且哈希锚点未对齐，已停止写入；请从备份恢复后重新校验。",
        ),
        AuditError::Cipher | AuditError::Io(_) | AuditError::Sqlite(_) => {
            CommandError::new(ErrorCode::AuditUnavailable, "审计存储当前不可用。")
        }
    }
}

/// Appends one audit row through the shared audit path.
///
/// Kept as a thin wrapper so command handlers read the same way they did before
/// the shared module existed.
fn record_connection(
    state: &State<'_, AppState>,
    session_id: &str,
    host_id: &str,
    outcome: crate::types::audit::AuditOutcome,
) {
    crate::audit::record::connection(
        state.inner(),
        session_id,
        host_id,
        outcome,
        crate::types::audit::AuditActor::Human,
    );
}

/// `hostId -> sessionId` for every session that is actually connected.
///
/// Read before the database lock so the lock order stays sessions → database →
/// credentials, the same order `hosts_delete` uses.
fn active_sessions(state: &State<'_, AppState>) -> Result<Vec<(String, String)>, CommandError> {
    let sessions = session_lock(state)?;
    Ok(sessions
        .states()
        .into_iter()
        .filter(|(_, session_state)| *session_state == SessionState::Connected)
        .map(|(info, _)| (info.host_id, info.session_id))
        .collect())
}

/// Holds the "one connect attempt per host" slot for its lifetime.
///
/// Drop runs on every exit path, so an error, a timeout or an early return can
/// never leave a host permanently stuck in `sessionBusy`.
struct ConnectSlot<'a> {
    state: &'a AppState,
    host_id: String,
}

impl<'a> ConnectSlot<'a> {
    fn claim(state: &'a AppState, host_id: &str) -> Result<Self, CommandError> {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| CommandError::internal("会话状态当前不可用。"))?;
        if !sessions.begin_connecting(host_id) {
            return Err(CommandError::new(
                ErrorCode::SessionBusy,
                "该主机正在连接中，请等待本次连接结束。",
            ));
        }
        Ok(Self {
            state,
            host_id: host_id.to_string(),
        })
    }
}

impl Drop for ConnectSlot<'_> {
    fn drop(&mut self) {
        if let Ok(mut sessions) = self.state.sessions.lock() {
            sessions.finish_connecting(&self.host_id);
        }
    }
}

/// Reads the host metadata required to open a connection.
///
/// Returns a snapshot, not a live row: a session must keep using the config it
/// was opened with even if the host is edited while connected.
fn host_snapshot(
    state: &State<'_, AppState>,
    host_id: &str,
) -> Result<host_store::HostRow, CommandError> {
    let connection = database(state)?;
    host_store::get(&connection, host_id)
        .map_err(storage_error)?
        .ok_or_else(|| CommandError::not_found("该主机不存在，可能已被删除。"))
}

fn session_summaries(state: &State<'_, AppState>) -> Result<Vec<SessionSummary>, CommandError> {
    let sessions = session_lock(state)?;
    Ok(sessions
        .states()
        .into_iter()
        .map(|(info, session_state)| SessionSummary {
            session_id: info.session_id,
            host_id: info.host_id,
            host: info.host,
            username: info.username,
            state: session_state,
            connected_at: info.connected_at,
            last_error: None,
        })
        .collect())
}

#[tauri::command]
#[specta::specta]
pub async fn sessions_list(
    state: State<'_, AppState>,
) -> Result<Vec<SessionSummary>, CommandError> {
    session_summaries(&state)
}

/// Obtains a one-shot secret for a host, if one is needed.
///
/// The value is cloned out of the credential store only for the duration of the
/// connect attempt. It is held in a `Zeroizing` wrapper so it is wiped on drop,
/// and it is never placed in an error or a return value.
fn take_secret(
    state: &State<'_, AppState>,
    host_id: &str,
) -> Result<Option<zeroize::Zeroizing<String>>, CommandError> {
    let credentials = credential_lock(state)?;
    credentials
        .copy_secret(host_id)
        .map_err(|error| match error {
            CredentialError::StoreUnavailable => CommandError::new(
                ErrorCode::CredentialStoreUnavailable,
                "系统钥匙串不可用，无法读取已保存的凭据。请重新输入或改用「仅本次」。",
            ),
            // `copy_secret` only reports a keychain read failure. Treat any other
            // variant as unavailable too; the secret itself is never included.
            _ => CommandError::new(
                ErrorCode::CredentialStoreUnavailable,
                "无法读取该主机的凭据，请重新输入。",
            ),
        })
}

/// Completes trust for an observed key and opens the session.
///
/// `pinned` is the fingerprint the user actually saw. The handler refuses any
/// handshake that presents a different key, so a mid-handshake swap cannot be
/// smuggled in between observation and authentication.
async fn finish_connect(
    state: &State<'_, AppState>,
    host: host_store::HostRow,
    pinned: String,
) -> Result<SessionConnectResult, CommandError> {
    let secret = take_secret(state, &host.host_id)?;

    // The observed key must equal `pinned` (the handler enforces it), so the
    // returned fingerprint is intentionally unused here.
    let (handle, _observed) = crate::ssh::connect_authenticated(
        &host.host,
        host.port,
        &host.username,
        host.auth_kind,
        host.key_path.as_deref(),
        secret.as_ref().map(|value| value.as_str()),
        Some(&pinned),
    )
    .await?;

    let session_id = uuid::Uuid::new_v4().to_string();
    let info = SessionInfo {
        session_id: session_id.clone(),
        host_id: host.host_id.clone(),
        host: host.host.clone(),
        port: host.port,
        username: host.username.clone(),
        fingerprint_sha256: Some(pinned),
        connected_at: crate::storage::now_rfc3339_millis(),
    };

    {
        let connection = database(state)?;
        // Metadata only; the timestamp is written before the session is
        // published so a session can never exist without its connect time.
        host_store::mark_connected(&connection, &info.host_id, &info.connected_at)
            .map_err(storage_error)?;
    }

    let transport = Arc::new(tokio::sync::Mutex::new(handle));
    {
        let mut sessions = session_lock(state)?;
        sessions.insert_session(crate::ssh::Session {
            info: info.clone(),
            handle: Arc::clone(&transport),
            state: SessionState::Connected,
            host_id: host.host_id,
            host: host.host,
            port: host.port,
            username: host.username,
            auth_kind: host.auth_kind,
            key_path: host.key_path,
        });
    }

    // Full-state event plus a transport watcher: a dropped connection must be
    // reported even when no PTY is attached.
    crate::ssh::session_status::emit(
        &state.app,
        &info.session_id,
        &info.host_id,
        SessionState::Connected,
        None,
        None,
    );
    tauri::async_runtime::spawn(crate::ssh::session_status::watch(
        state.app.clone(),
        info.session_id.clone(),
        info.host_id.clone(),
        transport,
    ));

    // Connection lifecycle is auditable even before any AI action exists (§10.1).
    record_connection(
        state,
        &info.session_id,
        &info.host_id,
        crate::types::audit::AuditOutcome::Connected,
    );

    Ok(SessionConnectResult::Connected { session: info })
}

#[tauri::command]
#[specta::specta]
pub async fn session_connect(
    host_id: String,
    state: State<'_, AppState>,
) -> Result<SessionConnectResult, CommandError> {
    let host = host_snapshot(&state, &host_id)?;

    // Already connected: idempotent, as the contract requires. A stale entry for
    // a dropped transport is retired first so a reconnect is not blocked by it.
    let existing = {
        let sessions = session_lock(&state)?;
        sessions
            .states()
            .into_iter()
            .find(|(info, _)| info.host_id == host_id)
    };
    if let Some((info, session_state)) = existing {
        if session_state == SessionState::Connected {
            return Ok(SessionConnectResult::Connected { session: info });
        }
        // A stale entry can still own a transfer task. Flag it before the session
        // is removed so the task reports `cancelled`, not a delayed failure
        // (§5.6). The replacement session gets a new id, so no slot is reused.
        crate::ssh::sftp::cancel_session_transfer(&state.transfers, &info.session_id);
        crate::ssh::terminal::close_terminal_for_session(
            &state.app,
            &info.session_id,
            crate::types::terminal::TerminalCloseReason::Replaced,
        );
        let mut sessions = session_lock(&state)?;
        sessions.remove_session(&info.session_id);
        // A retired session's conversation must not survive into the new one.
        state.ai.drop_session(&info.session_id);
    }

    // One transport per host: a concurrent attempt is refused, not queued.
    let _slot = ConnectSlot::claim(state.inner(), &host_id)?;

    // A password host needs a secret before we touch the network at all.
    let secret_needed = host.auth_kind == AuthKind::Password;
    if secret_needed {
        let credentials = credential_lock(&state)?;
        if !credentials.is_configured(&host_id) {
            return Err(CommandError::new(
                ErrorCode::CredentialRequired,
                "该主机使用密码认证，请先输入密码。",
            ));
        }
    }

    // Known-hosts decision: trusted, changed, or unknown.
    //
    // The key type is not known before the handshake, so any stored key for this
    // host/port is used as the reference and compared after the probe.
    let trusted = {
        let connection = database(&state)?;
        crate::storage::known_hosts::first_for_host(&connection, &host.host, host.port)
            .map_err(|_| CommandError::internal("读取主机指纹记录时出错。"))?
    };

    match crate::ssh::probe(&host.host, host.port).await {
        crate::ssh::ProbeResult::Failed(error) => Err(error),
        crate::ssh::ProbeResult::KeyObserved(key) => {
            match trusted {
                // Trusted and unchanged: connect with the pinned fingerprint.
                Some(stored) if stored.fingerprint_sha256 == key.fingerprint_sha256 => {
                    finish_connect(&state, host, stored.fingerprint_sha256).await
                }
                // Trusted but different: hard reject, no "continue anyway" path.
                Some(_) => {
                    let challenge_id = uuid::Uuid::new_v4().to_string();
                    let challenge = crate::ssh::build_challenge(
                        challenge_id.clone(),
                        &host.host,
                        host.port,
                        &key,
                        crate::types::sessions::HostKeyChallengeReason::Changed,
                    );
                    let mut sessions = session_lock(&state)?;
                    sessions.insert_challenge(crate::ssh::PendingChallenge {
                        challenge: challenge.clone(),
                        host_id: host.host_id,
                        pinned: key.fingerprint_sha256,
                        auth_kind: host.auth_kind,
                        key_path: host.key_path,
                        host: host.host,
                        port: host.port,
                        username: host.username,
                        expires_at_ms: crate::ssh::now_millis() + crate::ssh::challenge_ttl_ms(),
                    });
                    Ok(SessionConnectResult::HostKeyChallenge { challenge })
                }
                // Unknown host: ask the user, never trust silently.
                None => {
                    let challenge_id = uuid::Uuid::new_v4().to_string();
                    let challenge = crate::ssh::build_challenge(
                        challenge_id.clone(),
                        &host.host,
                        host.port,
                        &key,
                        crate::types::sessions::HostKeyChallengeReason::Unknown,
                    );
                    let mut sessions = session_lock(&state)?;
                    sessions.insert_challenge(crate::ssh::PendingChallenge {
                        challenge: challenge.clone(),
                        host_id: host.host_id,
                        pinned: key.fingerprint_sha256,
                        auth_kind: host.auth_kind,
                        key_path: host.key_path,
                        host: host.host,
                        port: host.port,
                        username: host.username,
                        expires_at_ms: crate::ssh::now_millis() + crate::ssh::challenge_ttl_ms(),
                    });
                    Ok(SessionConnectResult::HostKeyChallenge { challenge })
                }
            }
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn session_resolve_host_key(
    challenge_id: String,
    decision: HostKeyDecision,
    state: State<'_, AppState>,
) -> Result<SessionConnectResult, CommandError> {
    let Some(pending) = ({
        let mut sessions = session_lock(&state)?;
        // Deliberately not pruned here: the command needs to tell "expired" from
        // "never existed" so the UI can offer the right recovery.
        sessions.take_challenge(&challenge_id)
    }) else {
        return Err(CommandError::new(
            ErrorCode::ChallengeNotFound,
            "该指纹确认已失效，请重新连接主机。",
        ));
    };

    if pending.expires_at_ms <= crate::ssh::now_millis() {
        return Err(CommandError::new(
            ErrorCode::ChallengeExpired,
            "该指纹确认已过期，请重新连接主机。",
        ));
    }

    // The decision must be one the backend offered for this challenge.
    if !pending.challenge.allowed_decisions.contains(&decision) {
        return Err(CommandError::new(
            ErrorCode::DecisionNotAllowed,
            "后端未允许该种指纹决策。",
        ));
    }

    if decision == HostKeyDecision::Reject {
        return Ok(SessionConnectResult::Rejected);
    }

    let _slot = ConnectSlot::claim(state.inner(), &pending.host_id)?;

    let host = host_snapshot(&state, &pending.host_id)?;

    // Trust is recorded only after the pinned key successfully authenticates, so
    // a failed login cannot leave a permanently trusted entry behind.
    let result = finish_connect(&state, host.clone(), pending.pinned.clone()).await;

    if let Ok(SessionConnectResult::Connected { .. }) = &result {
        let connection = database(&state)?;
        crate::ssh::remember_host_key(
            &connection,
            &host.host,
            host.port,
            &pending.challenge.key_type,
            &pending.pinned,
            &pending.challenge.public_key,
        )?;
    }

    result
}

#[tauri::command]
#[specta::specta]
pub async fn session_close(
    session_id: String,
    state: State<'_, AppState>,
) -> Result<(), CommandError> {
    // An upload cannot outlive its session: flag it before the transport entry
    // disappears so the task reports `finished(cancelled)` at the next chunk
    // boundary (§5.6). This also releases the one-upload slot once it stops.
    crate::ssh::sftp::cancel_session_transfer(&state.transfers, &session_id);

    // Retire the PTY first so its reader task stops before the transport drops,
    // and the user gets one `terminal-closed` with the real reason.
    crate::ssh::terminal::close_terminal_for_session(
        &state.app,
        &session_id,
        crate::types::terminal::TerminalCloseReason::UserDetach,
    );

    let removed = {
        let mut sessions = session_lock(&state)?;
        sessions.remove_session(&session_id)
    };
    // Closing a session deletes its conversation, cancels any live run and
    // drops every pending proposal and scope grant (§6.4, §9.3).
    state.ai.drop_session(&session_id);
    state.approvals.clear_session(&session_id);
    // Closing is idempotent: a session that is already gone is not an error, but
    // the connection must be dropped so the transport closes.
    if let Some(session) = removed {
        let closed_session_id = session.info.session_id.clone();
        let closed_host_id = session.host_id.clone();
        drop(session);
        crate::ssh::session_status::emit(
            &state.app,
            &closed_session_id,
            &closed_host_id,
            SessionState::Closed,
            Some(crate::types::sessions::SessionStatusReason::User),
            None,
        );
        record_connection(
            &state,
            &closed_session_id,
            &closed_host_id,
            crate::types::audit::AuditOutcome::Disconnected,
        );
    }
    Ok(())
}

/// Reopens the transport for an existing session as a **new** session.
///
/// Contract §6.3 / §7: the old session and its PTY are retired first, so no
/// authorization, proposal or attachment can be reused. A changed host key is a
/// hard reject (`hostKeyChanged`); an untrusted host cannot be silently trusted
/// by reconnecting.
#[tauri::command]
#[specta::specta]
pub async fn session_reconnect(
    session_id: String,
    state: State<'_, AppState>,
) -> Result<SessionInfo, CommandError> {
    let host_id = {
        let sessions = session_lock(&state)?;
        sessions
            .get(&session_id)
            .map(|session| session.host_id.clone())
            .ok_or_else(|| CommandError::not_found("该会话不存在，可能已关闭。"))?
    };
    let host = host_snapshot(&state, &host_id)?;

    // A password host needs its in-memory secret; it is not re-prompted here
    // because the contract maps a missing secret to `credentialRequired`.
    if host.auth_kind == AuthKind::Password && !credential_lock(&state)?.is_configured(&host_id) {
        return Err(CommandError::new(
            ErrorCode::CredentialRequired,
            "该主机需要重新输入密码后才能重连。",
        ));
    }

    let trusted = {
        let connection = database(&state)?;
        crate::storage::known_hosts::first_for_host(&connection, &host.host, host.port)
            .map_err(|_| CommandError::internal("读取主机指纹记录时出错。"))?
    };
    let Some(trusted) = trusted else {
        // Trust must be established through the challenge flow, not a reconnect.
        return Err(CommandError::new(
            ErrorCode::ReconnectFailed,
            "该主机尚未被信任，请重新连接并确认指纹。",
        ));
    };

    let _slot = ConnectSlot::claim(state.inner(), &host_id)?;

    // The old session is about to be replaced, so its upload must stop as
    // `cancelled` instead of writing to a transport the user can no longer see
    // (§5.6). Flag it before the PTY/transport teardown.
    crate::ssh::sftp::cancel_session_transfer(&state.transfers, &session_id);

    // Retire the old session and its PTY before touching the network.
    crate::ssh::session_status::emit(
        &state.app,
        &session_id,
        &host_id,
        SessionState::Reconnecting,
        Some(crate::types::sessions::SessionStatusReason::User),
        None,
    );
    crate::ssh::terminal::close_terminal_for_session(
        &state.app,
        &session_id,
        crate::types::terminal::TerminalCloseReason::Replaced,
    );
    // Only a session that was still connected produces a disconnect record; an
    // already-dropped session was recorded by the transport watcher.
    let was_connected = {
        let mut sessions = session_lock(&state)?;
        let was_connected = sessions
            .get(&session_id)
            .map(|session| session.state == SessionState::Connected)
            .unwrap_or(false);
        sessions.remove_session(&session_id);
        was_connected
    };
    // Reconnect produces a new session id; old history, proposals and scope
    // grants die with the old one (§5.2, §6.4, §9.3).
    state.ai.drop_session(&session_id);
    state.approvals.clear_session(&session_id);
    if was_connected {
        record_connection(
            &state,
            &session_id,
            &host_id,
            crate::types::audit::AuditOutcome::Disconnected,
        );
    }

    let observed = match crate::ssh::probe(&host.host, host.port).await {
        crate::ssh::ProbeResult::Failed(_) => {
            return Err(CommandError::new(
                ErrorCode::ReconnectFailed,
                "重新连接失败，请检查网络后手动重试。",
            ))
        }
        crate::ssh::ProbeResult::KeyObserved(key) => key,
    };

    if observed.fingerprint_sha256 != trusted.fingerprint_sha256 {
        return Err(CommandError::new(
            ErrorCode::HostKeyChanged,
            "主机密钥已变化，重连被拒绝。请人工核对后删除主机并重新添加。",
        ));
    }

    match finish_connect(&state, host, trusted.fingerprint_sha256).await {
        Ok(SessionConnectResult::Connected { session }) => Ok(session),
        // Reconnect never returns a challenge or a rejection; those paths only
        // exist for a fresh `session_connect`.
        Ok(_) => Err(CommandError::new(
            ErrorCode::ReconnectFailed,
            "重新连接未建立会话，请手动重试。",
        )),
        Err(error) => Err(match error.code {
            ErrorCode::AuthFailed
            | ErrorCode::CredentialRequired
            | ErrorCode::HostKeyChanged
            | ErrorCode::HostUnreachable => error,
            _ => CommandError::new(ErrorCode::ReconnectFailed, "重新连接失败，请手动重试。"),
        }),
    }
}

// --- Terminal (contract §6.3 / §8.1, delivered in P1d) ---------------------

/// Releases the "one attach at a time" reservation on every exit path.
struct AttachSlot<'a> {
    state: &'a AppState,
    session_id: String,
}

impl<'a> AttachSlot<'a> {
    fn claim(state: &'a AppState, session_id: &str) -> Result<Self, CommandError> {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| CommandError::internal("会话状态当前不可用。"))?;
        if sessions.has_attachment(session_id) || !sessions.begin_attach(session_id) {
            return Err(CommandError::new(
                ErrorCode::TerminalAlreadyAttached,
                "该会话已有终端，请复用或先 detach。",
            ));
        }
        Ok(Self {
            state,
            session_id: session_id.to_string(),
        })
    }
}

impl Drop for AttachSlot<'_> {
    fn drop(&mut self) {
        if let Ok(mut sessions) = self.state.sessions.lock() {
            sessions.finish_attach(&self.session_id);
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn terminal_attach(
    session_id: String,
    cols: u16,
    rows: u16,
    output: Channel<RawTerminalChunk>,
    state: State<'_, AppState>,
) -> Result<TerminalInfo, CommandError> {
    let handle = {
        let sessions = session_lock(&state)?;
        let Some(session) = sessions.get(&session_id) else {
            tracing::warn!(session_id = %session_id, "terminal attach for an unknown session");
            return Err(CommandError::new(
                ErrorCode::NotConnected,
                "该会话不存在或已断开。",
            ));
        };
        Arc::clone(&session.handle)
    };

    let _slot = AttachSlot::claim(state.inner(), &session_id)?;

    // Open the channel and request the PTY before publishing the attachment, so
    // a failed setup never leaves a half-attached terminal in the registry.
    let channel = {
        let handle = handle.lock().await;
        handle.channel_open_session().await.map_err(|error| {
            // A refused channel is a server/PTY policy answer, not a dropped
            // transport: reporting `notConnected` here would make the UI offer a
            // pointless reconnect.
            tracing::warn!(?error, "channel_open_session failed");
            CommandError::new(
                ErrorCode::PtyUnavailable,
                "服务器拒绝打开终端通道，请检查 SSH 服务的会话限制。",
            )
        })?
    };

    let info = crate::ssh::terminal::build_info(&session_id, cols, rows);
    if channel
        .request_pty(
            true,
            "xterm-256color",
            u32::from(info.cols),
            u32::from(info.rows),
            0,
            0,
            &[],
        )
        .await
        .is_err()
    {
        let _ = channel.close().await;
        return Err(CommandError::new(
            ErrorCode::PtyUnavailable,
            "服务器拒绝分配终端，请检查 SSH 服务的 PTY 限制。",
        ));
    }
    if channel.request_shell(true).await.is_err() {
        let _ = channel.close().await;
        return Err(CommandError::new(
            ErrorCode::PtyUnavailable,
            "服务器拒绝打开交互式 shell。",
        ));
    }

    let (read, writer) = channel.split();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
    let attachment = crate::ssh::terminal::Attachment::new(info.clone(), Arc::new(writer), stop_tx);
    let flow = Arc::clone(attachment.flow());

    // Another attach winning the race must not leave an orphan PTY behind.
    let rejected = {
        let mut sessions = session_lock(&state)?;
        match sessions.insert_attachment(attachment) {
            Ok(()) => None,
            Err(existing) => Some(Arc::clone(&existing.writer)),
        }
    };
    if let Some(writer) = rejected {
        let _ = writer.close().await;
        return Err(CommandError::new(
            ErrorCode::TerminalAlreadyAttached,
            "该会话已有终端，请复用或先 detach。",
        ));
    }

    tauri::async_runtime::spawn(crate::ssh::terminal::pump_output(
        read,
        output,
        Arc::clone(&flow),
        state.app.clone(),
        info.session_id.clone(),
        info.terminal_id.clone(),
        stop_rx,
    ));
    tauri::async_runtime::spawn(crate::ssh::terminal::watch_ack(
        flow,
        state.app.clone(),
        info.session_id.clone(),
        info.terminal_id.clone(),
    ));

    tracing::info!(
        session_id = %info.session_id,
        cols = info.cols,
        rows = info.rows,
        "terminal attached"
    );
    Ok(info)
}

#[tauri::command]
#[specta::specta]
pub async fn terminal_write(
    session_id: String,
    data: String,
    state: State<'_, AppState>,
) -> Result<(), CommandError> {
    crate::ssh::terminal::validate_write(&data)?;
    if data.is_empty() {
        return Ok(());
    }

    let writer = {
        let sessions = session_lock(&state)?;
        if sessions.get(&session_id).is_none() {
            return Err(CommandError::new(
                ErrorCode::NotConnected,
                "该会话不存在或已断开。",
            ));
        }
        let attachment = sessions
            .attachment(&session_id)
            .ok_or_else(|| CommandError::new(ErrorCode::TerminalNotAttached, "终端尚未打开。"))?;
        Arc::clone(&attachment.writer)
    };

    // Human keystrokes are written verbatim: no parsing, no command extraction,
    // no execution on this side (§6.3). A dead transport is a connection loss,
    // reported through `terminal-closed` rather than a fake success.
    if writer.data_bytes(data.into_bytes()).await.is_err() {
        crate::ssh::terminal::close_terminal_for_session(
            &state.app,
            &session_id,
            crate::types::terminal::TerminalCloseReason::ConnectionLost,
        );
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn terminal_resize(
    session_id: String,
    cols: u16,
    rows: u16,
    state: State<'_, AppState>,
) -> Result<(), CommandError> {
    let writer = {
        let sessions = session_lock(&state)?;
        if sessions.get(&session_id).is_none() {
            return Err(CommandError::new(
                ErrorCode::NotConnected,
                "该会话不存在或已断开。",
            ));
        }
        let attachment = sessions
            .attachment(&session_id)
            .ok_or_else(|| CommandError::new(ErrorCode::TerminalNotAttached, "终端尚未打开。"))?;
        Arc::clone(&attachment.writer)
    };

    let cols = u32::from(crate::ssh::terminal::clamp_cols(cols));
    let rows = u32::from(crate::ssh::terminal::clamp_rows(rows));
    let _ = writer.window_change(cols, rows, 0, 0).await;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn terminal_ack(
    session_id: String,
    bytes: u64,
    state: State<'_, AppState>,
) -> Result<(), CommandError> {
    // Unknown sessions and stale acks are silently ignored (§6.3): an ack is a
    // flow-control hint, never an authorization or a command.
    let flow = {
        let sessions = session_lock(&state)?;
        sessions
            .attachment(&session_id)
            .map(|attachment| Arc::clone(attachment.flow()))
    };
    if let Some(flow) = flow {
        flow.ack(bytes);
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn terminal_detach(
    session_id: String,
    state: State<'_, AppState>,
) -> Result<(), CommandError> {
    // Idempotent: detaching a session without a PTY is a no-op, and the SSH
    // session stays open for AI tools (§6.3).
    crate::ssh::terminal::close_terminal_for_session(
        &state.app,
        &session_id,
        crate::types::terminal::TerminalCloseReason::UserDetach,
    );
    Ok(())
}

// --- File transfer (contract §6.7, §6.8, v1.7 / v1.8) ----------------------

/// Opens the native file picker for an upload.
///
/// Returns an opaque, single-use token plus display metadata. The absolute path
/// stays in [`crate::ssh::sftp::LocalFiles`]: the webview never receives it, so a
/// compromised webview cannot ask `upload_start` to read a different file.
#[tauri::command]
#[specta::specta]
pub async fn transfer_pick_local_file(
    state: State<'_, AppState>,
) -> Result<Option<LocalFileSelection>, CommandError> {
    let picked = pick_file_owned(&state.app, || {
        rfd::FileDialog::new().set_title("选择要上传的文件")
    })
    .await?;

    let Some(path) = picked else {
        return Ok(None);
    };
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "未命名文件".to_string());
    let size_bytes = std::fs::metadata(&path).map(|data| data.len()).unwrap_or(0);

    let mut files = state
        .local_files
        .lock()
        .map_err(|_| CommandError::internal("本地文件选择状态当前不可用。"))?;
    Ok(Some(files.insert(path, file_name, size_bytes)))
}

/// Uploads one picked file to the session's host over SFTP.
///
/// Contract §6.7: the argument list deliberately has no local path, only the
/// token. This command returns as soon as the transfer is accepted; progress and
/// the terminal outcome arrive on `progress`.
#[tauri::command]
#[specta::specta]
pub async fn upload_start(
    session_id: String,
    local_token: String,
    remote_path: String,
    overwrite: bool,
    progress: Channel<UploadEvent>,
    state: State<'_, AppState>,
) -> Result<UploadInfo, CommandError> {
    // Validate everything the webview controls before consuming the token: a
    // rejected request must not burn the user's selection.
    crate::types::transfer::validate_remote_path(&remote_path)?;
    let transport = crate::ssh::sftp::transport_for(&state.sessions, &session_id)?;
    let host_id = {
        let sessions = session_lock(&state)?;
        sessions
            .get(&session_id)
            .map(|session| session.host_id.clone())
            .ok_or_else(|| CommandError::new(ErrorCode::NotConnected, "该会话不存在或已断开。"))?
    };

    // Claim the session slot *before* consuming the token: a busy session must
    // not burn the user's selection, otherwise the picker has to be reopened for
    // no reason.
    let transfer_id = uuid::Uuid::new_v4().to_string();
    let handle = {
        let mut transfers = state
            .transfers
            .lock()
            .map_err(|_| CommandError::internal("文件传输状态当前不可用。"))?;
        transfers.begin(&session_id, &transfer_id)?
    };

    let picked = match state
        .local_files
        .lock()
        .map_err(|_| CommandError::internal("本地文件选择状态当前不可用。"))?
        .take(&local_token)
    {
        Ok(picked) => picked,
        Err(error) => {
            // Release the slot we just claimed so the failure leaves no trace.
            if let Ok(mut transfers) = state.transfers.lock() {
                transfers.finish(&session_id, &transfer_id);
            }
            return Err(error);
        }
    };

    tracing::info!(
        %session_id,
        %transfer_id,
        size_bytes = picked.size_bytes(),
        "upload accepted"
    );

    let info = UploadInfo {
        transfer_id: transfer_id.clone(),
        session_id: session_id.clone(),
        remote_path: remote_path.clone(),
        file_name: picked.file_name().to_string(),
        size_bytes: picked.size_bytes(),
        started_at: crate::storage::now_rfc3339_millis(),
    };

    // Audit `started` before any byte is written; best effort, because a manual
    // transfer must not be blocked by a missing audit key (§10.3).
    record_transfer(
        &state.audit_sink(),
        &session_id,
        &host_id,
        &crate::ssh::sftp::describe(&info),
        crate::types::audit::AuditOutcome::Started,
        crate::types::approval::CapabilityTag::WriteFile,
        None,
        None,
    );

    spawn_upload(
        transport,
        state.app.clone(),
        Arc::clone(&state.transfers),
        handle,
        picked,
        info.clone(),
        overwrite,
        progress,
        host_id,
        state.audit_sink(),
    );

    Ok(info)
}

/// Cancels one upload. Idempotent: unknown or already finished ids succeed.
#[tauri::command]
#[specta::specta]
pub async fn upload_cancel(
    transfer_id: String,
    state: State<'_, AppState>,
) -> Result<(), CommandError> {
    let mut transfers = state
        .transfers
        .lock()
        .map_err(|_| CommandError::internal("文件传输状态当前不可用。"))?;
    transfers.cancel(&transfer_id);
    Ok(())
}

/// Lists one remote directory (`contract.md` v1.8 §6.8).
///
/// Read-only and outside the transfer slot: it opens its own short-lived SFTP
/// subsystem, returns metadata only, and writes no audit row.
#[tauri::command]
#[specta::specta]
pub async fn remote_list_dir(
    session_id: String,
    path: String,
    state: State<'_, AppState>,
) -> Result<RemoteDirListing, CommandError> {
    crate::types::transfer::validate_remote_dir_path(&path)?;
    let transport = crate::ssh::sftp::transport_for(&state.sessions, &session_id)?;
    let sftp = {
        let guard = transport.lock().await;
        crate::ssh::sftp::open_subsystem(&guard).await?
    };
    let listing = crate::ssh::sftp::list_directory(&sftp, &session_id, &path).await;
    // The SSH transport itself stays open for the PTY and AI tools.
    let _ = sftp.close().await;
    listing
}

/// Opens the native save dialog for a download target.
///
/// The selected absolute path stays in Rust; the webview only receives a
/// single-use token (`contract.md` v1.8 §6.8). Cancelling returns `null`.
#[tauri::command]
#[specta::specta]
pub async fn transfer_pick_save_path(
    suggested_name: Option<String>,
    state: State<'_, AppState>,
) -> Result<Option<LocalSaveSelection>, CommandError> {
    let suggestion = suggested_name.unwrap_or_default();
    crate::types::transfer::validate_suggested_name(&suggestion)?;
    let picked = pick_save_owned(&state.app, move || {
        let mut dialog = rfd::FileDialog::new().set_title("选择下载保存位置");
        let trimmed = suggestion.trim();
        if !trimmed.is_empty() {
            dialog = dialog.set_file_name(trimmed);
        }
        dialog
    })
    .await?;

    let Some(path) = picked else {
        return Ok(None);
    };
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| CommandError::new(ErrorCode::Unavailable, "所选文件名不可用，请重新选择。"))?
        .to_string();
    let mut targets = state
        .save_targets
        .lock()
        .map_err(|_| CommandError::internal("保存位置状态当前不可用。"))?;
    Ok(Some(targets.insert(path, file_name)))
}

/// Starts a download to a path previously chosen in the native save dialog.
///
/// The order mirrors `upload_start` (§6.8): validate the webview-controlled
/// fields, claim the session slot, then consume the one-shot token, so a busy
/// session does not burn the user's choice.
#[tauri::command]
#[specta::specta]
pub async fn download_start(
    session_id: String,
    remote_path: String,
    save_token: String,
    progress: Channel<DownloadEvent>,
    state: State<'_, AppState>,
) -> Result<DownloadInfo, CommandError> {
    crate::types::transfer::validate_remote_path(&remote_path)?;
    let transport = crate::ssh::sftp::transport_for(&state.sessions, &session_id)?;
    let host_id = {
        let sessions = session_lock(&state)?;
        sessions
            .get(&session_id)
            .map(|session| session.host_id.clone())
            .ok_or_else(|| CommandError::new(ErrorCode::NotConnected, "该会话不存在或已断开。"))?
    };

    let transfer_id = uuid::Uuid::new_v4().to_string();
    let handle = {
        let mut transfers = state
            .transfers
            .lock()
            .map_err(|_| CommandError::internal("文件传输状态当前不可用。"))?;
        transfers.begin(&session_id, &transfer_id)?
    };

    let target = match state
        .save_targets
        .lock()
        .map_err(|_| CommandError::internal("保存位置状态当前不可用。"))?
        .take(&save_token)
    {
        Ok(target) => target,
        Err(error) => {
            if let Ok(mut transfers) = state.transfers.lock() {
                transfers.finish(&session_id, &transfer_id);
            }
            return Err(error);
        }
    };

    tracing::info!(
        %session_id,
        %transfer_id,
        "download accepted"
    );

    let info = DownloadInfo {
        transfer_id: transfer_id.clone(),
        session_id: session_id.clone(),
        remote_path: remote_path.clone(),
        file_name: target.file_name().to_string(),
        started_at: crate::storage::now_rfc3339_millis(),
    };

    record_transfer(
        &state.audit_sink(),
        &session_id,
        &host_id,
        &crate::ssh::sftp::describe_download(&info),
        crate::types::audit::AuditOutcome::Started,
        crate::types::approval::CapabilityTag::ReadFile,
        None,
        None,
    );

    spawn_download(
        transport,
        state.app.clone(),
        Arc::clone(&state.transfers),
        handle,
        target,
        info.clone(),
        progress,
        host_id,
        state.audit_sink(),
    );

    Ok(info)
}

/// Cancels one download. Idempotent: unknown or already finished ids succeed.
#[tauri::command]
#[specta::specta]
pub async fn download_cancel(
    transfer_id: String,
    state: State<'_, AppState>,
) -> Result<(), CommandError> {
    let mut transfers = state
        .transfers
        .lock()
        .map_err(|_| CommandError::internal("文件传输状态当前不可用。"))?;
    transfers.cancel(&transfer_id);
    Ok(())
}

/// Writes one `fileTransfer` audit row. Failures are logged, never propagated.
///
/// The parameters are the independent fields of an audit entry (which transfer,
/// which host, what was done, how it ended); grouping them into a struct would
/// only rename the same argument list at every call site.
#[allow(clippy::too_many_arguments)]
fn record_transfer(
    sink: &crate::audit::record::AuditSink,
    session_id: &str,
    host_id: &str,
    command: &str,
    outcome: crate::types::audit::AuditOutcome,
    capability: crate::types::approval::CapabilityTag,
    exit_code: Option<i32>,
    duration_ms: Option<u32>,
) {
    sink.best_effort(crate::audit::NewEntry {
        kind: crate::types::audit::AuditKind::FileTransfer,
        actor: crate::types::audit::AuditActor::Human,
        session_id: Some(session_id),
        host_id: Some(host_id),
        conversation_id: None,
        proposal_id: None,
        command: Some(command),
        risk_level: None,
        capabilities: vec![capability],
        decision: None,
        effective_scope: None,
        confirmed_by: None,
        exit_code,
        duration_ms,
        outcome,
    });
}

/// Background driver: opens SFTP, transfers, releases the slot, writes the
/// closing audit row.
///
/// It takes only owned, cloneable handles so it can outlive the command that
/// started it: an in-flight upload must not keep a `State<'_>` borrow alive.
#[allow(clippy::too_many_arguments)]
fn spawn_upload(
    transport: crate::ssh::sftp::Transport,
    app: tauri::AppHandle,
    transfers: Arc<std::sync::Mutex<crate::ssh::sftp::TransferRegistry>>,
    handle: crate::ssh::sftp::ActiveTransferHandle,
    picked: crate::ssh::sftp::PickedFile,
    info: UploadInfo,
    overwrite: bool,
    progress: Channel<UploadEvent>,
    host_id: String,
    audit: crate::audit::record::AuditSink,
) {
    use crate::types::transfer::UploadOutcome;

    tauri::async_runtime::spawn(async move {
        let session_id = info.session_id.clone();
        let transfer_id = info.transfer_id.clone();
        // Taken out so the pre-check failure path can still deliver the one
        // `finished` event the channel contract promises (§8.3).
        let mut progress = Some(progress);

        // Stage 1: open the subsystem and resolve the remote path. A failure
        // here happens before any byte is written, so it is reported directly
        // instead of leaving the UI waiting for a terminal event.
        let prelude: Result<(russh_sftp::client::SftpSession, String), CommandError> = async {
            let sftp = {
                let guard = transport.lock().await;
                crate::ssh::sftp::open_subsystem(&guard).await?
            };
            match crate::ssh::sftp::normalise_remote_path(&sftp, &info.remote_path).await {
                Ok(remote) => Ok((sftp, remote)),
                Err(error) => {
                    let _ = sftp.close().await;
                    Err(error)
                }
            }
        }
        .await;

        let result: Result<
            crate::ssh::sftp::UploadReport,
            (crate::types::transfer::UploadOutcome, CommandError),
        > = match prelude {
            Err(error) => {
                // A session retired while the prelude was opening SFTP must still
                // close as `cancelled`, not as an incidental failure (§5.6).
                if handle.is_cancelled() {
                    let error = crate::ssh::sftp::cancelled_error();
                    if let Some(channel) = progress.take() {
                        crate::ssh::sftp::fail_before_transfer(
                            channel,
                            &transfer_id,
                            &info.remote_path,
                            info.size_bytes,
                            error.clone(),
                            UploadOutcome::Cancelled,
                        );
                    }
                    Err((UploadOutcome::Cancelled, error))
                } else {
                    if let Some(channel) = progress.take() {
                        crate::ssh::sftp::fail_before_transfer(
                            channel,
                            &transfer_id,
                            &info.remote_path,
                            info.size_bytes,
                            error.clone(),
                            UploadOutcome::Failed,
                        );
                    }
                    Err((UploadOutcome::Failed, error))
                }
            }
            Ok((sftp, remote)) => {
                let report = crate::ssh::sftp::run_upload(
                    &sftp,
                    &picked,
                    &remote,
                    overwrite,
                    progress.take().expect("progress channel"),
                    &transfer_id,
                    &handle,
                )
                .await;
                // Closing the subsystem is best effort: the transport stays open
                // for the PTY and AI tools (§6.3).
                let _ = sftp.close().await;
                Ok(report)
            }
        };

        let (command, outcome, exit_code, duration_ms, log_error) = match result {
            Ok(report) => {
                let outcome = match report.outcome {
                    UploadOutcome::Completed => crate::types::audit::AuditOutcome::Transferred,
                    UploadOutcome::Cancelled => crate::types::audit::AuditOutcome::Cancelled,
                    UploadOutcome::Failed => crate::types::audit::AuditOutcome::Failed,
                };
                let _ = report.transferred_bytes;
                (
                    crate::ssh::sftp::describe(&info),
                    outcome,
                    None,
                    Some(report.duration_ms),
                    report.error,
                )
            }
            Err((transfer_outcome, error)) => {
                let outcome = match transfer_outcome {
                    UploadOutcome::Completed => crate::types::audit::AuditOutcome::Transferred,
                    UploadOutcome::Cancelled => crate::types::audit::AuditOutcome::Cancelled,
                    UploadOutcome::Failed => crate::types::audit::AuditOutcome::Failed,
                };
                (
                    crate::ssh::sftp::describe(&info),
                    outcome,
                    None,
                    None,
                    Some(error),
                )
            }
        };

        record_transfer(
            &audit,
            &session_id,
            &host_id,
            &command,
            outcome,
            crate::types::approval::CapabilityTag::WriteFile,
            exit_code,
            duration_ms,
        );
        if let Some(error) = log_error {
            tracing::info!(
                %session_id,
                %transfer_id,
                code = ?error.code,
                "upload did not complete"
            );
        }

        // Release the session slot so the next upload can start. Also cancelled
        // transfers reach this point: the transfer loop checks the flag at each
        // chunk boundary and then reports `cancelled`.
        if let Ok(mut registry) = transfers.lock() {
            registry.finish(&session_id, &transfer_id);
        }
        // `app` is kept alive for the whole task so an application shutdown
        // cannot outlive an in-flight write; dropping it here is the last use.
        drop(app);
    });
}

/// Background driver for one download: opens SFTP, checks the remote file,
/// copies it into a temporary sibling, replaces the target, releases the slot
/// and writes the closing audit row.
#[allow(clippy::too_many_arguments)]
fn spawn_download(
    transport: crate::ssh::sftp::Transport,
    app: tauri::AppHandle,
    transfers: Arc<std::sync::Mutex<crate::ssh::sftp::TransferRegistry>>,
    handle: crate::ssh::sftp::ActiveTransferHandle,
    target: crate::ssh::sftp::SaveTarget,
    info: DownloadInfo,
    progress: Channel<DownloadEvent>,
    host_id: String,
    audit: crate::audit::record::AuditSink,
) {
    use crate::types::transfer::DownloadOutcome;

    tauri::async_runtime::spawn(async move {
        let session_id = info.session_id.clone();
        let transfer_id = info.transfer_id.clone();
        let mut progress = Some(progress);

        let prelude: Result<(russh_sftp::client::SftpSession, String, u64), CommandError> = async {
            let sftp = {
                let guard = transport.lock().await;
                crate::ssh::sftp::open_subsystem(&guard).await?
            };
            let remote =
                match crate::ssh::sftp::normalise_remote_path(&sftp, &info.remote_path).await {
                    Ok(remote) => remote,
                    Err(error) => {
                        let _ = sftp.close().await;
                        return Err(error);
                    }
                };
            let metadata = match sftp.metadata(&remote).await {
                Ok(metadata) => metadata,
                Err(_) => {
                    let _ = sftp.close().await;
                    return Err(CommandError::new(
                        ErrorCode::RemotePathDenied,
                        "远端文件不存在或不可访问。",
                    ));
                }
            };
            if !metadata.is_regular() {
                let _ = sftp.close().await;
                return Err(CommandError::new(
                    ErrorCode::RemotePathDenied,
                    "远端路径不是普通文件。",
                ));
            }
            Ok((sftp, remote, metadata.size.unwrap_or(0)))
        }
        .await;

        let result: Result<
            crate::ssh::sftp::DownloadReport,
            (crate::types::transfer::DownloadOutcome, CommandError),
        > = match prelude {
            Err(error) => {
                if handle.is_cancelled() {
                    let error = crate::ssh::sftp::cancelled_download_error();
                    if let Some(channel) = progress.take() {
                        crate::ssh::sftp::fail_before_download(
                            channel,
                            &transfer_id,
                            &info.remote_path,
                            error.clone(),
                            DownloadOutcome::Cancelled,
                        );
                    }
                    Err((DownloadOutcome::Cancelled, error))
                } else {
                    if let Some(channel) = progress.take() {
                        crate::ssh::sftp::fail_before_download(
                            channel,
                            &transfer_id,
                            &info.remote_path,
                            error.clone(),
                            DownloadOutcome::Failed,
                        );
                    }
                    Err((DownloadOutcome::Failed, error))
                }
            }
            Ok((sftp, remote, size_bytes)) => {
                let report = crate::ssh::sftp::run_download(
                    &sftp,
                    &remote,
                    target.path(),
                    size_bytes,
                    progress.take().expect("progress channel"),
                    &transfer_id,
                    &handle,
                )
                .await;
                let _ = sftp.close().await;
                Ok(report)
            }
        };

        let (outcome, duration_ms, log_error) = match result {
            Ok(report) => {
                let outcome = match report.outcome {
                    DownloadOutcome::Completed => crate::types::audit::AuditOutcome::Transferred,
                    DownloadOutcome::Cancelled => crate::types::audit::AuditOutcome::Cancelled,
                    DownloadOutcome::Failed => crate::types::audit::AuditOutcome::Failed,
                };
                (outcome, Some(report.duration_ms), report.error)
            }
            Err((transfer_outcome, error)) => {
                let outcome = match transfer_outcome {
                    DownloadOutcome::Completed => crate::types::audit::AuditOutcome::Transferred,
                    DownloadOutcome::Cancelled => crate::types::audit::AuditOutcome::Cancelled,
                    DownloadOutcome::Failed => crate::types::audit::AuditOutcome::Failed,
                };
                (outcome, None, Some(error))
            }
        };

        record_transfer(
            &audit,
            &session_id,
            &host_id,
            &crate::ssh::sftp::describe_download(&info),
            outcome,
            crate::types::approval::CapabilityTag::ReadFile,
            None,
            duration_ms,
        );
        if let Some(error) = log_error {
            tracing::info!(
                %session_id,
                %transfer_id,
                code = ?error.code,
                "download did not complete"
            );
        }

        if let Ok(mut registry) = transfers.lock() {
            registry.finish(&session_id, &transfer_id);
        }
        drop(app);
    });
}

// --- AI (contract §6.4, delivered in P3) -----------------------------------

#[tauri::command]
#[specta::specta]
pub async fn ai_conversation_get(
    session_id: String,
    state: State<'_, AppState>,
) -> Result<ConversationView, CommandError> {
    ai_session(&state, &session_id)?;
    Ok(state.ai.view(&session_id))
}

/// Validates the one editable input before a run is reserved.
fn validate_ai_text(text: &str) -> Result<&str, CommandError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(CommandError::invalid_argument("消息不能为空。").with_field("text"));
    }
    if text.len() > crate::ai::MAX_USER_TEXT_BYTES {
        return Err(CommandError::invalid_argument("消息过长，请缩短后重试。").with_field("text"));
    }
    Ok(text)
}

#[tauri::command]
#[specta::specta]
pub async fn ai_send_message(
    session_id: String,
    text: String,
    on_event: Channel<AiEvent>,
    provider_id: Option<String>,
    model: Option<String>,
    state: State<'_, AppState>,
) -> Result<AiRunHandle, CommandError> {
    // Only a connected session may start a run: a disconnected one has no live
    // transport for the tools that land later, and the UI already disables input.
    let info = {
        let sessions = session_lock(&state)?;
        let session = sessions
            .get(&session_id)
            .ok_or_else(|| CommandError::not_found("该会话不存在，可能已关闭。"))?;
        if session.state != SessionState::Connected {
            return Err(CommandError::new(
                ErrorCode::NotConnected,
                "SSH 会话已断开，请先手动重连。",
            ));
        }
        session.info.clone()
    };

    let text = validate_ai_text(&text)?;
    // Per-session override (contract v2.0): `providerId` + `model` are a pair and
    // must come from the provider's saved model list. The selection affects this
    // run only and is never written back to settings. The pair is resolved before
    // the run slot is taken so a rejected choice does not reserve anything.
    let config = llm_request_config(&state, provider_id.as_deref(), model.as_deref())?;
    // The run's provider and model are pinned here, once: every model turn inside
    // the run — including the turns after a tool result — must use the same pair.
    let model = config.model;
    let run = state.ai.begin_run(&session_id, text)?;
    let handle = run.handle.clone();

    // Tools are always enabled for real runs. The runtime carries the only
    // execution path: approval service, live sessions and fail-closed audit.
    let sessions = Arc::clone(&state.sessions);
    let session_check = {
        let sessions = Arc::clone(&sessions);
        Arc::new(move |session_id: &str, host_id: &str| {
            sessions
                .lock()
                .ok()
                .and_then(|sessions| {
                    sessions.get(session_id).map(|session| {
                        session.state == SessionState::Connected && session.host_id == host_id
                    })
                })
                .unwrap_or(false)
        }) as crate::ai::SessionConnectedCheck
    };
    let tooling = crate::ai::ToolRuntime {
        approvals: Arc::clone(&state.approvals),
        session_connected: session_check,
        executor: Arc::new(crate::ai::SshCommandExecutor { sessions }),
        audit: state.audit_sink(),
        host_id: info.host_id.clone(),
    };

    tauri::async_runtime::spawn(crate::ai::run(crate::ai::RunInput {
        service: Arc::clone(&state.ai),
        session_id,
        host: info.host,
        port: info.port,
        username: info.username,
        handle: run.handle,
        cancel: run.cancel,
        context: run.context,
        request: crate::ai::provider::LlmRequest {
            provider: config.provider,
            base_url: config.base_url,
            model,
            api_key: config.api_key,
            messages: Vec::new(),
            tools: Vec::new(),
        },
        channel: on_event,
        tooling: Some(tooling),
    }));

    Ok(handle)
}

#[tauri::command]
#[specta::specta]
pub async fn ai_cancel_run(run_id: String, state: State<'_, AppState>) -> Result<(), CommandError> {
    // Cooperative: the run task stops at the next stream read or approval wait
    // and emits its own `runFinished(cancelled)`, so exactly one terminal event
    // is produced. The run loop is also the only caller of
    // `approvals.cancel_run`: resolving a proposal here would race the loop's
    // own cancellation path, losing its `approvalResolved` event and audit row.
    state.ai.cancel(&run_id)?;
    Ok(())
}

/// Looks up a session without requiring it to be connected.
fn ai_session(state: &State<'_, AppState>, session_id: &str) -> Result<SessionInfo, CommandError> {
    let sessions = session_lock(state)?;
    sessions
        .get(session_id)
        .map(|session| session.info.clone())
        .ok_or_else(|| CommandError::not_found("该会话不存在，可能已关闭。"))
}

/// Resolved, validated model configuration for one run or self-test.
#[derive(Debug)]
struct LlmRequestConfig {
    provider: crate::types::settings::LlmProviderKind,
    base_url: String,
    model: String,
    api_key: Option<zeroize::Zeroizing<String>>,
}

/// Final checks shared by runs and probes.
///
/// A stored endpoint is re-validated on every call, so an out-of-band database
/// edit cannot make the backend call a plain-HTTP remote host. An
/// OpenAI-compatible provider without a usable key fails closed here.
fn finish_request_config(
    target: crate::settings::ResolvedTarget,
    api_key: Option<zeroize::Zeroizing<String>>,
) -> Result<LlmRequestConfig, CommandError> {
    if crate::settings::validate_base_url(&target.base_url).is_err() {
        return Err(CommandError::new(
            ErrorCode::ProviderNotConfigured,
            "模型地址不符合要求，请前往设置修正。",
        ));
    }
    if target.kind == crate::types::settings::LlmProviderKind::OpenaiCompatible && api_key.is_none()
    {
        return Err(CommandError::new(
            ErrorCode::ProviderNotConfigured,
            "该模型提供方需要 API Key，请前往设置提交。",
        ));
    }
    Ok(LlmRequestConfig {
        provider: target.kind,
        base_url: target.base_url,
        model: target.model,
        api_key,
    })
}

/// Resolves the provider + model pair for one AI run (`contract.md` §6.4, v2.0).
///
/// Nothing is cached: a settings change takes effect on the next call. The pair
/// must already be saved, so a webview cannot hand the provider an arbitrary
/// model name.
fn llm_request_config(
    state: &State<'_, AppState>,
    provider_id: Option<&str>,
    model: Option<&str>,
) -> Result<LlmRequestConfig, CommandError> {
    let (target, api_key) = {
        let connection = database(state)?;
        let target = crate::settings::resolve_target(&connection, provider_id, model)
            .map_err(settings_error)?;
        let api_key = crate::settings::target_api_key(&target).map_err(settings_error)?;
        (target, api_key)
    };
    finish_request_config(target, api_key)
}

// --- Approval (contract §6.5, delivered in P2) -----------------------------

/// Applies a human decision to a stored proposal.
///
/// The proposal is re-read from the backend store; the webview cannot supply the
/// command, risk or host. The session must still be connected, and an approval
/// only wakes the run loop after the approval audit row has been written.
#[tauri::command]
#[specta::specta]
pub async fn approval_decide(
    proposal_id: String,
    decision: ApprovalDecision,
    state: State<'_, AppState>,
) -> Result<ApprovalResult, CommandError> {
    let proposal = state.approvals.proposal(&proposal_id).ok_or_else(|| {
        CommandError::new(
            ErrorCode::ApprovalNotFound,
            "该提议不存在或已失效，请刷新对话。",
        )
    })?;

    {
        let sessions = session_lock(&state)?;
        let session = sessions.get(&proposal.session_id).ok_or_else(|| {
            CommandError::new(
                ErrorCode::ApprovalNotFound,
                "该提议所属会话已关闭，请刷新对话。",
            )
        })?;
        if session.state != SessionState::Connected {
            return Err(CommandError::new(
                ErrorCode::ApprovalNotFound,
                "该提议所属会话已断开，请重新连接后再试。",
            ));
        }
    }

    let host = host_snapshot(&state, &proposal.host_id)?;
    let context = crate::approval::HostContext {
        label: host.label,
        host: host.host,
        port: host.port,
        username: host.username,
    };
    let result = match state
        .approvals
        .decide(&proposal_id, decision, &context)
        .await
    {
        Ok(result) => result,
        Err(error) => {
            // Expiry and policy re-checks can change the proposal status before
            // returning; mirror that into the conversation view so a reload
            // does not show a live card for a dead proposal.
            if let Some(snapshot) = state.approvals.proposal(&proposal_id) {
                state
                    .ai
                    .update_proposal(&snapshot.session_id, &proposal_id, |stored| {
                        stored.status = snapshot.status;
                        stored.approval = snapshot.approval.clone();
                    });
            }
            return Err(error);
        }
    };

    state
        .ai
        .update_proposal(&proposal.session_id, &proposal_id, |stored| {
            stored.status = match result.status {
                crate::types::approval::ApprovalResultStatus::Approved => {
                    crate::types::approval::ProposalStatus::Approved
                }
                crate::types::approval::ApprovalResultStatus::Denied => {
                    crate::types::approval::ProposalStatus::Denied
                }
                crate::types::approval::ApprovalResultStatus::Expired => {
                    crate::types::approval::ProposalStatus::Expired
                }
            };
            if let Some(snapshot) = state.approvals.proposal(&proposal_id) {
                stored.approval = snapshot.approval;
            }
        });

    let outcome = match result.status {
        crate::types::approval::ApprovalResultStatus::Approved => {
            crate::types::audit::AuditOutcome::Approved
        }
        crate::types::approval::ApprovalResultStatus::Denied => {
            crate::types::audit::AuditOutcome::Denied
        }
        crate::types::approval::ApprovalResultStatus::Expired => {
            crate::types::audit::AuditOutcome::Expired
        }
    };
    let entry = crate::audit::NewEntry {
        kind: crate::types::audit::AuditKind::Approval,
        actor: crate::types::audit::AuditActor::Human,
        session_id: Some(&proposal.session_id),
        host_id: Some(&proposal.host_id),
        conversation_id: Some(&proposal.conversation_id),
        proposal_id: Some(&proposal.proposal_id),
        command: Some(&proposal.command),
        risk_level: Some(proposal.risk.level),
        capabilities: proposal.risk.capabilities.clone(),
        decision: result.decision,
        effective_scope: Some(result.effective_scope),
        confirmed_by: result.confirmed_by,
        exit_code: None,
        duration_ms: None,
        outcome,
    };

    // A repeated identical decision returns the stored result; only the first
    // caller appends the approval row.
    if state.approvals.claim_audit(&proposal_id) {
        if result.status == crate::types::approval::ApprovalResultStatus::Approved {
            // Fail closed: without the approval row there is no execution.
            if let Err(error) = state.audit_sink().required(entry) {
                state.approvals.block_after_audit_failure(&proposal_id);
                return Err(error);
            }
        } else {
            // A denial never executes; an audit failure must not turn it into a
            // confusing success, so it is logged and the denial is still returned.
            state.audit_sink().best_effort(entry);
        }
    }
    // Release the run loop only after the audit row has been handled. For a
    // denial this is a no-op when the waiter was already taken.
    state.approvals.commit(&proposal_id);

    Ok(result)
}

// --- Audit (contract §6.6, delivered in P2) --------------------------------

#[tauri::command]
#[specta::specta]
pub async fn audit_list(
    query: AuditQuery,
    state: State<'_, AppState>,
) -> Result<AuditPage, CommandError> {
    let connection = database(&state)?;
    crate::audit::store::list(&connection, &query).map_err(audit_error)
}

#[tauri::command]
#[specta::specta]
pub async fn audit_get(
    entry_id: String,
    state: State<'_, AppState>,
) -> Result<AuditEntry, CommandError> {
    let connection = database(&state)?;
    crate::audit::store::get(&connection, &entry_id)
        .map_err(audit_error)?
        .ok_or_else(|| CommandError::not_found("该审计记录不存在。"))
}

#[tauri::command]
#[specta::specta]
pub async fn audit_verify(state: State<'_, AppState>) -> Result<AuditVerification, CommandError> {
    let connection = database(&state)?;
    crate::audit::store::verify(&connection, state.audit_keys.as_deref(), &state.audit_dir)
        .map_err(audit_error)
}

// --- Settings (contract §6.6; delivered with the settings slice) ------------

/// Builds the IPC settings snapshot from the database, the keychain state and
/// the audit key status.
///
/// A keychain read failure is reported instead of guessing `false`: claiming a
/// key is absent while one is stored would send the user into a re-entry loop.
fn settings_snapshot(state: &State<'_, AppState>) -> Result<AppSettings, CommandError> {
    let audit_status = if state.audit_keys.is_some() {
        crate::types::settings::AuditKeyStatus::Available
    } else {
        crate::types::settings::AuditKeyStatus::Unavailable
    };
    let connection = database(state)?;
    crate::settings::snapshot(&connection, audit_status, |account| {
        crate::credentials::llm_api_key_configured(account).map_err(|_| ())
    })
    .map_err(settings_error)
}

fn settings_error(error: crate::settings::SettingsError) -> CommandError {
    use crate::settings::SettingsError;
    match error {
        SettingsError::Invalid(field) => {
            CommandError::new(ErrorCode::InvalidArgument, field.message).with_field(field.field)
        }
        SettingsError::NotFound => CommandError::not_found("该供应商不存在，可能已被删除。"),
        SettingsError::NotConfigured(message) => {
            CommandError::new(ErrorCode::ProviderNotConfigured, message)
        }
        SettingsError::Keychain => CommandError::new(
            ErrorCode::CredentialStoreUnavailable,
            "系统钥匙串不可用，无法读取或保存 API Key。",
        ),
        SettingsError::Storage(error) => match error {
            StorageError::InvalidField(field) => {
                CommandError::invalid_argument("供应商配置不符合要求，请检查标出的字段。")
                    .with_field(field)
            }
            StorageError::Conflict(field) => {
                CommandError::new(ErrorCode::Conflict, "已存在同名供应商，请换一个名称。")
                    .with_field(field)
            }
            StorageError::UnsupportedSchema(_) => {
                CommandError::internal("本地数据版本高于当前程序支持的版本，请更新 Signet 后重试。")
            }
            StorageError::Sqlite(_) => CommandError::internal("读取模型设置时出错。"),
        },
    }
}

#[tauri::command]
#[specta::specta]
pub async fn settings_get(state: State<'_, AppState>) -> Result<AppSettings, CommandError> {
    settings_snapshot(&state)
}

#[tauri::command]
#[specta::specta]
pub async fn settings_create_provider(
    input: LlmProviderInput,
    state: State<'_, AppState>,
) -> Result<AppSettings, CommandError> {
    {
        let connection = database(&state)?;
        crate::settings::create_provider(&connection, &input).map_err(settings_error)?;
    }
    settings_snapshot(&state)
}

#[tauri::command]
#[specta::specta]
pub async fn settings_update_provider(
    provider_id: String,
    input: LlmProviderInput,
    state: State<'_, AppState>,
) -> Result<AppSettings, CommandError> {
    {
        let connection = database(&state)?;
        crate::settings::update_provider(&connection, &provider_id, &input)
            .map_err(settings_error)?;
    }
    settings_snapshot(&state)
}

#[tauri::command]
#[specta::specta]
pub async fn settings_delete_provider(
    provider_id: String,
    state: State<'_, AppState>,
) -> Result<AppSettings, CommandError> {
    {
        let connection = database(&state)?;
        crate::settings::delete_provider(&connection, &provider_id).map_err(settings_error)?;
    }
    settings_snapshot(&state)
}

#[tauri::command]
#[specta::specta]
pub async fn settings_set_provider_api_key(
    provider_id: String,
    api_key: String,
    state: State<'_, AppState>,
) -> Result<AppSettings, CommandError> {
    // The key goes straight into the keychain and is never logged, echoed,
    // returned or kept in application state.
    {
        let connection = database(&state)?;
        crate::settings::set_provider_api_key(&connection, &provider_id, &api_key)
            .map_err(settings_error)?;
    }
    settings_snapshot(&state)
}

#[tauri::command]
#[specta::specta]
pub async fn settings_clear_provider_api_key(
    provider_id: String,
    state: State<'_, AppState>,
) -> Result<AppSettings, CommandError> {
    // Idempotent: clearing an absent key succeeds.
    {
        let connection = database(&state)?;
        crate::settings::clear_provider_api_key(&connection, &provider_id)
            .map_err(settings_error)?;
    }
    settings_snapshot(&state)
}

#[tauri::command]
#[specta::specta]
pub async fn settings_update_provider_models(
    provider_id: String,
    models: Vec<String>,
    state: State<'_, AppState>,
) -> Result<AppSettings, CommandError> {
    {
        let connection = database(&state)?;
        crate::settings::update_provider_models(&connection, &provider_id, &models)
            .map_err(settings_error)?;
    }
    settings_snapshot(&state)
}

#[tauri::command]
#[specta::specta]
pub async fn settings_update_llm(
    input: LlmDefaultInput,
    state: State<'_, AppState>,
) -> Result<AppSettings, CommandError> {
    {
        let connection = database(&state)?;
        crate::settings::update_default(&connection, &input).map_err(settings_error)?;
    }
    settings_snapshot(&state)
}

/// Total budget for one self-test request (`contract.md` §6.6).
const LLM_TEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Model connectivity self-test (`contract.md` §6.6, v2.2).
///
/// Uses the **saved** provider so a test can never run against form values the
/// user has not committed. An explicit `model` only has to be a well-formed name:
/// probing a discovered model before importing it is the point of the command.
/// Without it the saved default (or a single saved model) is used. One minimal
/// request goes through the same provider client as a real run; nothing is
/// persisted, no conversation or audit row is created, and the preview is
/// redacted and capped in `ai::provider::probe`.
#[tauri::command]
#[specta::specta]
pub async fn settings_test_llm(
    provider_id: String,
    model: Option<String>,
    state: State<'_, AppState>,
) -> Result<LlmTestResult, CommandError> {
    let (target, api_key) = {
        let connection = database(&state)?;
        let target =
            crate::settings::resolve_probe_target(&connection, &provider_id, model.as_deref())
                .map_err(settings_error)?;
        let api_key = crate::settings::target_api_key(&target).map_err(settings_error)?;
        (target, api_key)
    };
    let config = finish_request_config(target, api_key)?;
    let probe = crate::ai::provider::probe(
        config.provider,
        &config.base_url,
        &config.model,
        config.api_key,
    );
    match tokio::time::timeout(LLM_TEST_TIMEOUT, probe).await {
        Ok(Ok(result)) => Ok(result),
        Ok(Err(error)) => Err(crate::ai::provider_error(error)),
        Err(_) => Err(CommandError::new(
            ErrorCode::Timeout,
            "模型自检超时，请检查模型地址、网络或模型是否已加载。",
        )),
    }
}

/// Total budget for one model-list query (`contract.md` §6.6, v2.0).
const LLM_MODEL_LIST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

/// Lists the models one provider advertises (`contract.md` §6.6, v2.0).
///
/// Read-only discovery: no conversation, no tools, no settings write, no audit
/// row. The result is **not** imported automatically: the settings page shows it
/// and the user saves the models they want. A failure is reported as
/// `source: "unavailable"` with an empty list; it must never claim "no models
/// exist".
#[tauri::command]
#[specta::specta]
pub async fn settings_list_models(
    provider_id: String,
    state: State<'_, AppState>,
) -> Result<LlmModelCatalog, CommandError> {
    // Discovery must work before any model is saved: that is what the list is
    // for. Only the endpoint is resolved here.
    let config = {
        let connection = database(&state)?;
        let target = crate::settings::provider_endpoint(&connection, &provider_id)
            .map_err(settings_error)?;
        let api_key = crate::settings::target_api_key(&target).map_err(settings_error)?;
        finish_request_config(target, api_key)?
    };
    let query = crate::ai::provider::list_models(config.provider, &config.base_url, config.api_key);
    match tokio::time::timeout(LLM_MODEL_LIST_TIMEOUT, query).await {
        Ok(Ok(Some(models))) => Ok(crate::settings::model_catalog(models, true)),
        // The endpoint answered but the payload was not a model list, a provider
        // error occurred, or the call timed out: all mean "cannot enumerate".
        Ok(_) => Ok(crate::settings::model_catalog(Vec::<String>::new(), false)),
        Err(_) => Ok(crate::settings::model_catalog(Vec::<String>::new(), false)),
    }
}

/// Checks GitHub Releases for a newer Signet build (`contract.md` §6.9, v2.3).
///
/// Read-only and fixed-target: queries `leiming2333/Signet` without
/// credentials, returns metadata only, writes no settings or audit record, and
/// never downloads or installs anything. A network failure is reported as an
/// error instead of pretending the build is up to date.
#[tauri::command]
#[specta::specta]
pub async fn app_check_update() -> Result<AppUpdateInfo, CommandError> {
    crate::update::check(env!("CARGO_PKG_VERSION"))
        .await
        .map_err(|error| match error {
            crate::update::UpdateError::Timeout => {
                CommandError::new(ErrorCode::Timeout, "检查更新超时，请检查网络连接后重试。")
            }
            crate::update::UpdateError::Unavailable => CommandError::new(
                ErrorCode::Unavailable,
                "无法获取 GitHub 上的最新发布信息，请稍后重试。",
            ),
        })
}

/// Opens the fixed Signet releases page in the system browser (`contract.md`
/// §6.9, v2.3). The webview cannot pass a URL.
#[tauri::command]
#[specta::specta]
pub async fn app_open_release_page() -> Result<(), CommandError> {
    crate::update::open_release_page().map_err(|_| {
        CommandError::new(
            ErrorCode::Unavailable,
            "无法打开系统浏览器，请手动访问 GitHub 发布页。",
        )
    })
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
    fn command_surface_matches_contract_v2_3() {
        // 46 commands, `contract.md` §6.1 (v2.3 adds the two fixed-target
        // update commands; v2.1 added the read-only SSH config import preview;
        // v2.0 replaced the two single-provider API-key commands with six
        // provider-scoped settings commands).
        assert_eq!(ALL_COMMANDS.len(), 46);

        let expected = [
            "hosts_list",
            "hosts_get",
            "hosts_create",
            "hosts_update",
            "hosts_delete",
            "hosts_credentials_set",
            "hosts_credentials_status",
            "hosts_credentials_clear",
            "hosts_pick_key_file",
            "hosts_import_ssh_config",
            "transfer_pick_local_file",
            "upload_start",
            "upload_cancel",
            "remote_list_dir",
            "transfer_pick_save_path",
            "download_start",
            "download_cancel",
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
            "settings_create_provider",
            "settings_update_provider",
            "settings_delete_provider",
            "settings_set_provider_api_key",
            "settings_clear_provider_api_key",
            "settings_update_provider_models",
            "settings_update_llm",
            "settings_test_llm",
            "settings_list_models",
            "app_check_update",
            "app_open_release_page",
        ];
        assert_eq!(ALL_COMMANDS, expected);
    }

    // Approval command wiring needs a Tauri `State` (database, sessions, host
    // row), which a unit test cannot construct. The state machine itself is
    // covered in `approval::tests`; the command path is exercised by the
    // desktop smoke run.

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
        let credentials = CredentialStore::memory_only();
        let row = host_store::create(&connection, &sample_input("demo", "demo.example")).unwrap();
        let detail = host_detail(row, &credentials, None);

        assert_eq!(detail.connection.state, ConnectionState::Idle);
        assert_eq!(detail.connection.session_id, None);
        // A brand new host has no credential: the UI must prompt, not assume.
        assert!(!detail.credential.configured);
        assert!(!detail.credential.persisted);
    }

    #[test]
    fn a_live_session_is_reported_as_connected() {
        let connection = open_in_memory().unwrap();
        let credentials = CredentialStore::memory_only();
        let row = host_store::create(&connection, &sample_input("demo", "demo.example")).unwrap();
        let detail = host_detail(row, &credentials, Some("session-1".to_string()));

        // The list must not claim a host is connected without a session; the
        // inverse — hiding a live session — is just as wrong.
        assert_eq!(detail.connection.state, ConnectionState::Connected);
        assert_eq!(detail.connection.session_id.as_deref(), Some("session-1"));
    }

    #[test]
    fn changing_auth_kind_clears_the_stored_credential() {
        let connection = open_in_memory().unwrap();
        let mut credentials = CredentialStore::memory_only();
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
        let credentials = CredentialStore::memory_only();
        let mut input = sample_input("demo", "demo.example");
        input.auth_kind = AuthKind::PrivateKey;
        input.key_path = Some("~/.ssh/id_ed25519".to_string());

        let row = host_store::create(&connection, &input).unwrap();
        let detail = host_detail(row, &credentials, None);
        assert_eq!(detail.key_path.as_deref(), Some("~/.ssh/id_ed25519"));

        // The list view drops the path and the creation time.
        let summary = host_summary(detail);
        let json = serde_json::to_string(&summary).unwrap();
        assert!(!json.contains("keyPath"));
        assert!(!json.contains("createdAt"));
        assert!(!json.contains(".ssh"));
    }

    #[test]
    fn a_picked_path_is_returned_and_a_real_cancel_is_not_an_error() {
        use std::path::PathBuf;
        use std::time::Duration;

        let picked = classify_pick_result(
            Some(PathBuf::from("C:/keys/id_ed25519")),
            Duration::from_secs(3),
            DialogMode::Open,
        )
        .expect("pick");
        assert_eq!(picked, Some(PathBuf::from("C:/keys/id_ed25519")));

        // A dialog the user genuinely dismissed must not look like a failure.
        assert_eq!(
            classify_pick_result(None, Duration::from_secs(2), DialogMode::Open).expect("cancel"),
            None
        );
    }

    #[test]
    fn a_dialog_that_never_opened_is_reported_instead_of_silently_cancelled() {
        use std::time::Duration;

        // rfd folds every failure into `None`, so an immediate `None` is the only
        // signal that the picker broke. Reporting `unavailable` is what stops the
        // UI from looking like the button did nothing.
        let error = classify_pick_result(None, Duration::from_millis(3), DialogMode::Open)
            .expect_err("immediate close must be an error");
        assert_eq!(error.code, ErrorCode::Unavailable);
        assert!(error.message.contains("文件选择框"));

        // A save dialog has no manual-path fallback, so it must not suggest one.
        let error = classify_pick_result(None, Duration::from_millis(3), DialogMode::Save)
            .expect_err("immediate close must be an error");
        assert_eq!(error.code, ErrorCode::Unavailable);
        assert!(error.message.contains("保存位置选择框"));
        assert!(!error.message.contains("手动填写"));

        // The open dialog keeps a fallback path available when it is broken,
        // because the key-path field can still be typed into by hand.
        let error = classify_pick_result(None, Duration::from_millis(3), DialogMode::Open)
            .expect_err("immediate close must be an error");
        assert!(error.message.contains("手动填写路径"));
    }

    #[test]
    fn settings_errors_map_to_contract_codes_without_leaking_sql() {
        use crate::settings::SettingsError;

        let invalid = settings_error(SettingsError::Invalid(crate::settings::FieldError {
            field: "label",
            message: "请填写供应商名称。",
        }));
        assert_eq!(invalid.code, ErrorCode::InvalidArgument);
        assert_eq!(
            invalid.details.unwrap().get("field"),
            Some(&crate::error::DetailValue::Text("label".to_string()))
        );

        let missing = settings_error(SettingsError::NotFound);
        assert_eq!(missing.code, ErrorCode::NotFound);

        let unconfigured = settings_error(SettingsError::NotConfigured("尚未配置供应商。"));
        assert_eq!(unconfigured.code, ErrorCode::ProviderNotConfigured);

        let keychain = settings_error(SettingsError::Keychain);
        assert_eq!(keychain.code, ErrorCode::CredentialStoreUnavailable);

        let conflict = settings_error(SettingsError::Storage(StorageError::Conflict("label")));
        assert_eq!(conflict.code, ErrorCode::Conflict);

        let internal = settings_error(SettingsError::Storage(StorageError::Sqlite(
            "no such table: llm_providers at D:\\secret\\path".to_string(),
        )));
        assert_eq!(internal.code, ErrorCode::Internal);
        assert!(!internal.message.contains("llm_providers"));
        assert!(!internal.message.contains("secret"));
        assert!(!internal.message.contains("D:"));
    }

    fn target(kind: crate::types::settings::LlmProviderKind) -> crate::settings::ResolvedTarget {
        crate::settings::ResolvedTarget {
            provider_id: "p".to_string(),
            kind,
            base_url: "https://api.example.test/v1".to_string(),
            model: "m".to_string(),
            key_account: "account".to_string(),
            endpoint_matches: true,
        }
    }

    #[test]
    fn an_openai_provider_without_a_key_fails_closed() {
        use crate::types::settings::LlmProviderKind;

        let error = finish_request_config(target(LlmProviderKind::OpenaiCompatible), None)
            .expect_err("missing key");
        assert_eq!(error.code, ErrorCode::ProviderNotConfigured);

        let config = finish_request_config(
            target(LlmProviderKind::OpenaiCompatible),
            Some(zeroize::Zeroizing::new("secret".to_string())),
        )
        .expect("key");
        assert_eq!(config.model, "m");

        // Ollama is local and may run without a key.
        finish_request_config(target(LlmProviderKind::Ollama), None).expect("ollama");
    }

    #[test]
    fn an_unusable_stored_endpoint_fails_closed() {
        use crate::types::settings::LlmProviderKind;

        let mut invalid = target(LlmProviderKind::Ollama);
        invalid.base_url = "http://remote.example.test".to_string();
        let error = finish_request_config(invalid, None).expect_err("plain http");
        assert_eq!(error.code, ErrorCode::ProviderNotConfigured);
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
        let mut credentials = CredentialStore::memory_only();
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
        let credentials = CredentialStore::memory_only();
        // Mirrors `hosts_get`: missing row becomes `notFound`, never a panic.
        let row = host_store::get(&connection, "missing").unwrap();
        assert!(row.is_none());
        let _ = &credentials;
    }
}
