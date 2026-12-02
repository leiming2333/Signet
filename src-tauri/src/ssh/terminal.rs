//! PTY attachments on a live SSH session (P1d, `contract.md` §8).
//!
//! One session holds at most one PTY. Output travels over a per-attachment
//! `Channel<ArrayBuffer>` as raw bytes; the frontend acks cumulative consumed
//! bytes after xterm has rendered them, which is what releases the 1 MiB flow
//! window.
//!
//! Failure policy:
//! - a full window that stops being acked for 30 s closes the PTY with
//!   `ackTimeout`, rather than buffering without bound;
//! - remote EOF/close closes the attachment with `remoteEof`;
//! - a send into a dead webview channel closes it with `backendError`;
//! - `terminal_detach` and `session_close` close it with `userDetach`.
//!
//! The SSH session itself survives detach: AI tools and a later re-attach reuse
//! the same transport (contract §6.3).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use russh::client;
use russh::ChannelMsg;
use tauri::ipc::Channel;
use tauri::Manager;
use tauri_specta::Event;
use tokio::sync::{oneshot, Notify};

use crate::error::{CommandError, ErrorCode};
use crate::ssh::SessionRegistry;
use crate::types::terminal::{
    RawTerminalChunk, TerminalCloseReason, TerminalClosedEvent, TerminalInfo,
};

/// Unacked-byte window. Fixed by contract §8.1.
pub const WINDOW_BYTES: u32 = 1024 * 1024;

/// Upper bound for one `terminal_write` payload, in UTF-8 bytes (§6.3).
pub const WRITE_LIMIT_BYTES: usize = 64 * 1024;

/// A full window with no ack for this long closes the PTY as `ackTimeout`.
const ACK_TIMEOUT: Duration = Duration::from_secs(30);

/// Watchdog polling interval. Short enough to notice a stall, long enough to
/// stay out of the hot path.
const ACK_POLL: Duration = Duration::from_secs(1);

const MIN_COLS: u16 = 20;
const MAX_COLS: u16 = 1000;
const MIN_ROWS: u16 = 5;
const MAX_ROWS: u16 = 500;

/// PTY dimensions are clamped, never rejected: a wrong size is a cosmetic bug,
/// not a reason to refuse the user's terminal.
pub fn clamp_cols(cols: u16) -> u16 {
    cols.clamp(MIN_COLS, MAX_COLS)
}

pub fn clamp_rows(rows: u16) -> u16 {
    rows.clamp(MIN_ROWS, MAX_ROWS)
}

/// Validates one `terminal_write` payload by UTF-8 byte length.
pub fn validate_write(data: &str) -> Result<(), CommandError> {
    if data.is_empty() {
        // An empty write is a no-op, not an error the UI needs to show.
        return Ok(());
    }
    if data.len() > WRITE_LIMIT_BYTES {
        return Err(CommandError::new(
            ErrorCode::InvalidArgument,
            "单次终端输入超过 64 KiB 上限。",
        )
        .with_field("data"));
    }
    Ok(())
}

/// Pure cumulative counters behind the flow window.
///
/// Kept separate from the atomic wrapper so the arithmetic (clamping, capacity,
/// stall detection) is testable without a transport.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FlowWindow {
    sent: u64,
    acked: u64,
}

#[allow(dead_code)]
impl FlowWindow {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sent(&self) -> u64 {
        self.sent
    }

    pub fn acked(&self) -> u64 {
        self.acked
    }

    pub fn unacked(&self) -> u64 {
        self.sent.saturating_sub(self.acked)
    }

    pub fn record(&mut self, bytes: u64) {
        self.sent = self.sent.saturating_add(bytes);
    }

    /// Applies a cumulative ack. A value below what is already acked is ignored
    /// (an out-of-order or duplicate ack is not an error, §6.3).
    pub fn ack(&mut self, total: u64) -> bool {
        let target = total.min(self.sent);
        if target <= self.acked {
            return false;
        }
        self.acked = target;
        true
    }

    pub fn has_capacity(&self) -> bool {
        self.unacked() < u64::from(WINDOW_BYTES)
    }

    pub fn capacity(&self) -> u64 {
        u64::from(WINDOW_BYTES).saturating_sub(self.unacked())
    }
}

/// Shared flow control for one attachment.
pub struct FlowState {
    sent: AtomicU64,
    acked: AtomicU64,
    /// Epoch milliseconds of the last ack or of the first unacked byte.
    last_progress_ms: AtomicU64,
    finished: AtomicBool,
    notify: Notify,
}

