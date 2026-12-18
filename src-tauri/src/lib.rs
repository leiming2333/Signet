//! Signet backend entry point.
//!
//! Trust boundary: this process is the only trusted execution layer. The webview
//! is untrusted and may call any registered command with arbitrary arguments, so
//! every command validates its own inputs and re-derives every security decision
//! (policy, approval, command hash) on this side.
//!
//! Contract: `contract.md` v1.1 is authoritative for command names, argument
//! names, event names and error codes. `src/bindings.ts` is generated from this
//! crate by tauri-specta and must never be edited by hand.

/// Bundle identifier of this build. Drives the app-data directory, the startup
/// log location and (through [`crate::audit::keys::KEYRING_SERVICE`]) the
/// keychain service name.
pub const IDENTIFIER: &str = "com.signet.app";
/// Bundle identifier of the pre-rename build. Read-only: the startup migration
/// copies data and keychain entries out of it and never writes back.
pub const LEGACY_IDENTIFIER: &str = "com.sshai.app";

mod ai;
mod approval;
mod audit;
mod commands;
mod credentials;
mod error;
mod migration;
mod policy;
mod settings;
mod ssh;
mod ssh_config;
mod storage;
mod types;
mod update;

use std::sync::{Arc, Mutex};

use rusqlite::Connection;
use tauri::Manager;
use tauri_specta::{collect_commands, collect_events, Builder};
use tracing_subscriber::EnvFilter;

use crate::credentials::CredentialStore;
use crate::ssh::SessionRegistry;
use crate::types::audit::AuditAppendedEvent;
use crate::types::sessions::SessionStatusEvent;
use crate::types::terminal::TerminalClosedEvent;

/// Process-wide state owned by the trusted backend.
///
/// `database` is the single SQLite handle for host metadata (and, from P1c,
/// known host keys). It is guarded by a `Mutex` because rusqlite connections are
/// not `Sync`; the lock is only held for the duration of one statement batch.
///
/// `credentials` holds one-shot secrets in memory only. It is a separate lock so
/// a slow host query cannot block a credential clear.
pub struct AppState {
    /// Handle used to emit contract events (for example `terminal-closed`) from
    /// background tasks that do not receive a Tauri `Command` context.
    pub app: tauri::AppHandle,
    /// Shared with AI run tasks so they can write fail-closed audit rows and
    /// re-check the live session before executing an approved proposal.
    pub database: Arc<Mutex<Connection>>,
    pub credentials: Mutex<CredentialStore>,
    /// Live SSH sessions, pending host-key challenges and PTY attachments.
    pub sessions: Arc<Mutex<SessionRegistry>>,
    /// Native-picked local files awaiting an upload token redemption. Paths stay
    /// in this map and never reach the webview (contract §6.7).
    pub local_files: Mutex<ssh::sftp::LocalFiles>,
    /// Native save-dialog targets awaiting a download token redemption. Paths
    /// stay here and never reach the webview (contract §6.8).
    pub save_targets: Mutex<ssh::sftp::LocalSaveTargets>,
    /// In-flight file transfers (upload or download), one per session.
    pub transfers: Arc<Mutex<ssh::sftp::TransferRegistry>>,
    /// In-memory AI conversations, one per session. Shared with background run
    /// tasks, which outlive the command that started them.
    pub ai: Arc<ai::AiService>,
    /// Proposals, native confirmation and conversation-scope grants.
    pub approvals: Arc<approval::ApprovalService>,
    /// Derived audit keys. `None` when the OS keychain is unusable; audit writes
    /// are then disabled instead of fabricating an ephemeral key.
    pub audit_keys: Option<Arc<audit::AuditKeys>>,
    /// Directory holding the `audit.head` anchor file.
    pub audit_dir: std::path::PathBuf,
}

