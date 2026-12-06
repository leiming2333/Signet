//! Human-initiated file transfers: upload, directory browsing and download
//! (`contract.md` v1.8 §5.6, §6.7, §6.8, §8.3).
//!
//! The webview never receives a local filesystem path. Uploads redeem an opaque
//! token for a native-picked source file; downloads redeem a token for a target
//! chosen in a native save dialog. A compromised webview therefore cannot ask
//! the backend to read or write an arbitrary local path.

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

/// Maximum entries returned by one directory listing (contract v1.8 §5.6).
pub const MAX_DIR_ENTRIES: usize = 2000;

/// Maximum bytes accepted for the save dialog's suggested base name.
pub const MAX_SUGGESTED_NAME_BYTES: usize = 255;

/// Directory listing entry kind (`contract.md` v1.8 §5.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum RemoteEntryKind {
    File,
    Directory,
    Symlink,
    Other,
}

/// One entry returned by `remote_list_dir`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDirEntry {
    /// Base name only; never contains a path separator.
    pub name: String,
    /// Absolute remote path, joined and normalised by the backend.
    pub path: String,
    pub kind: RemoteEntryKind,
    /// Present for regular files only. Directories and links report `null`.
    pub size_bytes: Option<u64>,
    /// Server-reported mtime as RFC3339, or `null` when unavailable.
    pub modified_at: Option<String>,
}

/// Result of one `remote_list_dir` call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDirListing {
    pub session_id: String,
    /// Canonical absolute path the server resolved.
    pub path: String,
    /// `null` for the filesystem root.
    pub parent_path: Option<String>,
    pub entries: Vec<RemoteDirEntry>,
    /// True when more than [`MAX_DIR_ENTRIES`] entries existed.
    pub truncated: bool,
}

/// What the native save dialog returns. Like [`LocalFileSelection`], it never
/// contains a local path: the path stays in Rust and is redeemed by token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LocalSaveSelection {
    pub save_token: String,
    pub file_name: String,
}

/// Returned by `download_start` before any bytes are read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DownloadInfo {
    pub transfer_id: String,
    pub session_id: String,
    /// Remote path as submitted; `started` carries the canonical path.
    pub remote_path: String,
    /// The base name chosen in the save dialog, for display and audit only.
    pub file_name: String,
    pub started_at: String,
}

/// Terminal state of one download. Exactly one `finished` event carries it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DownloadOutcome {
    Completed,
    Cancelled,
    Failed,
}

/// Streamed over the `download_start` channel.
///
/// Same shape and ordering rules as [`UploadEvent`], but for the opposite
/// direction: data flows from SFTP straight to a local file inside Rust.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DownloadEvent {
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
        outcome: DownloadOutcome,
        transferred_bytes: u64,
        error: Option<CommandError>,
    },
}

impl DownloadEvent {
    /// The `transfer_id` every variant carries, for logging without payloads.
    #[allow(dead_code)] // Used by tests and future logging; kept public on purpose.
    pub fn transfer_id(&self) -> &str {
        match self {
            DownloadEvent::Started { transfer_id, .. }
            | DownloadEvent::Progress { transfer_id, .. }
            | DownloadEvent::Finished { transfer_id, .. } => transfer_id,
        }
    }
}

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

/// Validates a directory path for `remote_list_dir` (`contract.md` v1.8 §6.8).
///
/// Unlike [`validate_remote_path`], a trailing `/` is allowed (the root is just
/// `/`) and a bare `~` means the server-reported home directory.
pub fn validate_remote_dir_path(path: &str) -> Result<(), CommandError> {
    if path.is_empty() {
        return Err(CommandError::invalid_argument("请填写远端目录。").with_field("path"));
    }
    if path.len() > MAX_REMOTE_PATH_BYTES {
        return Err(
            CommandError::invalid_argument("远端目录超过 4096 字节上限。").with_field("path"),
        );
    }
    if path.contains('\0') || path.contains('\r') || path.contains('\n') {
        return Err(CommandError::invalid_argument("远端目录不能包含控制字符。").with_field("path"));
    }
    if path == "~" {
        return Ok(());
    }
    if path.starts_with('~') && !path.starts_with("~/") {
        return Err(CommandError::invalid_argument(
            "远端目录只支持绝对路径或以 ~/ 开头的家目录路径。",
        )
        .with_field("path"));
    }
    if !path.starts_with('/') && !path.starts_with("~/") {
        return Err(
            CommandError::invalid_argument("远端目录必须是绝对路径或以 ~/ 开头。")
                .with_field("path"),
        );
    }
    Ok(())
}