impl FlowState {
    fn new() -> Self {
        Self {
            sent: AtomicU64::new(0),
            acked: AtomicU64::new(0),
            last_progress_ms: AtomicU64::new(crate::ssh::now_millis() as u64),
            finished: AtomicBool::new(false),
            notify: Notify::new(),
        }
    }

    fn unacked(&self) -> u64 {
        self.sent
            .load(Ordering::Acquire)
            .saturating_sub(self.acked.load(Ordering::Acquire))
    }

    fn has_capacity(&self) -> bool {
        self.unacked() < u64::from(WINDOW_BYTES)
    }

    /// Counts a chunk as handed to the webview channel.
    fn record(&self, bytes: u64) {
        let previous = self.sent.fetch_add(bytes, Ordering::AcqRel);
        // Starting from a fully acked state begins a new wait-for-ack period.
        if previous == self.acked.load(Ordering::Acquire) {
            self.touch();
        }
    }

    /// Applies a cumulative ack; returns whether it advanced anything.
    pub fn ack(&self, total: u64) -> bool {
        let sent = self.sent.load(Ordering::Acquire);
        let target = total.min(sent);
        loop {
            let acked = self.acked.load(Ordering::Acquire);
            if target <= acked {
                return false;
            }
            if self
                .acked
                .compare_exchange(acked, target, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                self.touch();
                self.notify.notify_waiters();
                return true;
            }
        }
    }

    fn touch(&self) {
        self.last_progress_ms
            .store(crate::ssh::now_millis() as u64, Ordering::Release);
    }

    /// True when bytes are outstanding and nothing has been acked for `limit`.
    fn stalled(&self, limit: Duration) -> bool {
        if self.unacked() == 0 {
            return false;
        }
        let last = self.last_progress_ms.load(Ordering::Acquire) as u128;
        let now = crate::ssh::now_millis();
        now.saturating_sub(last) >= limit.as_millis()
    }

    fn mark_finished(&self) {
        self.finished.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }

    fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    /// Blocks until the window has room. Returns false when the attachment was
    /// closed while waiting.
    async fn wait_for_capacity(&self) {
        loop {
            if self.is_finished() || self.has_capacity() {
                return;
            }
            let notified = self.notify.notified();
            if self.is_finished() || self.has_capacity() {
                return;
            }
            notified.await;
        }
    }
}

/// One active PTY attachment.
pub struct Attachment {
    pub info: TerminalInfo,
    /// Write half of the SSH channel, shared with the write/resize commands.
    pub writer: Arc<russh::ChannelWriteHalf<client::Msg>>,
    flow: Arc<FlowState>,
    /// Dropping this asks the reader task to stop without emitting an event.
    /// It is held only for its drop side effect, hence the underscore.
    _stop: Option<oneshot::Sender<()>>,
}

impl Attachment {
    fn finish(self, reason: TerminalCloseReason, app: &tauri::AppHandle) {
        self.flow.mark_finished();
        let writer = Arc::clone(&self.writer);
        // Best effort: the remote may already be gone.
        tauri::async_runtime::spawn(async move {
            let _ = writer.close().await;
        });
        let _ = TerminalClosedEvent {
            session_id: self.info.session_id.clone(),
            terminal_id: self.info.terminal_id.clone(),
            reason,
            message: None,
        }
        .emit(app);
    }
}

impl SessionRegistry {
    /// Claims the "one attach at a time" slot for a session.
    pub fn begin_attach(&mut self, session_id: &str) -> bool {
        self.attaching.insert(session_id.to_string())
    }

    pub fn finish_attach(&mut self, session_id: &str) {
        self.attaching.remove(session_id);
    }

    pub fn is_attaching(&self, session_id: &str) -> bool {
        self.attaching.contains(session_id)
    }

    pub fn attachment(&self, session_id: &str) -> Option<&Attachment> {
        self.terminals.get(session_id)
    }

    pub fn has_attachment(&self, session_id: &str) -> bool {
        self.terminals.contains_key(session_id)
    }

    /// Stores an attachment. Returns it back when the session already has one.
    pub fn insert_attachment(&mut self, attachment: Attachment) -> Result<(), Attachment> {
        if self.terminals.contains_key(&attachment.info.session_id) {
            return Err(attachment);
        }
        self.terminals
            .insert(attachment.info.session_id.clone(), attachment);
        Ok(())
    }

    /// Removes an attachment only when it is still the same terminal.
    pub fn remove_attachment(&mut self, session_id: &str, terminal_id: &str) -> Option<Attachment> {
        let matches = self
            .terminals
            .get(session_id)
            .map(|attachment| attachment.info.terminal_id == terminal_id)
            .unwrap_or(false);
        if !matches {
            return None;
        }
        self.terminals.remove(session_id)
    }