impl AppState {
    /// Opens the application database under the OS app-data directory.
    ///
    /// A failure here is reported by the caller. Host commands must fail closed
    /// when no database exists; nothing may fabricate an empty host list.
    ///
    /// The rename migration runs before the database is opened: it must land the
    /// legacy `sshai.db` (and its audit anchor) before `open_database` creates an
    /// empty one, otherwise a renamed build would silently present a blank host
    /// list next to perfectly good data.
    fn open(app: &tauri::AppHandle) -> Result<Self, String> {
        let directory = app
            .path()
            .app_data_dir()
            .map_err(|error| format!("cannot resolve app data directory: {error}"))?;
        std::fs::create_dir_all(&directory)
            .map_err(|error| format!("cannot create app data directory: {error}"))?;

        match migration::migrate_all(LEGACY_IDENTIFIER, IDENTIFIER) {
            Ok(report) => {
                tracing::info!(%report, "legacy data migration");
                // The old build stays runnable because nothing is deleted, so say
                // what is safe to clear instead of clearing it.
                let leftovers = migration::legacy_leftovers(LEGACY_IDENTIFIER);
                if let Some(directory) = leftovers.directory {
                    tracing::info!(
                        path = %directory.display(),
                        keychain_entries = leftovers.keychain_accounts.len(),
                        "legacy data retained; safe to delete by hand once verified"
                    );
                }
            }
            Err(error) => {
                // Startup aborts on purpose: opening a fresh database next to a
                // readable legacy one would look exactly like data loss. The
                // message names the recovery path, because the user's only other
                // signal is a window that never appears.
                return Err(format!(
                    "cannot migrate legacy data from {LEGACY_IDENTIFIER}: {error}\n\
                     数据仍完整保留在旧目录中。请确认该目录可读（或暂时移走旧数据库后重试）；\
                     启动日志位于 {log_hint}",
                    log_hint = startup_log_path(IDENTIFIER)
                        .map(|path| path.display().to_string())
                        .unwrap_or_else(|| "系统数据目录".to_string()),
                ));
            }
        }

        let path = directory.join(migration::DATABASE_FILE);
        let connection = storage::open_database(&path)
            .map_err(|error| format!("cannot open application database: {error}"))?;

        // The audit master key lives in the OS keychain. Without it the app keeps
        // working for manual terminals, but nothing may claim audit integrity.
        let audit_keys = match audit::keys::load(&audit::KeyringKeyProvider) {
            Ok(keys) => {
                if let Err(error) = audit::store::reconcile_head(&connection, &keys, &directory) {
                    tracing::warn!(?error, "could not reconcile the audit head anchor");
                }
                Some(keys)
            }
            Err(error) => {
                tracing::warn!(%error, "audit master key unavailable; audit writes are disabled");
                None
            }
        };

        Ok(Self {
            app: app.clone(),
            database: Arc::new(Mutex::new(connection)),
            credentials: Mutex::new(CredentialStore::new()),
            sessions: Arc::new(Mutex::new(SessionRegistry::new())),
            local_files: Mutex::new(ssh::sftp::LocalFiles::new()),
            save_targets: Mutex::new(ssh::sftp::LocalSaveTargets::new()),
            transfers: Arc::new(Mutex::new(ssh::sftp::TransferRegistry::new())),
            ai: Arc::new(ai::AiService::new()),
            approvals: Arc::new(approval::ApprovalService::new(Arc::new(
                approval::native::RfdConfirmer,
            ))),
            audit_keys: audit_keys.map(Arc::new),
            audit_dir: directory,
        })
    }
}

/// Single source of truth for the IPC surface.
///
/// Every command registered here must also exist in `contract.md` §6.1. The
/// commands that are not delivered yet return `unavailable` (fail closed); they
/// must never fake a success, an approval or an audit record.
fn specta_builder() -> Builder<tauri::Wry> {
    debug_assert_eq!(
        commands::ALL_COMMANDS.len(),
        46,
        "IPC surface drifted from contract.md §6.1"
    );

    Builder::<tauri::Wry>::new()
        .commands(collect_commands![
            commands::hosts_list,
            commands::hosts_get,
            commands::hosts_create,
            commands::hosts_update,
            commands::hosts_delete,
            commands::hosts_credentials_set,
            commands::hosts_credentials_status,
            commands::hosts_credentials_clear,
            commands::hosts_pick_key_file,
            commands::hosts_import_ssh_config,
            commands::transfer_pick_local_file,
            commands::upload_start,
            commands::upload_cancel,
            commands::remote_list_dir,
            commands::transfer_pick_save_path,
            commands::download_start,
            commands::download_cancel,
            commands::sessions_list,
            commands::session_connect,
            commands::session_resolve_host_key,
            commands::session_reconnect,
            commands::session_close,
            commands::terminal_attach,
            commands::terminal_write,
            commands::terminal_resize,
            commands::terminal_ack,
            commands::terminal_detach,
            commands::ai_conversation_get,
            commands::ai_send_message,
            commands::ai_cancel_run,
            commands::approval_decide,
            commands::audit_list,
            commands::audit_get,
            commands::audit_verify,
            commands::settings_get,
            commands::settings_create_provider,
            commands::settings_update_provider,
            commands::settings_delete_provider,
            commands::settings_set_provider_api_key,
            commands::settings_clear_provider_api_key,
            commands::settings_update_provider_models,
            commands::settings_update_llm,
            commands::settings_test_llm,
            commands::settings_list_models,
            commands::app_check_update,
            commands::app_open_release_page,
        ])
        .events(collect_events![
            SessionStatusEvent,
            TerminalClosedEvent,
            AuditAppendedEvent,
        ])
        // `terminal_ack` sends a cumulative byte counter as `u64`. JS numbers are
        // exact below 2^53, and the counter is bounded by the 1 MiB flow window,
        // so a `bigint` binding would only make the frontend harder to use.
        .dangerously_cast_bigints_to_number()
        // Export one type per shape instead of `_Serialize` / `_Deserialize`
        // pairs. The frontend imports these names directly, and the two phases
        // produce identical shapes for every contract type.
        .disable_serde_phases()
        // Rejections become `Promise` rejections carrying `CommandError`, which
        // is what `src/lib/runtime/real.ts` and `src/lib/errors.ts` expect.
        .error_handling(tauri_specta::ErrorHandlingMode::Throw)
}