/// Resolves `~` / `~/...` against the server home, leaving absolute paths alone.
pub fn resolve_directory_path(home: &str, path: &str) -> String {
    match path {
        "~" => home.to_string(),
        _ if path.starts_with("~/") => resolve_home_relative(home, path),
        _ => path.to_string(),
    }
}

/// Joins one directory entry name onto a canonical absolute directory.
///
/// Entry names are validated before this is called, so the result cannot leave
/// the directory through `/` or `..`.
pub fn join_remote_child(directory: &str, name: &str) -> String {
    if directory == "/" {
        format!("/{name}")
    } else {
        format!("{}/{name}", directory.trim_end_matches('/'))
    }
}

/// Parent of a canonical absolute directory; `None` for `/`.
pub fn remote_parent(directory: &str) -> Option<String> {
    let trimmed = directory.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.rfind('/') {
        Some(0) => Some("/".to_string()),
        Some(index) => Some(trimmed[..index].to_string()),
        None => None,
    }
}

/// A save-dialog selection must only suggest a base name, never a path.
pub fn validate_suggested_name(name: &str) -> Result<(), CommandError> {
    if name.is_empty() {
        return Ok(());
    }
    if name.len() > MAX_SUGGESTED_NAME_BYTES {
        return Err(
            CommandError::invalid_argument("文件名超过 255 字节上限。").with_field("suggestedName")
        );
    }
    if name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.contains('\r')
        || name.contains('\n')
    {
        return Err(
            CommandError::invalid_argument("建议文件名只能是基名，不能包含路径分隔符。")
                .with_field("suggestedName"),
        );
    }
    if name == "." || name == ".." {
        return Err(CommandError::invalid_argument("建议文件名无效。").with_field("suggestedName"));
    }
    Ok(())
}

/// Entry names that would break the directory boundary are skipped, not shown.
pub fn is_safe_entry_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
        && !name.contains('\r')
        && !name.contains('\n')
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

    #[test]
    fn directory_paths_allow_root_trailing_slash_and_bare_home() {
        for path in ["/", "/var/log/", "~", "~/logs", "~/logs/"] {
            assert!(
                validate_remote_dir_path(path).is_ok(),
                "{path} should be valid"
            );
        }
        for path in ["", "relative", "~user/logs", "/tmp/a\0b", "/tmp/a\nb"] {
            assert!(
                validate_remote_dir_path(path).is_err(),
                "{path} should be rejected"
            );
        }
    }

    #[test]
    fn directory_paths_resolve_home_and_keep_absolute_paths() {
        assert_eq!(resolve_directory_path("/home/demo", "~"), "/home/demo");
        assert_eq!(
            resolve_directory_path("/home/demo", "~/logs/"),
            "/home/demo/logs/"
        );
        assert_eq!(resolve_directory_path("/home/demo", "/etc"), "/etc");
    }

    #[test]
    fn child_join_and_parent_stay_inside_the_directory() {
        assert_eq!(join_remote_child("/", "home"), "/home");
        assert_eq!(join_remote_child("/home/demo/", "logs"), "/home/demo/logs");
        assert_eq!(remote_parent("/home/demo"), Some("/home".into()));
        assert_eq!(remote_parent("/home"), Some("/".into()));
        assert_eq!(remote_parent("/"), None);
    }

    #[test]
    fn dangerous_entry_names_are_skipped() {
        for name in ["..", ".", "a/b", "a\\b", "a\0b", "a\nb", ""] {
            assert!(!is_safe_entry_name(name), "{name:?} must be skipped");
        }
        assert!(is_safe_entry_name("app.log"));
        assert!(is_safe_entry_name("目录"));
    }

    #[test]
    fn suggested_names_must_be_base_names() {
        assert!(validate_suggested_name("").is_ok());
        assert!(validate_suggested_name("app.log").is_ok());
        for name in ["a/b", "a\\b", "..", ".", "a\0b", "a\nb"] {
            assert!(validate_suggested_name(name).is_err(), "{name:?} must fail");
        }
        assert!(validate_suggested_name(&"a".repeat(MAX_SUGGESTED_NAME_BYTES + 1)).is_err());
    }

    #[test]
    fn download_event_serializes_as_a_tagged_union() {
        let event = DownloadEvent::Progress {
            transfer_id: "t2".to_string(),
            seq: 3,
            at: "2026-12-06T00:00:00.000Z".to_string(),
            transferred_bytes: 8192,
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["type"], serde_json::json!("progress"));
        assert_eq!(json["transferredBytes"], serde_json::json!(8192));
        assert_eq!(event.transfer_id(), "t2");
        // The local path must never be part of an event.
        assert!(!json.to_string().contains("C:"));
    }
}
