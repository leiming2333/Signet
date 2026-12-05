//! Human-initiated file upload types (`contract.md` §5.6, v1.7).
//!
//! The webview never receives a local filesystem path. `LocalFileSelection`
//! carries an opaque, single-use token whose meaning lives only in Rust; the
//! upload command takes that token instead of a path, so a compromised webview
//! cannot ask the backend to read an arbitrary file.

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::CommandError;

/// What the native file picker returns.
///
/// `file_name` is the **base name only**, used for display. The absolute path
/// stays in the backend's token table and has no IPC representation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LocalFileSelection {
    /// Opaque single-use handle. The frontend must not parse or reuse it.
    pub local_token: String,
    pub file_name: String,
    pub size_bytes: u64,
}

/// Returned by `upload_start` before any bytes are sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UploadInfo {
    pub transfer_id: String,
    pub session_id: String,
    /// Normalised remote path, shown to the user. Never a local path.
    pub remote_path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub started_at: String,
}

/// Terminal state of one upload. Exactly one `finished` event carries it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum UploadOutcome {
    Completed,
    Cancelled,
    Failed,
}

/// Streamed over the `upload_start` channel.
///
/// `seq` starts at 1 and is contiguous per `transfer_id`. Exactly one
/// `finished` is sent, and nothing follows it. No variant carries file bytes:
/// data flows from disk to the SFTP channel inside Rust.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UploadEvent {
    Started {
        transfer_id: String,
        seq: u32,
        at: String,
        remote_path: String,
        size_bytes: u64,
    },
    Progress {
        transfer_id: String,
        seq: u32,
        at: String,
        transferred_bytes: u64,
    },
    Finished {
        transfer_id: String,
        seq: u32,
        at: String,
        outcome: UploadOutcome,
        transferred_bytes: u64,
        error: Option<CommandError>,
    },
}

impl UploadEvent {
    /// The `transfer_id` every variant carries, for logging without payloads.
    #[allow(dead_code)] // Used by tests and future logging; kept public on purpose.
    pub fn transfer_id(&self) -> &str {
        match self {
            UploadEvent::Started { transfer_id, .. }
            | UploadEvent::Progress { transfer_id, .. }
            | UploadEvent::Finished { transfer_id, .. } => transfer_id,
        }
    }
}

/// Remote path validation shared by the command layer and its tests.
///
/// Deliberately strict: an absolute path or a `~/` home-relative path, no NUL,
/// no CR/LF, not a directory. Shell expansion is **not** performed — the value
/// goes straight into an SFTP request, where `$HOME` and friends are literal.
pub const MAX_REMOTE_PATH_BYTES: usize = 4096;

pub fn validate_remote_path(path: &str) -> Result<(), CommandError> {
    if path.is_empty() {
        return Err(CommandError::invalid_argument("请填写远端路径。").with_field("remotePath"));
    }
    if path.len() > MAX_REMOTE_PATH_BYTES {
        return Err(
            CommandError::invalid_argument("远端路径超过 4096 字节上限。").with_field("remotePath"),
        );
    }
    if path.contains('\0') || path.contains('\r') || path.contains('\n') {
        return Err(
            CommandError::invalid_argument("远端路径不能包含控制字符。").with_field("remotePath")
        );
    }
    if path.ends_with('/') || path.ends_with("/.") || path.ends_with("/..") {
        return Err(
            CommandError::invalid_argument("远端路径必须指向文件，不能以 / 结尾。")
                .with_field("remotePath"),
        );
    }
    // A bare `~` or `~user/...` is not something SFTP understands, and silently
    // expanding only `~/` would make the two behave differently.
    if path == "~" || (path.starts_with('~') && !path.starts_with("~/")) {
        return Err(CommandError::invalid_argument(
            "远端路径只支持绝对路径或以 ~/ 开头的家目录路径。",
        )
        .with_field("remotePath"));
    }
    if !path.starts_with('/') && !path.starts_with("~/") {
        return Err(
            CommandError::invalid_argument("远端路径必须是绝对路径或以 ~/ 开头。")
                .with_field("remotePath"),
        );
    }
    Ok(())
}

/// Joins a validated `~/` path onto the resolved home directory.
///
/// `home` comes from the server (`realpath(".")`), never from the webview.
pub fn resolve_home_relative(home: &str, path: &str) -> String {
    let Some(rest) = path.strip_prefix("~/") else {
        return path.to_string();
    };
    let base = home.trim_end_matches('/');
    if base.is_empty() {
        format!("/{rest}")
    } else {
        format!("{base}/{rest}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_paths_are_accepted() {
        assert!(validate_remote_path("/var/tmp/app.log").is_ok());
        assert!(validate_remote_path("/a").is_ok());
    }

    #[test]
    fn home_relative_paths_are_accepted() {
        assert!(validate_remote_path("~/uploads/app.log").is_ok());
    }

    #[test]
    fn relative_and_bare_tilde_paths_are_rejected() {
        for path in ["app.log", "./app.log", "~", "~user/app.log", "~/", "/tmp/"] {
            let error = validate_remote_path(path).expect_err(path);
            assert_eq!(error.code, crate::error::ErrorCode::InvalidArgument);
        }
    }

    #[test]
    fn control_characters_are_rejected() {
        assert!(validate_remote_path("/tmp/a\0b").is_err());
        assert!(validate_remote_path("/tmp/a\nb").is_err());
        assert!(validate_remote_path("/tmp/a\rb").is_err());
    }

    #[test]
    fn oversized_paths_are_rejected() {
        let path = format!("/{}", "a".repeat(MAX_REMOTE_PATH_BYTES));
        assert!(validate_remote_path(&path).is_err());
    }

    #[test]
    fn home_join_uses_the_server_reported_home() {
        assert_eq!(
            resolve_home_relative("/home/demo", "~/a/b.txt"),
            "/home/demo/a/b.txt"
        );
        assert_eq!(
            resolve_home_relative("/home/demo/", "~/a.txt"),
            "/home/demo/a.txt"
        );
        // An absolute path is returned untouched.
        assert_eq!(
            resolve_home_relative("/home/demo", "/etc/hosts"),
            "/etc/hosts"
        );
    }

    #[test]
    fn upload_event_serializes_as_a_tagged_union() {
        let event = UploadEvent::Progress {
            transfer_id: "t1".to_string(),
            seq: 2,
            at: "2026-12-05T00:00:00.000Z".to_string(),
            transferred_bytes: 4096,
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["type"], serde_json::json!("progress"));
        assert_eq!(json["transferredBytes"], serde_json::json!(4096));
        assert_eq!(event.transfer_id(), "t1");
    }

    #[test]
    fn finished_carries_an_optional_error() {
        let event = UploadEvent::Finished {
            transfer_id: "t1".to_string(),
            seq: 9,
            at: "2026-12-05T00:00:00.000Z".to_string(),
            outcome: UploadOutcome::Failed,
            transferred_bytes: 10,
            error: None,
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["outcome"], serde_json::json!("failed"));
        assert!(json["error"].is_null());
    }
}
