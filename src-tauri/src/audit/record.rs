//! Shared audit write path for command handlers and background session tasks.
//!
//! Audit failures never take down a manual SSH session (§10.3): the terminal
//! stays usable, the failure is logged, and no event is emitted. This module
//! takes `&AppState` (not a Tauri `State`) so session watchers can record
//! disconnects without a command context.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rusqlite::Connection;
use tauri_specta::Event;

use crate::audit::{store, AuditKeys, NewEntry};
use crate::error::{CommandError, ErrorCode};
use crate::types::audit::{AuditActor, AuditAppendedEvent, AuditKind, AuditOutcome};
use crate::AppState;

/// A cloneable handle for audit writes from background tasks.
///
/// `required` is the fail-closed path used by approval and execution: a missing
/// key or a failed append is returned to the caller so nothing may execute
/// without its audit trail. `best_effort` keeps connection logging from taking
/// down a manual terminal (§10.3).
#[derive(Clone)]
pub struct AuditSink {
    pub database: Arc<Mutex<Connection>>,
    pub keys: Option<Arc<AuditKeys>>,
    pub directory: PathBuf,
    /// `None` in unit tests; a production sink always carries the app handle so
    /// `audit-appended` reaches the webview.
    pub app: Option<tauri::AppHandle>,
}

impl AuditSink {
    pub fn required(&self, entry: NewEntry<'_>) -> Result<AuditAppendedEvent, CommandError> {
        let Some(keys) = self.keys.as_deref() else {
            return Err(CommandError::new(
                ErrorCode::AuditKeyUnavailable,
                "审计密钥不可用，已阻止审批与执行。",
            ));
        };
        let mut connection = self.database.lock().map_err(|_| audit_unavailable())?;
        let event = store::append(&mut connection, keys, &self.directory, entry)
            .map_err(|_| audit_unavailable())?;
        if let Some(app) = &self.app {
            let _ = event.emit(app);
        }
        Ok(event)
    }

    pub fn best_effort(&self, entry: NewEntry<'_>) {
        if let Err(error) = self.required(entry) {
            tracing::warn!(code = ?error.code, "audit record skipped");
        }
    }
}

impl AppState {
    pub fn audit_sink(&self) -> AuditSink {
        AuditSink {
            database: Arc::clone(&self.database),
            keys: self.audit_keys.clone(),
            directory: self.audit_dir.clone(),
            app: Some(self.app.clone()),
        }
    }
}

fn audit_unavailable() -> CommandError {
    CommandError::new(
        ErrorCode::AuditUnavailable,
        "审计存储当前不可用，已阻止审批与执行。",
    )
}

/// Appends one row and emits `audit-appended`.
pub fn record(state: &AppState, entry: NewEntry<'_>) {
    let Some(keys) = state.audit_keys.as_ref() else {
        tracing::warn!("audit key unavailable; audit record skipped");
        return;
    };
    let Ok(mut connection) = state.database.lock() else {
        tracing::warn!("audit database unavailable; audit record skipped");
        return;
    };
    match store::append(&mut connection, keys, &state.audit_dir, entry) {
        Ok(event) => {
            let _ = event.emit(&state.app);
        }
        Err(error) => tracing::warn!(?error, "audit append failed"),
    }
}

/// Records a connection lifecycle transition (§10.1).
pub fn connection(
    state: &AppState,
    session_id: &str,
    host_id: &str,
    outcome: AuditOutcome,
    actor: AuditActor,
) {
    record(
        state,
        NewEntry {
            kind: AuditKind::Connection,
            actor,
            session_id: Some(session_id),
            host_id: Some(host_id),
            conversation_id: None,
            proposal_id: None,
            command: None,
            risk_level: None,
            capabilities: Vec::new(),
            decision: None,
            effective_scope: None,
            confirmed_by: None,
            exit_code: None,
            duration_ms: None,
            outcome,
        },
    );
}