/// Regenerates `src/bindings.ts` from the Rust types.
///
/// This is the only sanctioned way to update the generated TypeScript contract.
/// It is called from debug builds on startup and from
/// `cargo run --bin export_bindings --features export-bindings`, so the contract can be refreshed without
/// launching the desktop window.
pub fn export_bindings() -> Result<(), String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/bindings.ts");
    specta_builder()
        .export(specta_typescript::Typescript::default(), &path)
        .map_err(|error| format!("failed to export TypeScript bindings: {error:?}"))
}

/// Resolves the startup log next to the database without an `AppHandle`, so a
/// failure before the Tauri runtime exists still has somewhere to go.
fn startup_log_path(identifier: &str) -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    // `LOCALAPPDATA` is set for a normal interactive session, but not in every
    // launcher, service or stripped-down test environment. Logging must not go
    // silently nowhere in exactly the case it exists to capture, so fall back to
    // the documented default under the profile directory.
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|value| !value.is_empty())
                .map(|profile| {
                    std::path::PathBuf::from(profile)
                        .join("AppData")
                        .join("Local")
                })
        });
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .map(|home| home.join("Library").join("Application Support"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| std::path::PathBuf::from(home).join(".local/share"))
        });
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    let base: Option<std::path::PathBuf> = None;
    base.map(|base| base.join(identifier).join("startup.log"))
}

/// Best-effort append to the startup log. Logging must never abort startup or
/// leak into the error path, so every failure is swallowed.
fn append_startup_log(path: &std::path::Path, line: &str) {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    else {
        return;
    };
    let _ = writeln!(file, "{} {line}", storage::now_rfc3339_millis());
}

/// Mirrors panics into the startup log and chains to the default hook.
///
/// A windows-subsystem binary loses stderr once detached from the console, so a
/// setup panic (for example a locked WebView2 user-data folder) is otherwise
/// invisible. Panic payloads in this codebase carry no key material; secrets
/// are zeroized and never formatted into panics.
fn install_startup_panic_hook(log_path: Option<std::path::PathBuf>) {
    let Some(log_path) = log_path else {
        return;
    };
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        append_startup_log(&log_path, &format!("panic: {info}"));
        default_hook(info);
    }));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("signet_lib=info,russh=warn")),
        )
        .try_init();

    // Dev builds regenerate the TypeScript bindings on startup. A release build
    // never writes to the source tree.
    #[cfg(debug_assertions)]
    export_bindings().expect("failed to export TypeScript bindings");

    tracing::info!("signet backend starting");

    let builder = specta_builder();
    let context = tauri::generate_context!();
    let log_path = startup_log_path(context.config().identifier.as_str());
    install_startup_panic_hook(log_path.clone());

    let result = tauri::Builder::default()
        .invoke_handler(builder.invoke_handler())
        .setup(move |app| {
            builder.mount_events(app);

            // Open the database before the window is usable. Failing here aborts
            // startup rather than letting host commands run without storage.
            let state = AppState::open(app.handle())
                .map_err(|error| -> Box<dyn std::error::Error> { error.into() })?;
            app.manage(state);

            Ok(())
        })
        .run(context);

    if let Err(error) = result {
        if let Some(path) = &log_path {
            append_startup_log(path, &format!("tauri runtime error: {error}"));
        }
        panic!("error while running Signet: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regenerates `src/bindings.ts` from the Rust types.
    ///
    /// Run with `cargo test --lib export_bindings` once the Windows test harness
    /// issue is resolved; `cargo run --bin export_bindings --features export-bindings` is the current path.
    /// The file header is written by the exporter; never edit the generated file.
    #[test]
    fn export_bindings_is_wired() {
        // Does not write the file: only asserts the builder is constructible.
        let builder = specta_builder();
        drop(builder);
    }

    #[test]
    fn startup_log_path_uses_the_os_data_dir() {
        let path = startup_log_path(IDENTIFIER).expect("path");
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("startup.log")
        );
        assert!(path.to_string_lossy().contains(IDENTIFIER));
    }

    #[test]
    fn append_startup_log_creates_and_appends() {
        let directory =
            std::env::temp_dir().join(format!("signet-startup-log-{}", uuid::Uuid::new_v4()));
        let path = directory.join("startup.log");
        append_startup_log(&path, "first");
        append_startup_log(&path, "second");
        let content = std::fs::read_to_string(&path).expect("read");
        assert!(content.contains("first"));
        assert!(content.contains("second"));
        assert_eq!(content.lines().count(), 2);
        std::fs::remove_dir_all(&directory).ok();
    }
}
