//! Shared audit write path for command handlers and background session tasks.
//!
//! Audit failures never take down a manual SSH session (§10.3): the terminal
//! stays usable, the failure is logged, and no event is emitted. This module
//! takes `&AppState` (not a Tauri `State`) so session watchers can record
//! disconnects without a command context.

use tauri_specta::Event;

use crate::audit::{store, NewEntry};
use crate::types::audit::{AuditActor, AuditKind, AuditOutcome};
use crate::AppState;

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