    /// Drops whatever attachment the session holds (used by detach/close).
    pub fn take_attachment_for_session(&mut self, session_id: &str) -> Option<Attachment> {
        self.terminals.remove(session_id)
    }
}

/// Closes one attachment and emits `terminal-closed`.
///
/// The registry entry is removed first: whoever removes it owns the event, so a
/// reader task and the watchdog can race without double-emitting.
pub fn close_terminal(
    app: &tauri::AppHandle,
    session_id: &str,
    terminal_id: &str,
    reason: TerminalCloseReason,
) {
    let removed = {
        let state = app.state::<crate::AppState>();
        let Ok(mut sessions) = state.sessions.lock() else {
            return;
        };
        sessions.remove_attachment(session_id, terminal_id)
    };
    if let Some(attachment) = removed {
        attachment.finish(reason, app);
    }
}

/// Closes the session's attachment, whatever its id. Used by detach and
/// session close, where the caller does not track terminal ids.
pub fn close_terminal_for_session(
    app: &tauri::AppHandle,
    session_id: &str,
    reason: TerminalCloseReason,
) {
    let removed = {
        let state = app.state::<crate::AppState>();
        let Ok(mut sessions) = state.sessions.lock() else {
            return;
        };
        sessions.take_attachment_for_session(session_id)
    };
    if let Some(attachment) = removed {
        attachment.finish(reason, app);
    }
}

/// Output pump: SSH channel → frontend byte channel.
///
/// The loop owns the read half; all exit paths either emit an event through
/// `close_terminal` or stay silent when the attachment was already retired.
pub async fn pump_output(
    mut read: russh::ChannelReadHalf,
    output: Channel<RawTerminalChunk>,
    flow: Arc<FlowState>,
    app: tauri::AppHandle,
    session_id: String,
    terminal_id: String,
    mut stop: oneshot::Receiver<()>,
) {
    let reason = loop {
        if flow.is_finished() {
            return;
        }
        let message = tokio::select! {
            _ = &mut stop => return,
            message = read.wait() => message,
        };

        match message {
            None => break TerminalCloseReason::ConnectionLost,
            Some(ChannelMsg::Data { data }) => {
                // Never send past the window: that is the backpressure guarantee.
                flow.wait_for_capacity().await;
                if flow.is_finished() {
                    return;
                }
                flow.record(data.len() as u64);
                if output.send(RawTerminalChunk::new(data.to_vec())).is_err() {
                    break TerminalCloseReason::BackendError;
                }
            }
            Some(ChannelMsg::ExtendedData { data, .. }) => {
                // stderr is still terminal output; xterm renders both.
                flow.wait_for_capacity().await;
                if flow.is_finished() {
                    return;
                }
                flow.record(data.len() as u64);
                if output.send(RawTerminalChunk::new(data.to_vec())).is_err() {
                    break TerminalCloseReason::BackendError;
                }
            }
            Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) => {
                break TerminalCloseReason::RemoteEof
            }
            // PTY exit status, window adjustments and replies need no UI.
            Some(_) => {}
        }
    };

    tracing::info!(%session_id, %terminal_id, ?reason, "terminal closed");
    close_terminal(&app, &session_id, &terminal_id, reason);
}
/// Closes the PTY when a full window stops being acked.
///
/// Runs until the attachment finishes or is removed by someone else.
pub async fn watch_ack(
    flow: Arc<FlowState>,
    app: tauri::AppHandle,
    session_id: String,
    terminal_id: String,
) {
    loop {
        tokio::time::sleep(ACK_POLL).await;
        if flow.is_finished() {
            return;
        }
        if flow.stalled(ACK_TIMEOUT) {
            close_terminal(
                &app,
                &session_id,
                &terminal_id,
                TerminalCloseReason::AckTimeout,
            );
            return;
        }
    }
}

/// Builds the info payload for a new attachment.
pub fn build_info(session_id: &str, cols: u16, rows: u16) -> TerminalInfo {
    TerminalInfo {
        session_id: session_id.to_string(),
        terminal_id: uuid::Uuid::new_v4().to_string(),
        cols: clamp_cols(cols),
        rows: clamp_rows(rows),
        window_bytes: WINDOW_BYTES,
    }
}

/// Accessors used by the command layer to drive one attachment.
impl Attachment {
    pub fn flow(&self) -> &Arc<FlowState> {
        &self.flow
    }

