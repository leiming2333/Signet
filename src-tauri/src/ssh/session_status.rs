//! Session lifecycle events and disconnect detection (P2b).
//!
//! `session-status` carries the full state (contract §7), so a missed event is
//! recoverable through `sessions_list`. The watcher polls the russh transport
//! instead of relying on the PTY: a session can be open with no terminal, and a
//! dropped transport must still be reported.

use std::sync::Arc;
use std::time::Duration;

use tauri::Manager;
use tauri_specta::Event;

use crate::error::CommandError;
use crate::types::sessions::{SessionState, SessionStatusEvent, SessionStatusReason};
use crate::types::terminal::TerminalCloseReason;
use crate::AppState;

const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Emits one `session-status` with the complete state.
pub fn emit(
    app: &tauri::AppHandle,
    session_id: &str,
    host_id: &str,
    state: SessionState,
    reason: Option<SessionStatusReason>,
    error: Option<CommandError>,
) {
    let _ = SessionStatusEvent {
        session_id: session_id.to_string(),
        host_id: host_id.to_string(),
        state,
        reason,
        attempt: 0,
        at: crate::storage::now_rfc3339_millis(),
        error,
    }
    .emit(app);
}

/// Watches one transport and reports the first close.
///
/// Stops silently when the session is gone: a user close or a reconnect already
/// owns the state transition, and the watcher must not resurrect it.
pub async fn watch(
    app: tauri::AppHandle,
    session_id: String,
    host_id: String,
    handle: Arc<tokio::sync::Mutex<russh::client::Handle<crate::ssh::ClientHandler>>>,
) {
    loop {
        tokio::time::sleep(POLL_INTERVAL).await;

        let present = {
            let state = app.state::<AppState>();
            let Ok(sessions) = state.sessions.lock() else {
                return;
            };
            sessions.get(&session_id).is_some()
        };
        if !present {
            return;
        }

        // `is_closed` reports whether the transport task still owns its queue.
        let closed = {
            let handle = handle.lock().await;
            handle.is_closed()
        };
        if closed {
            mark_disconnected(&app, &session_id, &host_id);
            return;
        }
    }
}

/// Marks a connected session as disconnected and reports it once.
///
/// The session entry is kept so the UI can offer `session_reconnect`; only the
/// state changes. The PTY is closed as `connectionLost` first, so the terminal
/// pane and the session banner agree.
pub fn mark_disconnected(app: &tauri::AppHandle, session_id: &str, host_id: &str) {
    let state = app.state::<AppState>();
    let changed = {
        let Ok(mut sessions) = state.sessions.lock() else {
            return;
        };
        match sessions.get_mut(session_id) {
            Some(session) if session.state == SessionState::Connected => {
                session.state = SessionState::Disconnected;
                true
            }
            // Already closed or replaced by someone else: no duplicate event.
            _ => false,
        }
    };
    if !changed {
        return;
    }

    crate::ssh::terminal::close_terminal_for_session(
        app,
        session_id,
        TerminalCloseReason::ConnectionLost,
    );
    // A dropped transport cannot finish an upload. Flag it so the transfer loop
    // stops at the next chunk boundary and closes with `finished(cancelled)`
    // instead of holding the session's only transfer slot (§5.6).
    crate::ssh::sftp::cancel_session_transfer(&state.transfers, session_id);
    // A disconnected transport stops the active run and invalidates every
    // pending proposal and scope grant: they can never be replayed on a new
    // connection (§9.3). History stays so the user can read it after reconnect.
    state.ai.cancel_session(session_id);
    state.approvals.clear_session(session_id);
    emit(
        app,
        session_id,
        host_id,
        SessionState::Disconnected,
        Some(SessionStatusReason::Network),
        None,
    );
    crate::audit::record::connection(
        &state,
        session_id,
        host_id,
        crate::types::audit::AuditOutcome::Disconnected,
        crate::types::audit::AuditActor::System,
    );
}
