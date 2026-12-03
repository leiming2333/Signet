//! SSHAI backend entry point.
//!
//! Trust boundary: this process is the only trusted execution layer. The webview
//! is untrusted and may call any registered command with arbitrary arguments, so
//! every command validates its own inputs and re-derives every security decision
//! (policy, approval, command hash) on this side.
//!
//! Contract: `contract.md` v1.1 is authoritative for command names, argument
//! names, event names and error codes. `src/bindings.ts` is generated from this
//! crate by tauri-specta and must never be edited by hand.

mod ai;
mod approval;
mod audit;
mod commands;
mod credentials;
mod error;
mod policy;
mod settings;
mod ssh;
mod storage;
mod types;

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
    fn open(app: &tauri::AppHandle) -> Result<Self, String> {
        let directory = app
            .path()
            .app_data_dir()
            .map_err(|error| format!("cannot resolve app data directory: {error}"))?;
        std::fs::create_dir_all(&directory)
            .map_err(|error| format!("cannot create app data directory: {error}"))?;

        let path = directory.join("sshai.db");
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
        30,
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
            commands::settings_update_llm,
            commands::settings_set_api_key,
            commands::settings_clear_api_key,
            commands::settings_test_llm,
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
/// `cargo run --bin export_bindings`, so the contract can be refreshed without
/// launching the desktop window.
pub fn export_bindings() -> Result<(), String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/bindings.ts");
    specta_builder()
        .export(specta_typescript::Typescript::default(), &path)
        .map_err(|error| format!("failed to export TypeScript bindings: {error:?}"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("sshai_lib=info,russh=warn")),
        )
        .try_init();

    // Dev builds regenerate the TypeScript bindings on startup. A release build
    // never writes to the source tree.
    #[cfg(debug_assertions)]
    export_bindings().expect("failed to export TypeScript bindings");

    tracing::info!("sshai backend starting");

    let builder = specta_builder();

    tauri::Builder::default()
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
        .run(tauri::generate_context!())
        .expect("error while running SSHAI");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regenerates `src/bindings.ts` from the Rust types.
    ///
    /// Run with `cargo test --lib export_bindings` once the Windows test harness
    /// issue is resolved; `cargo run --bin export_bindings` is the current path.
    /// The file header is written by the exporter; never edit the generated file.
    #[test]
    fn export_bindings_is_wired() {
        // Does not write the file: only asserts the builder is constructible.
        let builder = specta_builder();
        drop(builder);
    }
}