    /// Builds the shared plumbing for a freshly opened PTY channel.
    pub fn new(
        info: TerminalInfo,
        writer: Arc<russh::ChannelWriteHalf<client::Msg>>,
        stop: oneshot::Sender<()>,
    ) -> Self {
        Self {
            info,
            writer,
            flow: Arc::new(FlowState::new()),
            _stop: Some(stop),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ack_is_cumulative_and_clamped_to_sent() {
        let mut window = FlowWindow::new();
        window.record(100);
        window.record(50);

        // Acking more than was sent cannot release future bytes.
        assert!(window.ack(10_000));
        assert_eq!(window.acked(), 150);
        assert_eq!(window.unacked(), 0);

        // A later send is still governed by the same counters.
        window.record(500);
        assert_eq!(window.unacked(), 500);
    }

    #[test]
    fn duplicate_and_stale_acks_are_ignored() {
        let mut window = FlowWindow::new();
        window.record(1000);
        assert!(window.ack(600));
        // Same value, smaller value: nothing to release.
        assert!(!window.ack(600));
        assert!(!window.ack(10));
        assert_eq!(window.acked(), 600);
    }

    #[test]
    fn the_window_stops_at_one_mib_of_unacked_bytes() {
        let mut window = FlowWindow::new();
        window.record(u64::from(WINDOW_BYTES) - 1);
        assert!(window.has_capacity());
        assert_eq!(window.capacity(), 1);

        window.record(1);
        assert!(!window.has_capacity());
        assert_eq!(window.capacity(), 0);

        window.ack(u64::from(WINDOW_BYTES) - 4096);
        assert!(window.has_capacity());
        // Capacity is what is left of the window, not what was acked.
        assert_eq!(window.capacity(), u64::from(WINDOW_BYTES) - 4096);
        assert_eq!(window.unacked(), 4096);
    }

    #[test]
    fn a_full_window_without_acks_is_stalled() {
        let flow = FlowState::new();
        flow.record(u64::from(WINDOW_BYTES));
        // Freshly sent bytes get a full 30 s to be acked.
        assert!(!flow.stalled(ACK_TIMEOUT));

        // Pretend the last progress was 31 s ago.
        flow.last_progress_ms.store(
            crate::ssh::now_millis().saturating_sub(31_000) as u64,
            Ordering::Release,
        );
        assert!(flow.stalled(ACK_TIMEOUT));

        // An ack clears the stall immediately.
        assert!(flow.ack(u64::from(WINDOW_BYTES)));
        assert!(!flow.stalled(ACK_TIMEOUT));
    }

    #[test]
    fn an_idle_attachment_never_times_out() {
        let flow = FlowState::new();
        flow.last_progress_ms.store(
            crate::ssh::now_millis().saturating_sub(120_000) as u64,
            Ordering::Release,
        );
        // Nothing outstanding: no ack is expected, so no timeout.
        assert!(!flow.stalled(ACK_TIMEOUT));
    }

    #[test]
    fn dimensions_are_clamped_not_rejected() {
        assert_eq!(clamp_cols(1), MIN_COLS);
        assert_eq!(clamp_cols(5000), MAX_COLS);
        assert_eq!(clamp_cols(120), 120);
        assert_eq!(clamp_rows(1), MIN_ROWS);
        assert_eq!(clamp_rows(5000), MAX_ROWS);
        assert_eq!(clamp_rows(40), 40);
    }

    #[test]
    fn writes_are_limited_by_utf8_bytes() {
        assert!(validate_write("").is_ok());
        assert!(validate_write("ls -la\r").is_ok());
        // Multi-byte characters count by encoded length, not by char count.
        let text = "汉".repeat(WRITE_LIMIT_BYTES / 3);
        assert_eq!(text.len(), WRITE_LIMIT_BYTES - 1);
        assert!(validate_write(&text).is_ok());
        // Exactly at the limit is still allowed; one byte past is not.
        assert!(validate_write(&format!("{text}a")).is_ok());
        assert!(validate_write(&format!("{text}ab")).is_err());
    }

    #[test]
    fn attach_reservations_are_per_session_and_released() {
        let mut registry = SessionRegistry::new();
        assert!(registry.begin_attach("s1"));
        assert!(!registry.begin_attach("s1"));
        assert!(registry.begin_attach("s2"));
        assert!(registry.is_attaching("s1"));

        registry.finish_attach("s1");
        assert!(!registry.is_attaching("s1"));
        assert!(registry.begin_attach("s1"));
    }

    #[test]
    fn an_empty_registry_has_no_attachment() {
        let mut registry = SessionRegistry::new();
        assert!(!registry.has_attachment("s1"));
        assert!(registry.attachment("s1").is_none());
        assert!(registry.remove_attachment("s1", "t1").is_none());
    }
}
