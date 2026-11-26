//! Terminal attachment types (`contract.md` §5.3).

use serde::{Deserialize, Serialize};
use specta::{datatype::DataType, Type, Types};
use tauri::ipc::{InvokeResponseBody, IpcResponse};
use tauri_specta::Event;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalInfo {
    pub session_id: String,
    pub terminal_id: String,
    pub cols: u16,
    pub rows: u16,
    /// Backpressure window in bytes. Fixed at 1 MiB by the backend contract.
    pub window_bytes: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TerminalCloseReason {
    RemoteEof,
    UserDetach,
    ConnectionLost,
    Replaced,
    AckTimeout,
    BackendError,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
#[tauri_specta(event_name = "terminal-closed")]
#[serde(rename_all = "camelCase")]
pub struct TerminalClosedEvent {
    pub session_id: String,
    pub terminal_id: String,
    pub reason: TerminalCloseReason,
    pub message: Option<String>,
}

/// Raw PTY output sent through the `terminal_attach` channel.
///
/// This intentionally does not implement `Serialize` or `serde::Serialize`:
/// `IpcResponse` is blanket-implemented for every `Serialize` type, which would
/// JSON-encode the bytes. The manual impl below forces an `ArrayBuffer` on the
/// frontend, matching `contract.md` §8.1.
///
/// The `Type` impl is what makes the generated binding
/// `terminalAttach(..., output: Channel<ArrayBuffer>)` instead of
/// `Channel<number[]>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawTerminalChunk(Vec<u8>);

#[allow(dead_code)] // Producer side lands with terminal_attach (P1d).
impl RawTerminalChunk {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

impl IpcResponse for RawTerminalChunk {
    fn body(self) -> tauri::Result<InvokeResponseBody> {
        Ok(InvokeResponseBody::Raw(self.0))
    }
}

impl Type for RawTerminalChunk {
    fn definition(_: &mut Types) -> DataType {
        DataType::Reference(specta_typescript::define("ArrayBuffer"))
    }
}
