//! Human-initiated SFTP transfers: upload, directory browsing and download
//! (`contract.md` v1.8 §5.6, §6.7, §6.8, §8.3).
//!
//! This is **not** the AI execution path. Transfers are started by a person from
//! the workspace, not proposed by a model, so they do not create a
//! `CommandProposal` and do not require an approval. They are closer to typing
//! in the terminal: a direct human action that is audited but cannot be blocked
//! by a missing audit key (`contract.md` §10.1, §10.3).
//!
//! Trust rules enforced here:
//! - local paths only ever come from a native dialog and stay in [`LocalFiles`]
//!   / [`LocalSaveTargets`]; the webview receives an opaque single-use token
//!   instead, so it cannot ask the backend to read or write an arbitrary path;
//! - remote paths are validated before they reach SFTP (§6.7, §6.8); shell
//!   expansion is never performed;
//! - an existing remote file is not truncated unless the caller explicitly asked
//!   for `overwrite`;
//! - a download writes a sibling temporary file first and only replaces the
//!   target after every byte arrived, so a failure cannot truncate the user's
//!   existing file;
//! - one transfer per session (upload and download share the slot); a second
//!   concurrent request is `transferBusy`.
//!
//! Failure policy:
//! - a cancelled or failed upload can leave a partial remote file; the backend
//!   does **not** delete it (deletion is a different capability) and the UI must
//!   say so;
//! - a cancelled or failed download removes its temporary file and leaves the
//!   target untouched;
//! - a dropped progress channel stops the transfer instead of pulling the whole
//!   file through a webview that is no longer there.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use russh_sftp::client::fs::Metadata;
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileType, OpenFlags};
use tauri::ipc::Channel;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::error::{CommandError, ErrorCode};
use crate::types::transfer::{
    is_safe_entry_name, join_remote_child, remote_parent, resolve_directory_path,
    resolve_home_relative, validate_remote_dir_path, validate_remote_path, DownloadEvent,
    DownloadInfo, DownloadOutcome, LocalFileSelection, LocalSaveSelection, RemoteDirEntry,
    RemoteDirListing, RemoteEntryKind, UploadEvent, UploadInfo, UploadOutcome, MAX_DIR_ENTRIES,
};

/// How long a picked file stays usable. Long enough to fill in a remote path,
/// short enough that a forgotten selection cannot be replayed much later.
pub const TOKEN_TTL: Duration = Duration::from_secs(600);

/// Bytes per SFTP write. Matches the crate's default framed write size, so no
/// extra buffering happens below us.
const CHUNK_BYTES: usize = 32 * 1024;

/// Progress is reported at most this often...
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// ...or after this many bytes, whichever comes first. Small files therefore
/// emit a couple of events instead of one per chunk.
const PROGRESS_BYTES: u64 = 1024 * 1024;

/// One file the user picked in the native dialog.
///
/// `path` never leaves this module: it is not serialized, not logged and not
/// returned to the webview. `Debug` is written by hand below for that reason.
#[derive(Clone)]
pub struct PickedFile {
    path: PathBuf,
    file_name: String,
    size_bytes: u64,
    expires_at_ms: u128,
}

/// Native-picker selections, keyed by their opaque token.
///
/// The token is a UUID with no embedded information. A stolen token only grants
/// "upload the file the user just picked", for one upload, within the TTL.
#[derive(Default)]
pub struct LocalFiles {
    entries: HashMap<String, PickedFile>,
}

impl LocalFiles {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a selection and returns what the UI may display.
    ///
    /// The path stays here; the returned value only carries the opaque token,
    /// the base name and the size.
    pub fn insert(
        &mut self,
        path: PathBuf,
        file_name: String,
        size_bytes: u64,
    ) -> LocalFileSelection {
        self.prune();
        let token = uuid::Uuid::new_v4().to_string();
        self.entries.insert(
            token.clone(),
            PickedFile {
                path,
                file_name: file_name.clone(),
                size_bytes,
                expires_at_ms: crate::ssh::now_millis() + TOKEN_TTL.as_millis(),
            },
        );
        LocalFileSelection {
            local_token: token,
            file_name,
            size_bytes,
        }
    }

    /// Consumes a token. A token is single use: success removes it, so a replayed
    /// request fails instead of uploading twice.
    pub fn take(&mut self, token: &str) -> Result<PickedFile, CommandError> {
        self.prune();
        let Some(file) = self.entries.remove(token) else {
            return Err(
                CommandError::invalid_argument("所选文件已失效，请重新选择。")
                    .with_field("localToken"),
            );
        };
        Ok(file)
    }

    fn prune(&mut self) {
        let now = crate::ssh::now_millis();
        self.entries.retain(|_, file| file.expires_at_ms > now);
    }
}

impl PickedFile {
    /// Base name only. Used in audit text and in error messages, never the full
    /// path: a local path can reveal the user's directory layout.
    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    pub fn size_bytes(&self) -> u64 {
        self.size_bytes
    }
}

impl std::fmt::Debug for PickedFile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Deliberately omits `path`: Debug output can reach logs and panics.
        formatter
            .debug_struct("PickedFile")
            .field("file_name", &self.file_name)
            .field("size_bytes", &self.size_bytes)
            .finish_non_exhaustive()
    }
}

/// One path chosen in the native save dialog.
///
/// The absolute target path never leaves this module. The webview holds only
/// [`LocalSaveSelection::save_token`].
#[derive(Clone)]
pub struct SaveTarget {
    path: PathBuf,
    file_name: String,
    expires_at_ms: u128,
}

impl SaveTarget {
    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    pub fn file_name(&self) -> &str {
        &self.file_name
    }
}

impl std::fmt::Debug for SaveTarget {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Deliberately omits `path`: Debug output can reach logs and panics.
        formatter
            .debug_struct("SaveTarget")
            .field("file_name", &self.file_name)
            .finish_non_exhaustive()
    }
}

/// Native save-dialog selections, keyed by their opaque token.
#[derive(Default)]
pub struct LocalSaveTargets {
    entries: HashMap<String, SaveTarget>,
}

impl LocalSaveTargets {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a selection and returns what the UI may display.
    pub fn insert(&mut self, path: PathBuf, file_name: String) -> LocalSaveSelection {
        self.prune();
        let token = uuid::Uuid::new_v4().to_string();
        self.entries.insert(
            token.clone(),
            SaveTarget {
                path,
                file_name: file_name.clone(),
                expires_at_ms: crate::ssh::now_millis() + TOKEN_TTL.as_millis(),
            },
        );
        LocalSaveSelection {
            save_token: token,
            file_name,
        }
    }

    /// Consumes a token. Single use, exactly like [`LocalFiles::take`].
    pub fn take(&mut self, token: &str) -> Result<SaveTarget, CommandError> {
        self.prune();
        let Some(target) = self.entries.remove(token) else {
            return Err(
                CommandError::invalid_argument("保存位置已失效，请重新选择。")
                    .with_field("saveToken"),
            );
        };
        Ok(target)
    }

    fn prune(&mut self) {
        let now = crate::ssh::now_millis();
        self.entries.retain(|_, target| target.expires_at_ms > now);
    }
}

/// One in-flight transfer, keyed by session id (upload or download).
pub struct ActiveTransfer {
    #[allow(dead_code)] // Kept for debugging; the task reads the flag, not the id.
    pub transfer_id: String,
    cancelled: Arc<std::sync::atomic::AtomicBool>,
}

impl ActiveTransfer {
    pub fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Release);
    }
}

/// Tracks which sessions have a transfer and how to cancel it.
#[derive(Default)]
pub struct TransferRegistry {
    active: HashMap<String, ActiveTransfer>,
    by_transfer: HashMap<String, String>,
}

impl TransferRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Claims the session slot. Returns `transferBusy` when one is running.
    pub fn begin(
        &mut self,
        session_id: &str,
        transfer_id: &str,
    ) -> Result<ActiveTransferHandle, CommandError> {
        if self.active.contains_key(session_id) {
            return Err(CommandError::new(
                ErrorCode::TransferBusy,
                "该会话已有进行中的文件传输，请等待或先取消。",
            ));
        }
        let handle = ActiveTransferHandle {
            transfer_id: transfer_id.to_string(),
            cancelled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };
        self.active.insert(
            session_id.to_string(),
            ActiveTransfer {
                transfer_id: transfer_id.to_string(),
                cancelled: Arc::clone(&handle.cancelled),
            },
        );
        self.by_transfer
            .insert(transfer_id.to_string(), session_id.to_string());
        Ok(handle)
    }

    /// Releases the slot. Idempotent: the transfer task and a session close may
    /// both call it.
    pub fn finish(&mut self, session_id: &str, transfer_id: &str) {
        let matches = self
            .active
            .get(session_id)
            .map(|transfer| transfer.transfer_id == transfer_id)
            .unwrap_or(false);
        if matches {
            self.active.remove(session_id);
        }
        self.by_transfer.remove(transfer_id);
    }

    /// Cancels one transfer by id. Unknown ids are not an error (§6.7).
    pub fn cancel(&mut self, transfer_id: &str) {
        if let Some(session_id) = self.by_transfer.get(transfer_id) {
            if let Some(transfer) = self.active.get(session_id) {
                transfer.cancel();
            }
        }
    }

    /// Cancels everything for a session (close / reconnect / disconnect).
    pub fn cancel_session(&mut self, session_id: &str) {
        if let Some(transfer) = self.active.get(session_id) {
            transfer.cancel();
        }
    }
}

/// Flags a session's transfer while tolerating a poisoned registry.
///
/// Session retirement must always proceed: failing to set the flag can at worst
/// turn a `cancelled` outcome into a later `failed`, never a false success. So a
/// poisoned mutex is logged and ignored instead of aborting close/reconnect.
pub fn cancel_session_transfer(registry: &Mutex<TransferRegistry>, session_id: &str) {
    match registry.lock() {
        Ok(mut transfers) => transfers.cancel_session(session_id),
        Err(_) => tracing::warn!(
            session_id = %session_id,
            "transfer registry is poisoned; the session's transfer could not be flagged"
        ),
    }
}

/// Handle held by the background task so cancellation from IPC is visible.
#[derive(Debug)]
pub struct ActiveTransferHandle {
    pub transfer_id: String,
    cancelled: Arc<std::sync::atomic::AtomicBool>,
}

impl ActiveTransferHandle {
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::Acquire)
    }
}

/// Opens the `sftp` subsystem on the session's live transport.
///
/// The SSH session is shared with the PTY and the AI exec channel (§6.3): this
/// opens one more channel on the same connection and does not authenticate
/// again. A server that refuses the subsystem is `sftpUnavailable`, which is not
/// retryable.
pub async fn open_subsystem(
    handle: &russh::client::Handle<crate::ssh::ClientHandler>,
) -> Result<SftpSession, CommandError> {
    let channel = handle.channel_open_session().await.map_err(|_| {
        CommandError::new(ErrorCode::SftpUnavailable, "服务器拒绝打开文件传输通道。")
    })?;

    if channel
        .request_subsystem(true, "sftp".to_string())
        .await
        .is_err()
    {
        let _ = channel.close().await;
        return Err(CommandError::new(
            ErrorCode::SftpUnavailable,
            "该服务器未启用 SFTP 子系统，无法传输文件。",
        ));
    }

    SftpSession::new(channel.into_stream()).await.map_err(|_| {
        CommandError::new(
            ErrorCode::SftpUnavailable,
            "SFTP 子系统没有完成握手，无法传输文件。",
        )
    })
}

/// Normalises the remote path against the server-reported home directory.
///
/// The home comes from `realpath(".")`, never from the webview. A failure to
/// resolve it is reported before any write is attempted, so `~/x` cannot
/// silently land in `/x`.
pub async fn normalise_remote_path(
    sftp: &SftpSession,
    remote_path: &str,
) -> Result<String, CommandError> {
    validate_remote_path(remote_path)?;
    if !remote_path.starts_with("~/") {
        return Ok(remote_path.to_string());
    }
    let home = sftp.canonicalize(".").await.map_err(|_| {
        CommandError::new(
            ErrorCode::RemotePathDenied,
            "无法确定远端家目录，请改用绝对路径。",
        )
    })?;
    // `SftpString` is `String` unless the crate's `raw-string` feature is on, so
    // the resolved home is already UTF-8 here.
    Ok(resolve_home_relative(&home, remote_path))
}

/// Resolves a directory path against the server home and canonicalises it.
///
/// `realpath` is the authority: the webview's string is never trusted as an
/// already-normalised path, and a failure is reported before listing.
pub async fn normalise_remote_dir(sftp: &SftpSession, path: &str) -> Result<String, CommandError> {
    validate_remote_dir_path(path)?;
    let resolved = if path == "~" || path.starts_with("~/") {
        let home = sftp.canonicalize(".").await.map_err(|_| {
            CommandError::new(
                ErrorCode::RemotePathDenied,
                "无法确定远端家目录，请改用绝对路径。",
            )
        })?;
        resolve_directory_path(&home, path)
    } else {
        path.to_string()
    };
    sftp.canonicalize(&resolved)
        .await
        .map_err(|_| CommandError::new(ErrorCode::RemotePathDenied, "远端目录不存在或不可访问。"))
}

fn entry_kind(metadata: &Metadata) -> RemoteEntryKind {
    match metadata.file_type() {
        FileType::Dir => RemoteEntryKind::Directory,
        FileType::File => RemoteEntryKind::File,
        FileType::Symlink => RemoteEntryKind::Symlink,
        FileType::Other => RemoteEntryKind::Other,
    }
}

/// Lists one remote directory (`contract.md` v1.8 §6.8).
///
/// Only metadata is returned; file contents never cross this boundary. Entries
/// whose names could escape the directory are skipped, and the list is capped
/// at [`MAX_DIR_ENTRIES`] with `truncated` telling the UI there is more.
pub async fn list_directory(
    sftp: &SftpSession,
    session_id: &str,
    path: &str,
) -> Result<RemoteDirListing, CommandError> {
    let canonical = normalise_remote_dir(sftp, path).await?;
    let metadata = sftp.metadata(&canonical).await.map_err(|_| {
        CommandError::new(
            ErrorCode::RemotePathDenied,
            "远端路径不存在、不可访问或不是目录。",
        )
    })?;
    if !metadata.is_dir() {
        return Err(CommandError::new(
            ErrorCode::RemotePathDenied,
            "远端路径不是目录。",
        ));
    }

    let read_dir = sftp.read_dir(&canonical).await.map_err(|_| {
        CommandError::new(ErrorCode::RemotePathDenied, "远端目录不存在或不可访问。")
    })?;

    let mut entries = Vec::new();
    let mut truncated = false;
    for entry in read_dir {
        let name = entry.file_name();
        if !is_safe_entry_name(&name) {
            continue;
        }
        if entries.len() >= MAX_DIR_ENTRIES {
            truncated = true;
            break;
        }
        let metadata = entry.metadata();
        let kind = entry_kind(&metadata);
        entries.push(RemoteDirEntry {
            path: join_remote_child(&canonical, &name),
            name,
            kind,
            size_bytes: if kind == RemoteEntryKind::File {
                metadata.size
            } else {
                None
            },
            modified_at: metadata
                .mtime
                .map(|seconds| crate::storage::rfc3339_from_unix_seconds(u64::from(seconds))),
        });
    }

    entries.sort_by(|left, right| {
        // Directories first (contract v1.8 §5.6), then names case-insensitively.
        let left_dir = left.kind == RemoteEntryKind::Directory;
        let right_dir = right.kind == RemoteEntryKind::Directory;
        right_dir
            .cmp(&left_dir)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
            .then_with(|| left.name.cmp(&right.name))
    });

    Ok(RemoteDirListing {
        session_id: session_id.to_string(),
        parent_path: remote_parent(&canonical),
        path: canonical,
        entries,
        truncated,
    })
}

/// True when the remote path already exists (file, directory or link).
async fn remote_exists(sftp: &SftpSession, path: &str) -> bool {
    sftp.try_exists(path).await.unwrap_or(false)
}

/// Opens the destination with the contract's overwrite rule.
///
/// `EXCLUDE` is the non-overwriting create: the server rejects an existing file
/// instead of truncating it, which is what makes "did it exist?" a decision the
/// server enforces rather than a check-then-write race.
///
/// `existed_before` comes from the caller's pre-check and only affects the error
/// wording: SFTPv3 reports "already exists" and "no such directory" with the
/// same generic failure status. The write itself is still decided by the server.
async fn open_destination(
    sftp: &SftpSession,
    path: &str,
    overwrite: bool,
    existed_before: bool,
) -> Result<russh_sftp::client::fs::File, CommandError> {
    let flags = if overwrite {
        OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE
    } else {
        OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE
    };
    sftp.open_with_flags(path, flags).await.map_err(|error| {
        use russh_sftp::client::error::Error as SftpError;
        use russh_sftp::protocol::StatusCode;
        match &error {
            SftpError::Status(status) if status.status_code == StatusCode::PermissionDenied => {
                CommandError::new(
                    ErrorCode::RemotePathDenied,
                    "远端拒绝写入该路径，请检查目录权限。",
                )
            }
            SftpError::Status(_) if existed_before && !overwrite => CommandError::new(
                ErrorCode::Conflict,
                "远端已存在同名文件；确认覆盖后才能写入。",
            ),
            SftpError::Status(_) => CommandError::new(
                ErrorCode::RemotePathDenied,
                "无法在远端创建目标文件，请检查目录是否存在及写入权限。",
            ),
            _ => CommandError::new(
                ErrorCode::SftpUnavailable,
                "文件传输通道已中断，传输未完成。",
            ),
        }
    })
}

/// Emits progress at a bounded rate, and the exactly-one `finished` event.
struct ProgressEmitter {
    channel: Channel<UploadEvent>,
    transfer_id: String,
    seq: u32,
    last_bytes: u64,
    last_at: Instant,
    finished: bool,
}

impl ProgressEmitter {
    fn new(channel: Channel<UploadEvent>, transfer_id: String) -> Self {
        Self {
            channel,
            transfer_id,
            seq: 0,
            last_bytes: 0,
            last_at: Instant::now(),
            finished: false,
        }
    }

    fn next_seq(&mut self) -> u32 {
        self.seq = self.seq.saturating_add(1);
        self.seq
    }

    fn started(&mut self, remote_path: &str, size_bytes: u64) -> Result<(), CommandError> {
        let seq = self.next_seq();
        self.send(UploadEvent::Started {
            transfer_id: self.transfer_id.clone(),
            seq,
            at: crate::storage::now_rfc3339_millis(),
            remote_path: remote_path.to_string(),
            size_bytes,
        })
    }

    /// Records the new cumulative total, emitting only when a threshold is met.
    fn record(&mut self, transferred: u64) -> Result<(), CommandError> {
        let grew = transferred.saturating_sub(self.last_bytes);
        if grew < PROGRESS_BYTES && self.last_at.elapsed() < PROGRESS_INTERVAL {
            return Ok(());
        }
        self.last_bytes = transferred;
        self.last_at = Instant::now();
        let seq = self.next_seq();
        self.send(UploadEvent::Progress {
            transfer_id: self.transfer_id.clone(),
            seq,
            at: crate::storage::now_rfc3339_millis(),
            transferred_bytes: transferred,
        })
    }

    /// Sends the single terminal event. Returns false when it was already sent,
    /// so a double call cannot produce two `finished` events.
    fn finish(
        &mut self,
        outcome: UploadOutcome,
        transferred: u64,
        error: Option<CommandError>,
    ) -> bool {
        if self.finished {
            return false;
        }
        self.finished = true;
        let seq = self.next_seq();
        // A send failure here means the webview is gone; there is nobody left to
        // tell, and the caller has already stopped the transfer.
        let _ = self.send(UploadEvent::Finished {
            transfer_id: self.transfer_id.clone(),
            seq,
            at: crate::storage::now_rfc3339_millis(),
            outcome,
            transferred_bytes: transferred,
            error,
        });
        true
    }

    fn send(&self, event: UploadEvent) -> Result<(), CommandError> {
        self.channel.send(event).map_err(|_| {
            CommandError::new(ErrorCode::Unavailable, "上传进度通道已关闭，传输已停止。")
        })
    }
}

/// Result of one upload attempt, before the caller writes audit rows.
pub struct UploadReport {
    #[allow(dead_code)] // Reported on the `finished` event, not by the caller.
    pub transferred_bytes: u64,
    pub outcome: UploadOutcome,
    pub duration_ms: u32,
    /// The failure to report when the attempt did not complete.
    pub error: Option<CommandError>,
}

/// Copies `file` to `remote_path` over an already-open SFTP session.
///
/// The caller owns the session slot, the audit rows and the cancellation flag.
/// This function only moves bytes and reports progress; every early exit leaves
/// `finished` sent exactly once.
#[allow(clippy::too_many_arguments)]
pub async fn run_upload(
    sftp: &SftpSession,
    file: &PickedFile,
    remote_path: &str,
    overwrite: bool,
    progress: Channel<UploadEvent>,
    transfer_id: &str,
    handle: &ActiveTransferHandle,
) -> UploadReport {
    let started = Instant::now();
    let mut emitter = ProgressEmitter::new(progress, transfer_id.to_string());
    let mut transferred: u64 = 0;

    // The `started` event is the first thing the UI sees; a dead channel here
    // means nobody is listening, so nothing is written.
    if let Err(error) = emitter.started(remote_path, file.size_bytes()) {
        return UploadReport {
            transferred_bytes: 0,
            outcome: UploadOutcome::Failed,
            duration_ms: elapsed_ms(started),
            error: Some(error),
        };
    }

    // Pre-check for the explicit conflict message. `EXCLUDE` below is still the
    // authority: this check only turns a server failure into a precise reason.
    let existed_before = remote_exists(sftp, remote_path).await;
    if !overwrite && existed_before {
        let error = CommandError::new(
            ErrorCode::Conflict,
            "远端已存在同名文件；确认覆盖后才能写入。",
        );
        emitter.finish(UploadOutcome::Failed, 0, Some(error.clone()));
        return UploadReport {
            transferred_bytes: 0,
            outcome: UploadOutcome::Failed,
            duration_ms: elapsed_ms(started),
            error: Some(error),
        };
    }

    let mut destination = match open_destination(sftp, remote_path, overwrite, existed_before).await
    {
        Ok(file) => file,
        Err(error) => {
            emitter.finish(UploadOutcome::Failed, 0, Some(error.clone()));
            return UploadReport {
                transferred_bytes: 0,
                outcome: UploadOutcome::Failed,
                duration_ms: elapsed_ms(started),
                error: Some(error),
            };
        }
    };

    let mut source = match tokio::fs::File::open(file.path()).await {
        Ok(file) => file,
        Err(_) => {
            // Never include the path or OS error text: it exposes the local
            // filesystem layout (contract §3.1).
            let error =
                CommandError::new(ErrorCode::InvalidArgument, "无法读取所选文件，请重新选择。")
                    .with_field("localToken");
            emitter.finish(UploadOutcome::Failed, 0, Some(error.clone()));
            return UploadReport {
                transferred_bytes: 0,
                outcome: UploadOutcome::Failed,
                duration_ms: elapsed_ms(started),
                error: Some(error),
            };
        }
    };

    let mut buffer = vec![0u8; CHUNK_BYTES];
    let mut failure: Option<(UploadOutcome, CommandError)> = None;

    loop {
        if handle.is_cancelled() {
            failure = Some((UploadOutcome::Cancelled, cancelled_error()));
            break;
        }

        let read = match tokio::io::AsyncReadExt::read(&mut source, &mut buffer).await {
            Ok(read) => read,
            Err(_) => {
                failure = Some((
                    UploadOutcome::Failed,
                    CommandError::new(ErrorCode::Internal, "读取本地文件时出错，传输已中止。"),
                ));
                break;
            }
        };
        if read == 0 {
            break;
        }

        if destination.write_all(&buffer[..read]).await.is_err() {
            failure = Some((
                UploadOutcome::Failed,
                CommandError::new(
                    ErrorCode::RemotePathDenied,
                    "写入远端文件失败，传输已中止。",
                ),
            ));
            break;
        }
        transferred = transferred.saturating_add(read as u64);

        // A dead progress channel is a dead webview: stop instead of pushing the
        // rest of the file to nobody.
        if let Err(error) = emitter.record(transferred) {
            failure = Some((UploadOutcome::Failed, error));
            break;
        }
    }

    // `close` awaits pending writes and reports the server's verdict; skipping it
    // would hide write errors from the final event.
    let closed = destination.close().await;

    let (outcome, error) = match failure {
        Some((outcome, error)) => (outcome, Some(error)),
        None => match closed {
            Ok(()) => (UploadOutcome::Completed, None),
            Err(_) => (
                UploadOutcome::Failed,
                Some(CommandError::new(
                    ErrorCode::RemotePathDenied,
                    "远端没有确认文件写入，传输可能不完整。",
                )),
            ),
        },
    };

    emitter.finish(outcome, transferred, error.clone());

    UploadReport {
        transferred_bytes: transferred,
        outcome,
        duration_ms: elapsed_ms(started),
        error,
    }
}

/// Result of one download attempt, before the caller writes audit rows.
pub struct DownloadReport {
    #[allow(dead_code)] // Reported on the `finished` event, not by the caller.
    pub transferred_bytes: u64,
    pub outcome: DownloadOutcome,
    pub duration_ms: u32,
    /// The failure to report when the attempt did not complete.
    pub error: Option<CommandError>,
}

/// Emits download progress at a bounded rate, and the exactly-one `finished`.
struct DownloadEmitter {
    channel: Channel<DownloadEvent>,
    transfer_id: String,
    seq: u32,
    last_bytes: u64,
    last_at: Instant,
    finished: bool,
}

impl DownloadEmitter {
    fn new(channel: Channel<DownloadEvent>, transfer_id: String) -> Self {
        Self {
            channel,
            transfer_id,
            seq: 0,
            last_bytes: 0,
            last_at: Instant::now(),
            finished: false,
        }
    }

    fn next_seq(&mut self) -> u32 {
        self.seq = self.seq.saturating_add(1);
        self.seq
    }

    fn started(&mut self, remote_path: &str, size_bytes: u64) -> Result<(), CommandError> {
        let seq = self.next_seq();
        self.send(DownloadEvent::Started {
            transfer_id: self.transfer_id.clone(),
            seq,
            at: crate::storage::now_rfc3339_millis(),
            remote_path: remote_path.to_string(),
            size_bytes,
        })
    }

    fn record(&mut self, transferred: u64) -> Result<(), CommandError> {
        let grew = transferred.saturating_sub(self.last_bytes);
        if grew < PROGRESS_BYTES && self.last_at.elapsed() < PROGRESS_INTERVAL {
            return Ok(());
        }
        self.last_bytes = transferred;
        self.last_at = Instant::now();
        let seq = self.next_seq();
        self.send(DownloadEvent::Progress {
            transfer_id: self.transfer_id.clone(),
            seq,
            at: crate::storage::now_rfc3339_millis(),
            transferred_bytes: transferred,
        })
    }

    fn finish(
        &mut self,
        outcome: DownloadOutcome,
        transferred: u64,
        error: Option<CommandError>,
    ) -> bool {
        if self.finished {
            return false;
        }
        self.finished = true;
        let seq = self.next_seq();
        let _ = self.send(DownloadEvent::Finished {
            transfer_id: self.transfer_id.clone(),
            seq,
            at: crate::storage::now_rfc3339_millis(),
            outcome,
            transferred_bytes: transferred,
            error,
        });
        true
    }

    fn send(&self, event: DownloadEvent) -> Result<(), CommandError> {
        self.channel.send(event).map_err(|_| {
            CommandError::new(ErrorCode::Unavailable, "下载进度通道已关闭，传输已停止。")
        })
    }
}

/// Replaces `target` with `temp` after a complete download.
///
/// Unix renames over an existing file atomically. Windows refuses, so the old
/// target is removed first; this is the small non-atomic window described in
/// contract §6.8. It only happens after the new file is complete and synced.
async fn replace_target(temp: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    use std::io::ErrorKind;

    match tokio::fs::rename(temp, target).await {
        Ok(()) => Ok(()),
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::AlreadyExists | ErrorKind::PermissionDenied
            ) =>
        {
            tokio::fs::remove_file(target).await?;
            tokio::fs::rename(temp, target).await
        }
        Err(error) => Err(error),
    }
}

/// Copies `remote_path` into `target` over an already-open SFTP session.
///
/// The caller owns the session slot, the audit rows and the cancellation flag.
/// Every early exit deletes the temporary file, sends exactly one `finished`,
/// and leaves an existing target untouched.
#[allow(clippy::too_many_arguments)]
pub async fn run_download(
    sftp: &SftpSession,
    remote_path: &str,
    target: &std::path::Path,
    size_bytes: u64,
    progress: Channel<DownloadEvent>,
    transfer_id: &str,
    handle: &ActiveTransferHandle,
) -> DownloadReport {
    let started = Instant::now();
    let mut emitter = DownloadEmitter::new(progress, transfer_id.to_string());
    let mut transferred: u64 = 0;

    if let Err(error) = emitter.started(remote_path, size_bytes) {
        return DownloadReport {
            transferred_bytes: 0,
            outcome: DownloadOutcome::Failed,
            duration_ms: elapsed_ms(started),
            error: Some(error),
        };
    }

    let mut source = match sftp.open(remote_path).await {
        Ok(file) => file,
        Err(_) => {
            let error = CommandError::new(
                ErrorCode::RemotePathDenied,
                "无法读取远端文件，请检查路径与权限。",
            );
            emitter.finish(DownloadOutcome::Failed, 0, Some(error.clone()));
            return DownloadReport {
                transferred_bytes: 0,
                outcome: DownloadOutcome::Failed,
                duration_ms: elapsed_ms(started),
                error: Some(error),
            };
        }
    };

    let parent = target
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let temp_path = parent.join(format!(".signet-{transfer_id}.part"));
    let mut destination = match tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp_path)
        .await
    {
        Ok(file) => file,
        Err(_) => {
            let error = CommandError::new(
                ErrorCode::Unavailable,
                "无法在所选位置创建临时文件，请检查目录权限。",
            );
            let _ = source.close().await;
            emitter.finish(DownloadOutcome::Failed, 0, Some(error.clone()));
            return DownloadReport {
                transferred_bytes: 0,
                outcome: DownloadOutcome::Failed,
                duration_ms: elapsed_ms(started),
                error: Some(error),
            };
        }
    };

    let mut buffer = vec![0u8; CHUNK_BYTES];
    let mut failure: Option<(DownloadOutcome, CommandError)> = None;

    loop {
        if handle.is_cancelled() {
            failure = Some((DownloadOutcome::Cancelled, cancelled_download_error()));
            break;
        }

        let read = match source.read(&mut buffer).await {
            Ok(read) => read,
            Err(_) => {
                failure = Some((
                    DownloadOutcome::Failed,
                    CommandError::new(ErrorCode::SftpUnavailable, "远端读取中断，下载未完成。"),
                ));
                break;
            }
        };
        if read == 0 {
            break;
        }

        if destination.write_all(&buffer[..read]).await.is_err() {
            failure = Some((
                DownloadOutcome::Failed,
                CommandError::new(ErrorCode::Unavailable, "写入所选位置失败，下载已中止。"),
            ));
            break;
        }
        transferred = transferred.saturating_add(read as u64);

        if let Err(error) = emitter.record(transferred) {
            failure = Some((DownloadOutcome::Failed, error));
            break;
        }
    }

    // The target is only touched after every byte arrived and the local file is
    // safely on disk. A failure here must not leave a half-written target.
    if failure.is_none() && destination.sync_all().await.is_err() {
        failure = Some((
            DownloadOutcome::Failed,
            CommandError::new(ErrorCode::Unavailable, "写入所选位置失败，下载未完成。"),
        ));
    }
    drop(destination);
    let _ = source.close().await;

    match failure {
        Some((outcome, error)) => {
            let _ = tokio::fs::remove_file(&temp_path).await;
            emitter.finish(outcome, transferred, Some(error.clone()));
            DownloadReport {
                transferred_bytes: transferred,
                outcome,
                duration_ms: elapsed_ms(started),
                error: Some(error),
            }
        }
        None => match replace_target(&temp_path, target).await {
            Ok(()) => {
                emitter.finish(DownloadOutcome::Completed, transferred, None);
                DownloadReport {
                    transferred_bytes: transferred,
                    outcome: DownloadOutcome::Completed,
                    duration_ms: elapsed_ms(started),
                    error: None,
                }
            }
            Err(_) => {
                let _ = tokio::fs::remove_file(&temp_path).await;
                let error =
                    CommandError::new(ErrorCode::Unavailable, "无法替换目标文件，下载未完成。");
                emitter.finish(DownloadOutcome::Failed, transferred, Some(error.clone()));
                DownloadReport {
                    transferred_bytes: transferred,
                    outcome: DownloadOutcome::Failed,
                    duration_ms: elapsed_ms(started),
                    error: Some(error),
                }
            }
        },
    }
}

/// Reports a download failure that happened before [`run_download`] could start.
pub fn fail_before_download(
    progress: Channel<DownloadEvent>,
    transfer_id: &str,
    remote_path: &str,
    error: CommandError,
    outcome: DownloadOutcome,
) {
    let mut emitter = DownloadEmitter::new(progress, transfer_id.to_string());
    // No metadata was read, so the start snapshot is unknown.
    let _ = emitter.started(remote_path, 0);
    emitter.finish(outcome, 0, Some(error));
}

/// The single download cancellation error, shared by the loop and the prelude.
pub fn cancelled_download_error() -> CommandError {
    CommandError::new(ErrorCode::Cancelled, "下载已取消，目标文件未被修改。")
}

/// Describes a download for logs without the local path.
pub fn describe_download(info: &DownloadInfo) -> String {
    format!(
        "{} -> {}",
        crate::audit::redact::redact_command(&info.remote_path),
        info.file_name
    )
}

/// Reports a failure that happened before [`run_upload`] could start.
///
/// The channel contract (§8.3) requires `started` to be the first event and
/// exactly one `finished` to close the transfer. A pre-check failure (refused
/// SFTP subsystem, unresolvable `~/`) would otherwise leave the UI stuck on
/// "uploading" with no terminal event, so this emits both.
///
/// `outcome` is `Cancelled` when the session was retired while the prelude was
/// still running: a deliberate close must not be reported as an incidental
/// failure (§5.6).
pub fn fail_before_transfer(
    progress: Channel<UploadEvent>,
    transfer_id: &str,
    remote_path: &str,
    size_bytes: u64,
    error: CommandError,
    outcome: UploadOutcome,
) {
    let mut emitter = ProgressEmitter::new(progress, transfer_id.to_string());
    let _ = emitter.started(remote_path, size_bytes);
    emitter.finish(outcome, 0, Some(error));
}

/// The single cancellation error, shared by the transfer loop and the prelude.
pub fn cancelled_error() -> CommandError {
    CommandError::new(ErrorCode::Cancelled, "上传已取消，远端可能留下部分文件。")
}

fn elapsed_ms(started: Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}

/// One live SSH transport, as transfer tasks need it.
pub type Transport = Arc<tokio::sync::Mutex<russh::client::Handle<crate::ssh::ClientHandler>>>;

/// Fetches the transport handle for a connected session.
pub fn transport_for(
    sessions: &std::sync::Mutex<crate::ssh::SessionRegistry>,
    session_id: &str,
) -> Result<Transport, CommandError> {
    let Ok(registry) = sessions.lock() else {
        return Err(CommandError::internal("会话状态当前不可用。"));
    };
    let Some(session) = registry.get(session_id) else {
        return Err(CommandError::new(
            ErrorCode::NotConnected,
            "该会话不存在或已断开。",
        ));
    };
    if session.state != crate::types::sessions::SessionState::Connected {
        return Err(CommandError::new(
            ErrorCode::NotConnected,
            "SSH 会话已断开，无法传输文件。",
        ));
    }
    Ok(Arc::clone(&session.handle))
}

/// Describes an upload for logs without the local path.
pub fn describe(info: &UploadInfo) -> String {
    format!(
        "{} -> {}",
        info.file_name,
        crate::audit::redact::redact_command(&info.remote_path)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn selection(name: &str) -> LocalFileSelection {
        let mut files = LocalFiles::new();
        files.insert(PathBuf::from("/tmp/hidden-source"), name.to_string(), 128)
    }

    #[test]
    fn a_picked_file_is_displayed_by_base_name_only() {
        let selection = selection("app.log");
        assert_eq!(selection.file_name, "app.log");
        assert_eq!(selection.size_bytes, 128);
        assert!(!selection.local_token.is_empty());
        // The type has no local path field at all; this is the security property.
        let json = serde_json::to_string(&selection).unwrap();
        assert!(!json.contains("/tmp"));
    }

    #[test]
    fn a_token_is_single_use() {
        let mut files = LocalFiles::new();
        let selection = files.insert(PathBuf::from("/tmp/hidden-source"), "app.log".into(), 128);

        assert!(files.take(&selection.local_token).is_ok());
        let error = files
            .take(&selection.local_token)
            .expect_err("replay must fail");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn an_expired_token_is_rejected() {
        let mut files = LocalFiles::new();
        let selection = files.insert(PathBuf::from("/tmp/hidden-source"), "app.log".into(), 1);
        // Backdate the stored entry instead of sleeping for the whole TTL.
        files.entries.insert(
            selection.local_token.clone(),
            PickedFile {
                path: PathBuf::from("/tmp/hidden-source"),
                file_name: "app.log".into(),
                size_bytes: 1,
                expires_at_ms: crate::ssh::now_millis().saturating_sub(1),
            },
        );
        let error = files
            .take(&selection.local_token)
            .expect_err("expired token");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn an_unknown_token_is_rejected_without_leaking_reasons() {
        let mut files = LocalFiles::new();
        let error = files.take("not-a-token").expect_err("unknown token");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
        assert!(!error.message.contains("not-a-token"));
    }

    #[test]
    fn debug_output_never_contains_the_local_path() {
        let file = PickedFile {
            path: PathBuf::from("C:/Users/secret/project/app.log"),
            file_name: "app.log".into(),
            size_bytes: 12,
            expires_at_ms: 0,
        };
        let text = format!("{file:?}");
        assert!(!text.contains("secret"));
        assert!(!text.contains("C:"));
        assert!(text.contains("app.log"));
    }

    #[test]
    fn only_one_transfer_per_session_can_start() {
        let mut registry = TransferRegistry::new();
        let handle = registry.begin("s1", "t1").expect("first transfer");

        let error = registry.begin("s1", "t2").expect_err("second transfer");
        assert_eq!(error.code, ErrorCode::TransferBusy);
        assert!(!handle.is_cancelled());

        registry.finish("s1", "t1");
        assert!(registry.begin("s1", "t2").is_ok(), "slot must be reusable");
    }

    #[test]
    fn different_sessions_transfer_independently() {
        let mut registry = TransferRegistry::new();
        assert!(registry.begin("s1", "t1").is_ok());
        assert!(registry.begin("s2", "t2").is_ok());
    }

    #[test]
    fn cancelling_by_transfer_id_flags_the_task() {
        let mut registry = TransferRegistry::new();
        let handle = registry.begin("s1", "t1").expect("begin");
        registry.cancel("t1");
        assert!(handle.is_cancelled());

        // Unknown ids are not an error (§6.7).
        registry.cancel("missing");
    }

    #[test]
    fn cancelling_a_session_flags_its_transfer() {
        let mut registry = TransferRegistry::new();
        let handle = registry.begin("s1", "t1").expect("begin");
        registry.cancel_session("s1");
        assert!(handle.is_cancelled());
        registry.cancel_session("other");
    }

    #[test]
    fn the_retirement_helper_flags_a_transfer_under_the_real_lock() {
        let registry = Mutex::new(TransferRegistry::new());
        let handle = registry
            .lock()
            .expect("registry")
            .begin("s1", "t1")
            .expect("begin");

        cancel_session_transfer(&registry, "s1");

        assert!(handle.is_cancelled());
    }

    #[test]
    fn finishing_a_retired_transfer_does_not_clear_a_newer_one() {
        let mut registry = TransferRegistry::new();
        registry.begin("s1", "t1").expect("begin");
        registry.finish("s1", "t1");
        let newer = registry.begin("s1", "t2").expect("begin again");

        // A late `finish` from the old task must not free the new slot.
        registry.finish("s1", "t1");
        assert!(registry.begin("s1", "t3").is_err());
        registry.cancel_session("s1");
        assert!(newer.is_cancelled());
    }

    #[test]
    fn the_transfer_id_is_stable_for_the_lifetime_of_a_handle() {
        let mut registry = TransferRegistry::new();
        let handle = registry.begin("s1", "t1").expect("begin");
        assert_eq!(handle.transfer_id, "t1");
        assert!(!handle.is_cancelled());
        assert_eq!(
            registry
                .active
                .get("s1")
                .map(|transfer| transfer.transfer_id.as_str()),
            Some("t1")
        );
    }

    #[test]
    fn a_cancelled_handle_sets_the_flag_for_observers() {
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let handle = ActiveTransferHandle {
            transfer_id: "t1".into(),
            cancelled: Arc::clone(&flag),
        };
        assert!(!handle.is_cancelled());
        flag.store(true, Ordering::Release);
        assert!(handle.is_cancelled());
    }

    #[test]
    fn describe_redacts_the_remote_path() {
        let info = UploadInfo {
            transfer_id: "t1".into(),
            session_id: "s1".into(),
            remote_path: "/tmp/token=abcdef0123456789abcdef/app.log".into(),
            file_name: "app.log".into(),
            size_bytes: 1,
            started_at: "2026-12-05T00:00:00.000Z".into(),
        };
        let text = describe(&info);
        assert!(text.contains("app.log"));
        assert!(!text.contains("abcdef0123456789abcdef"));
    }

    // --- real SFTP protocol over an in-memory server ------------------------

    use std::collections::HashMap;
    use std::sync::Mutex;
    use tauri::ipc::InvokeResponseBody;

    use russh_sftp::protocol::{
        Attrs, File, FileAttributes, FileMode, FileType, Handle as SftpHandlePacket, Name, Status,
        StatusCode,
    };
    use russh_sftp::server::{Handler as ServerHandler, StatusReply};

    /// Minimal SFTP server: enough of the protocol for upload, download and
    /// directory listing, plus `stat` for the existence pre-check.
    ///
    /// Using the real protocol (not a stub of `SftpSession`) is what makes these
    /// tests prove bytes actually move in the right direction.
    type MemoryFiles = Arc<Mutex<HashMap<String, Vec<u8>>>>;
    type MemoryDirs = Arc<Mutex<HashMap<String, Vec<(String, FileAttributes)>>>>;

    enum MemoryHandle {
        File(String),
        Directory(Option<Vec<(String, FileAttributes)>>),
    }

    #[derive(Default)]
    struct MemorySftp {
        files: MemoryFiles,
        dirs: MemoryDirs,
        handles: Arc<Mutex<HashMap<Vec<u8>, MemoryHandle>>>,
        counter: Arc<Mutex<u64>>,
    }

    impl ServerHandler for MemorySftp {
        type Error = StatusReply;

        fn unimplemented(&self) -> StatusReply {
            StatusReply::new(StatusCode::OpUnsupported)
        }

        async fn open(
            &mut self,
            id: u32,
            filename: String,
            pflags: russh_sftp::protocol::OpenFlags,
            _attrs: FileAttributes,
        ) -> Result<SftpHandlePacket, StatusReply> {
            use russh_sftp::protocol::OpenFlags;
            let mut files = self.files.lock().unwrap();
            let exists = files.contains_key(&filename);
            if exists && pflags.contains(OpenFlags::EXCLUDE) {
                return Err(StatusReply::new(StatusCode::Failure));
            }
            if !exists && !pflags.contains(OpenFlags::CREATE) {
                return Err(StatusReply::new(StatusCode::NoSuchFile));
            }
            if pflags.contains(OpenFlags::TRUNCATE) || !exists {
                files.insert(filename.clone(), Vec::new());
            }
            let handle = next_handle(&self.counter);
            self.handles
                .lock()
                .unwrap()
                .insert(handle.clone(), MemoryHandle::File(filename));
            Ok(SftpHandlePacket {
                id,
                handle: handle.into(),
            })
        }

        async fn write(
            &mut self,
            id: u32,
            handle: russh_sftp::protocol::SftpHandle,
            offset: u64,
            data: Vec<u8>,
        ) -> Result<Status, StatusReply> {
            let path = {
                let handles = self.handles.lock().unwrap();
                match handles.get(handle.as_bytes()) {
                    Some(MemoryHandle::File(path)) => path.clone(),
                    _ => return Err(StatusReply::new(StatusCode::Failure)),
                }
            };
            let mut files = self.files.lock().unwrap();
            let buffer = files
                .get_mut(&path)
                .ok_or_else(|| StatusReply::new(StatusCode::Failure))?;
            let start = offset as usize;
            if buffer.len() < start + data.len() {
                buffer.resize(start + data.len(), 0);
            }
            buffer[start..start + data.len()].copy_from_slice(&data);
            Ok(ok_status(id))
        }

        async fn close(
            &mut self,
            id: u32,
            handle: russh_sftp::protocol::SftpHandle,
        ) -> Result<Status, StatusReply> {
            self.handles.lock().unwrap().remove(handle.as_bytes());
            Ok(ok_status(id))
        }

        async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, StatusReply> {
            if let Some(entries) = self.dirs.lock().unwrap().get(&path) {
                return Ok(Attrs {
                    id,
                    attrs: memory_attrs(
                        FileType::Dir,
                        Some(entries.len() as u64),
                        Some(1_700_000_000),
                    ),
                });
            }
            let files = self.files.lock().unwrap();
            let Some(bytes) = files.get(&path) else {
                return Err(StatusReply::new(StatusCode::NoSuchFile));
            };
            Ok(Attrs {
                id,
                attrs: memory_attrs(FileType::File, Some(bytes.len() as u64), None),
            })
        }

        async fn read(
            &mut self,
            id: u32,
            handle: russh_sftp::protocol::SftpHandle,
            offset: u64,
            len: u32,
        ) -> Result<russh_sftp::protocol::Data, StatusReply> {
            let path = {
                let handles = self.handles.lock().unwrap();
                match handles.get(handle.as_bytes()) {
                    Some(MemoryHandle::File(path)) => path.clone(),
                    _ => return Err(StatusReply::new(StatusCode::Failure)),
                }
            };
            let files = self.files.lock().unwrap();
            let bytes = files
                .get(&path)
                .ok_or_else(|| StatusReply::new(StatusCode::NoSuchFile))?;
            let start = offset as usize;
            if start >= bytes.len() {
                return Err(StatusReply::new(StatusCode::Eof));
            }
            let end = start.saturating_add(len as usize).min(bytes.len());
            Ok(russh_sftp::protocol::Data {
                id,
                data: bytes[start..end].to_vec(),
            })
        }

        async fn opendir(
            &mut self,
            id: u32,
            path: russh_sftp::protocol::SftpString,
        ) -> Result<SftpHandlePacket, StatusReply> {
            let entries = self
                .dirs
                .lock()
                .unwrap()
                .get(path.as_str())
                .cloned()
                .ok_or_else(|| StatusReply::new(StatusCode::NoSuchFile))?;
            let handle = next_handle(&self.counter);
            self.handles
                .lock()
                .unwrap()
                .insert(handle.clone(), MemoryHandle::Directory(Some(entries)));
            Ok(SftpHandlePacket {
                id,
                handle: handle.into(),
            })
        }

        async fn readdir(
            &mut self,
            id: u32,
            handle: russh_sftp::protocol::SftpHandle,
        ) -> Result<Name, StatusReply> {
            let mut handles = self.handles.lock().unwrap();
            let slot = match handles.get_mut(handle.as_bytes()) {
                Some(MemoryHandle::Directory(slot)) => slot,
                _ => return Err(StatusReply::new(StatusCode::Failure)),
            };
            match slot.take() {
                // One batch, then EOF: the client reads until the server says
                // there is nothing left.
                Some(entries) => Ok(Name {
                    id,
                    files: entries
                        .into_iter()
                        .map(|(name, attrs)| File::new(name, attrs))
                        .collect(),
                }),
                None => Err(StatusReply::new(StatusCode::Eof)),
            }
        }

        async fn realpath(&mut self, id: u32, path: String) -> Result<Name, StatusReply> {
            Ok(Name {
                id,
                files: vec![File::dummy(path)],
            })
        }
    }

    fn next_handle(counter: &Mutex<u64>) -> Vec<u8> {
        let mut counter = counter.lock().unwrap();
        *counter += 1;
        format!("h{}", *counter).into_bytes()
    }

    /// File attributes with the type bits `file_type()` reads and an optional
    /// mtime, so listing tests exercise the same path as a real server.
    fn memory_attrs(kind: FileType, size: Option<u64>, mtime: Option<u32>) -> FileAttributes {
        let mode = match kind {
            FileType::Dir => FileMode::DIR,
            FileType::File => FileMode::REG,
            FileType::Symlink => FileMode::LNK,
            FileType::Other => FileMode::NAM,
        };
        FileAttributes {
            size,
            permissions: Some(mode.bits()),
            mtime,
            ..FileAttributes::default()
        }
    }

    fn ok_status(id: u32) -> Status {
        Status {
            id,
            status_code: StatusCode::Ok,
            error_message: "Ok".to_string(),
            language_tag: "en-US".to_string(),
        }
    }

    /// Builds an SFTP client session backed by [`MemorySftp`].
    async fn memory_sftp() -> (SftpSession, MemoryFiles) {
        let server = MemorySftp::default();
        let files = Arc::clone(&server.files);
        let (client, server_side) = tokio::io::duplex(1024 * 1024);
        tokio::spawn(async move {
            russh_sftp::server::run(server_side, server).await;
        });
        let session = SftpSession::new(client).await.expect("sftp handshake");
        (session, files)
    }

    async fn memory_sftp_with_dirs() -> (SftpSession, MemoryDirs) {
        let server = MemorySftp::default();
        let dirs = Arc::clone(&server.dirs);
        let (client, server_side) = tokio::io::duplex(1024 * 1024);
        tokio::spawn(async move {
            russh_sftp::server::run(server_side, server).await;
        });
        let session = SftpSession::new(client).await.expect("sftp handshake");
        (session, dirs)
    }

    // --- real SSH transport --------------------------------------------------

    use crate::types::hosts::AuthKind;
    use russh::keys::{Algorithm, PrivateKey};
    use russh::server::Msg;

    /// Serves [`MemorySftp`] on the `sftp` subsystem of a real SSH channel.
    ///
    /// The memory-only helper above exercises the SFTP protocol directly. This
    /// server adds the part that only exists on a live connection: opening a
    /// session channel, accepting the `sftp` subsystem and handing its byte
    /// stream to the protocol server.
    struct SftpChannelServer {
        files: MemoryFiles,
        dirs: MemoryDirs,
        channel: Option<russh::Channel<Msg>>,
    }

    impl russh::server::Handler for SftpChannelServer {
        type Error = russh::Error;

        async fn auth_password(
            &mut self,
            _user: &str,
            _password: &str,
        ) -> Result<russh::server::Auth, Self::Error> {
            Ok(russh::server::Auth::Accept)
        }

        async fn channel_open_session(
            &mut self,
            channel: russh::Channel<Msg>,
            reply: russh::server::ChannelOpenHandle,
            _session: &mut russh::server::Session,
        ) -> Result<(), Self::Error> {
            reply.accept().await;
            self.channel = Some(channel);
            Ok(())
        }

        async fn subsystem_request(
            &mut self,
            channel: russh::ChannelId,
            name: &str,
            session: &mut russh::server::Session,
        ) -> Result<(), Self::Error> {
            if name != "sftp" {
                let _ = session.channel_failure(channel);
                return Ok(());
            }
            let _ = session.channel_success(channel);
            if let Some(channel) = self.channel.take() {
                let files = Arc::clone(&self.files);
                let dirs = Arc::clone(&self.dirs);
                tokio::spawn(async move {
                    russh_sftp::server::run(
                        channel.into_stream(),
                        MemorySftp {
                            files,
                            dirs,
                            ..Default::default()
                        },
                    )
                    .await;
                });
            }
            Ok(())
        }
    }

    async fn start_sftp_ssh_server() -> (u16, MemoryFiles, MemoryDirs) {
        let files: MemoryFiles = Arc::new(Mutex::new(HashMap::new()));
        let dirs: MemoryDirs = Arc::new(Mutex::new(HashMap::new()));
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).expect("host key");
        let config = Arc::new(russh::server::Config {
            keys: vec![key],
            auth_rejection_time: Duration::from_millis(10),
            ..Default::default()
        });
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind");
        let port = listener.local_addr().expect("address").port();
        let server_files = Arc::clone(&files);
        let server_dirs = Arc::clone(&dirs);
        tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    return;
                };
                let config = Arc::clone(&config);
                let handler = SftpChannelServer {
                    files: Arc::clone(&server_files),
                    dirs: Arc::clone(&server_dirs),
                    channel: None,
                };
                tokio::spawn(async move {
                    if let Err(error) = russh::server::run_stream(config, socket, handler).await {
                        eprintln!("test sftp server stream failed: {error:?}");
                    }
                });
            }
        });
        (port, files, dirs)
    }

    /// Connects a real client and opens the SFTP subsystem on it.
    async fn real_sftp_over_ssh() -> (
        SftpSession,
        MemoryFiles,
        MemoryDirs,
        russh::client::Handle<crate::ssh::ClientHandler>,
    ) {
        let (port, files, dirs) = start_sftp_ssh_server().await;
        let crate::ssh::ProbeResult::KeyObserved(key) = crate::ssh::probe("127.0.0.1", port).await
        else {
            panic!("probe did not observe a host key");
        };
        let (handle, _fingerprint) = crate::ssh::connect_authenticated(
            "127.0.0.1",
            port,
            "tester",
            AuthKind::Password,
            None,
            Some("secret"),
            Some(&key.fingerprint_sha256),
        )
        .await
        .expect("connect");
        let sftp = open_subsystem(&handle).await.expect("open sftp subsystem");
        (sftp, files, dirs, handle)
    }

    fn recording_channel(events: Arc<Mutex<Vec<UploadEvent>>>) -> Channel<UploadEvent> {
        Channel::new(move |body: InvokeResponseBody| {
            let event: UploadEvent = match body {
                InvokeResponseBody::Json(text) => serde_json::from_str(&text).expect("event json"),
                InvokeResponseBody::Raw(_) => panic!("upload events must be JSON"),
            };
            events.lock().expect("events").push(event);
            Ok(())
        })
    }

    /// Writes a temp file and returns its path plus the content.
    fn temp_source(name: &str, content: &[u8]) -> (PathBuf, Vec<u8>) {
        let directory =
            std::env::temp_dir().join(format!("signet-sftp-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join(name);
        std::fs::write(&path, content).unwrap();
        (path, content.to_vec())
    }

    fn handle_for(
        registry: &mut TransferRegistry,
        session: &str,
        transfer: &str,
    ) -> ActiveTransferHandle {
        registry.begin(session, transfer).expect("transfer slot")
    }

    #[tokio::test]
    async fn a_real_upload_writes_the_exact_bytes_and_reports_progress() {
        let (sftp, files) = memory_sftp().await;
        let (path, content) = temp_source("payload.bin", b"hello sftp upload");
        let picked = PickedFile {
            path: path.clone(),
            file_name: "payload.bin".into(),
            size_bytes: content.len() as u64,
            expires_at_ms: crate::ssh::now_millis() + 60_000,
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let channel = recording_channel(Arc::clone(&events));
        let mut registry = TransferRegistry::new();
        let handle = handle_for(&mut registry, "s1", "t1");

        let report = run_upload(
            &sftp,
            &picked,
            "/remote/payload.bin",
            false,
            channel,
            "t1",
            &handle,
        )
        .await;

        assert_eq!(report.outcome, UploadOutcome::Completed);
        assert_eq!(report.transferred_bytes, content.len() as u64);
        assert_eq!(
            files.lock().unwrap().get("/remote/payload.bin"),
            Some(&content)
        );

        let events = events.lock().unwrap();
        assert!(matches!(events.first(), Some(UploadEvent::Started { .. })));
        assert!(matches!(
            events.last(),
            Some(UploadEvent::Finished {
                outcome: UploadOutcome::Completed,
                ..
            })
        ));
        // Exactly one terminal event, and `seq` is contiguous from 1.
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, UploadEvent::Finished { .. }))
                .count(),
            1
        );
        for (index, event) in events.iter().enumerate() {
            let seq = match event {
                UploadEvent::Started { seq, .. }
                | UploadEvent::Progress { seq, .. }
                | UploadEvent::Finished { seq, .. } => *seq,
            };
            assert_eq!(seq, index as u32 + 1, "seq must be contiguous");
        }
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[tokio::test]
    async fn an_existing_remote_file_is_not_truncated_without_overwrite() {
        let (sftp, files) = memory_sftp().await;
        files
            .lock()
            .unwrap()
            .insert("/remote/app.conf".into(), b"original".to_vec());
        let (path, content) = temp_source("app.conf", b"replacement");
        let picked = PickedFile {
            path: path.clone(),
            file_name: "app.conf".into(),
            size_bytes: content.len() as u64,
            expires_at_ms: crate::ssh::now_millis() + 60_000,
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut registry = TransferRegistry::new();
        let handle = handle_for(&mut registry, "s1", "t1");

        let report = run_upload(
            &sftp,
            &picked,
            "/remote/app.conf",
            false,
            recording_channel(Arc::clone(&events)),
            "t1",
            &handle,
        )
        .await;

        assert_eq!(report.outcome, UploadOutcome::Failed);
        assert_eq!(
            report.error.as_ref().map(|error| error.code),
            Some(ErrorCode::Conflict)
        );
        // The crucial assertion: the original bytes are untouched.
        assert_eq!(
            files.lock().unwrap().get("/remote/app.conf"),
            Some(&b"original".to_vec())
        );
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[tokio::test]
    async fn overwrite_replaces_the_existing_content() {
        let (sftp, files) = memory_sftp().await;
        files
            .lock()
            .unwrap()
            .insert("/remote/app.conf".into(), b"original-and-longer".to_vec());
        let (path, content) = temp_source("app.conf", b"new");
        let picked = PickedFile {
            path: path.clone(),
            file_name: "app.conf".into(),
            size_bytes: content.len() as u64,
            expires_at_ms: crate::ssh::now_millis() + 60_000,
        };
        let mut registry = TransferRegistry::new();
        let handle = handle_for(&mut registry, "s1", "t1");

        let report = run_upload(
            &sftp,
            &picked,
            "/remote/app.conf",
            true,
            recording_channel(Arc::new(Mutex::new(Vec::new()))),
            "t1",
            &handle,
        )
        .await;

        assert_eq!(report.outcome, UploadOutcome::Completed);
        assert_eq!(
            files.lock().unwrap().get("/remote/app.conf"),
            Some(&b"new".to_vec())
        );
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[tokio::test]
    async fn a_cancelled_upload_reports_cancelled_and_leaves_the_partial_file() {
        let (sftp, files) = memory_sftp().await;
        let (path, content) = temp_source("big.bin", &vec![7u8; 256 * 1024]);
        let picked = PickedFile {
            path: path.clone(),
            file_name: "big.bin".into(),
            size_bytes: content.len() as u64,
            expires_at_ms: crate::ssh::now_millis() + 60_000,
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut registry = TransferRegistry::new();
        let handle = handle_for(&mut registry, "s1", "t1");
        // Cancel before the first chunk so the test cannot depend on timings.
        registry.cancel("t1");

        let report = run_upload(
            &sftp,
            &picked,
            "/remote/big.bin",
            false,
            recording_channel(Arc::clone(&events)),
            "t1",
            &handle,
        )
        .await;

        assert_eq!(report.outcome, UploadOutcome::Cancelled);
        assert_eq!(report.transferred_bytes, 0);
        // The create has already happened; the backend deliberately does not
        // delete the partial file (deletion is a separate capability).
        assert!(files.lock().unwrap().contains_key("/remote/big.bin"));
        let events = events.lock().unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, UploadEvent::Finished { .. }))
                .count(),
            1
        );
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[tokio::test]
    async fn a_missing_local_file_fails_without_writing_remote_content() {
        let (sftp, files) = memory_sftp().await;
        let picked = PickedFile {
            path: PathBuf::from("/definitely/not/here.bin"),
            file_name: "here.bin".into(),
            size_bytes: 10,
            expires_at_ms: crate::ssh::now_millis() + 60_000,
        };
        let mut registry = TransferRegistry::new();
        let handle = handle_for(&mut registry, "s1", "t1");

        let report = run_upload(
            &sftp,
            &picked,
            "/remote/here.bin",
            false,
            recording_channel(Arc::new(Mutex::new(Vec::new()))),
            "t1",
            &handle,
        )
        .await;

        assert_eq!(report.outcome, UploadOutcome::Failed);
        let message = report
            .error
            .as_ref()
            .map(|error| error.message.clone())
            .unwrap_or_default();
        // The error must not leak the local path (§3.1).
        assert!(!message.contains("/definitely"));
        assert_eq!(
            files.lock().unwrap().get("/remote/here.bin").map(Vec::len),
            Some(0)
        );
    }

    #[tokio::test]
    async fn a_tilde_path_is_resolved_against_the_server_home() {
        let (sftp, _files) = memory_sftp().await;
        let resolved = normalise_remote_path(&sftp, "~/logs/app.log")
            .await
            .expect("resolve");
        // `realpath(".")` in the test server echoes the path back.
        assert_eq!(resolved, "./logs/app.log");
    }

    #[tokio::test]
    async fn a_pre_transfer_failure_still_sends_started_then_finished() {
        // This is the path taken when the remote refuses the SFTP subsystem.
        // Without these two events the UI would stay on "uploading" forever.
        let events = Arc::new(Mutex::new(Vec::new()));
        fail_before_transfer(
            recording_channel(Arc::clone(&events)),
            "t1",
            "/remote/app.log",
            42,
            CommandError::new(ErrorCode::SftpUnavailable, "该服务器未启用 SFTP 子系统。"),
            UploadOutcome::Failed,
        );

        let events = events.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert!(matches!(events[0], UploadEvent::Started { seq: 1, .. }));
        match &events[1] {
            UploadEvent::Finished {
                seq,
                outcome,
                transferred_bytes,
                error,
                ..
            } => {
                assert_eq!(*seq, 2);
                assert_eq!(*outcome, UploadOutcome::Failed);
                assert_eq!(*transferred_bytes, 0);
                assert_eq!(
                    error.as_ref().map(|error| error.code),
                    Some(ErrorCode::SftpUnavailable)
                );
            }
            other => panic!("expected finished, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_real_transport_upload_writes_bytes_through_the_sftp_subsystem() {
        let (sftp, files, _dirs, _connection) = real_sftp_over_ssh().await;
        let content = b"uploaded over a real ssh channel".to_vec();
        let (path, expected) = temp_source("over-ssh.bin", &content);
        let picked = PickedFile {
            path,
            file_name: "over-ssh.bin".into(),
            size_bytes: expected.len() as u64,
            expires_at_ms: crate::ssh::now_millis() + 60_000,
        };
        let mut registry = TransferRegistry::new();
        let handle = handle_for(&mut registry, "s1", "t1");
        let events = Arc::new(Mutex::new(Vec::new()));

        let report = run_upload(
            &sftp,
            &picked,
            "/remote/over-ssh.bin",
            false,
            recording_channel(Arc::clone(&events)),
            "t1",
            &handle,
        )
        .await;

        assert_eq!(report.outcome, UploadOutcome::Completed);
        assert_eq!(
            files
                .lock()
                .unwrap()
                .get("/remote/over-ssh.bin")
                .map(Vec::as_slice),
            Some(expected.as_slice()),
            "the whole file must arrive through the subsystem"
        );
        let events = events.lock().unwrap();
        assert!(matches!(
            events.last(),
            Some(UploadEvent::Finished {
                outcome: UploadOutcome::Completed,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn retiring_a_session_cancels_a_live_upload_over_a_real_transport() {
        let (sftp, files, _dirs, _connection) = real_sftp_over_ssh().await;
        // Larger than one progress threshold so cancellation happens mid-file.
        let content = vec![0xA5u8; 4 * 1024 * 1024];
        let (path, expected) = temp_source("cancel-over-ssh.bin", &content);
        let picked = PickedFile {
            path,
            file_name: "cancel-over-ssh.bin".into(),
            size_bytes: expected.len() as u64,
            expires_at_ms: crate::ssh::now_millis() + 60_000,
        };

        let registry = Arc::new(Mutex::new(TransferRegistry::new()));
        let handle = registry.lock().unwrap().begin("s1", "t1").expect("slot");

        let events = Arc::new(Mutex::new(Vec::new()));
        let cancelled_once = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let registry_for_channel = Arc::clone(&registry);
        let events_for_channel = Arc::clone(&events);
        let cancel_once = Arc::clone(&cancelled_once);
        let channel = Channel::new(move |body: InvokeResponseBody| {
            let event: UploadEvent = match body {
                InvokeResponseBody::Json(text) => serde_json::from_str(&text).expect("event json"),
                InvokeResponseBody::Raw(_) => panic!("upload events must be JSON"),
            };
            // Mirror `session_close` / `session_reconnect`: flag the upload as
            // soon as progress proves it is live, then let the loop stop at the
            // next chunk boundary.
            if matches!(event, UploadEvent::Progress { .. })
                && !cancel_once.swap(true, Ordering::AcqRel)
            {
                cancel_session_transfer(&registry_for_channel, "s1");
            }
            events_for_channel.lock().expect("events").push(event);
            Ok(())
        });

        let report = run_upload(
            &sftp,
            &picked,
            "/remote/cancel-over-ssh.bin",
            false,
            channel,
            "t1",
            &handle,
        )
        .await;

        assert_eq!(report.outcome, UploadOutcome::Cancelled);
        assert_eq!(
            report.error.as_ref().map(|error| error.code),
            Some(ErrorCode::Cancelled)
        );
        assert!(
            report.transferred_bytes < expected.len() as u64,
            "cancellation must stop before the whole file is written"
        );
        // Writes are awaited chunk by chunk, so the partial file matches the
        // reported progress instead of trailing behind.
        assert_eq!(
            files
                .lock()
                .unwrap()
                .get("/remote/cancel-over-ssh.bin")
                .map(Vec::len),
            Some(report.transferred_bytes as usize)
        );
        let events = events.lock().unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, UploadEvent::Finished { .. }))
                .count(),
            1,
            "exactly one terminal event"
        );
        assert!(matches!(
            events.last(),
            Some(UploadEvent::Finished {
                outcome: UploadOutcome::Cancelled,
                ..
            })
        ));
    }

    // --- save token and directory listing -----------------------------------

    #[test]
    fn save_tokens_are_single_use_and_expire() {
        let mut targets = LocalSaveTargets::new();
        let selection = targets.insert(PathBuf::from("C:/secret/out.bin"), "out.bin".into());
        assert_eq!(selection.file_name, "out.bin");
        assert!(!selection.save_token.is_empty());

        let target = targets
            .take(&selection.save_token)
            .expect("first redemption");
        assert_eq!(target.file_name(), "out.bin");
        assert_eq!(target.path(), &PathBuf::from("C:/secret/out.bin"));
        assert_eq!(
            targets
                .take(&selection.save_token)
                .expect_err("second redemption")
                .code,
            ErrorCode::InvalidArgument
        );

        let expired = targets.insert(PathBuf::from("C:/secret/old.bin"), "old.bin".into());
        targets
            .entries
            .get_mut(&expired.save_token)
            .expect("stored selection")
            .expires_at_ms = crate::ssh::now_millis().saturating_sub(1);
        assert_eq!(
            targets
                .take(&expired.save_token)
                .expect_err("expired token")
                .code,
            ErrorCode::InvalidArgument
        );
    }

    #[test]
    fn save_target_debug_output_never_contains_the_local_path() {
        let target = SaveTarget {
            path: PathBuf::from("C:/Users/secret/out.bin"),
            file_name: "out.bin".into(),
            expires_at_ms: 0,
        };
        let text = format!("{target:?}");
        assert!(!text.contains("secret"));
        assert!(!text.contains("C:"));
        assert!(text.contains("out.bin"));
    }

    #[tokio::test]
    async fn listing_hides_dot_entries_and_sorts_directories_first() {
        let (sftp, dirs) = memory_sftp_with_dirs().await;
        dirs.lock().unwrap().insert(
            "/home/demo".into(),
            vec![
                (".".into(), memory_attrs(FileType::Dir, None, None)),
                ("..".into(), memory_attrs(FileType::Dir, None, None)),
                (
                    "evil/name".into(),
                    memory_attrs(FileType::File, Some(1), None),
                ),
                (
                    "zeta.txt".into(),
                    memory_attrs(FileType::File, Some(3), Some(0)),
                ),
                ("Alpha".into(), memory_attrs(FileType::Dir, None, None)),
                (
                    "beta.log".into(),
                    memory_attrs(FileType::File, Some(7), Some(0)),
                ),
                ("link".into(), memory_attrs(FileType::Symlink, None, None)),
            ],
        );

        let listing = list_directory(&sftp, "s1", "/home/demo")
            .await
            .expect("listing");

        assert_eq!(listing.session_id, "s1");
        assert_eq!(listing.path, "/home/demo");
        assert_eq!(listing.parent_path.as_deref(), Some("/home"));
        assert!(!listing.truncated);
        let names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "beta.log", "link", "zeta.txt"]);
        assert_eq!(listing.entries[0].kind, RemoteEntryKind::Directory);
        assert_eq!(listing.entries[0].size_bytes, None);
        assert_eq!(listing.entries[1].size_bytes, Some(7));
        assert_eq!(
            listing.entries[1].modified_at.as_deref(),
            Some("1970-01-01T00:00:00.000Z")
        );
        assert_eq!(listing.entries[2].kind, RemoteEntryKind::Symlink);
        assert!(listing
            .entries
            .iter()
            .all(|entry| entry.path.starts_with("/home/demo/")));
    }

    #[tokio::test]
    async fn listing_reports_truncation_after_the_entry_cap() {
        let (sftp, dirs) = memory_sftp_with_dirs().await;
        let entries = (0..(MAX_DIR_ENTRIES + 1))
            .map(|index| {
                (
                    format!("f{index:05}.txt"),
                    memory_attrs(FileType::File, Some(1), None),
                )
            })
            .collect();
        dirs.lock().unwrap().insert("/bulk".into(), entries);

        let listing = list_directory(&sftp, "s1", "/bulk").await.expect("listing");

        assert_eq!(listing.entries.len(), MAX_DIR_ENTRIES);
        assert!(listing.truncated);
    }

    #[tokio::test]
    async fn listing_a_regular_file_is_rejected() {
        let (sftp, files) = memory_sftp().await;
        files
            .lock()
            .unwrap()
            .insert("/etc/hosts".into(), b"not a directory".to_vec());

        let error = list_directory(&sftp, "s1", "/etc/hosts")
            .await
            .expect_err("file path");
        assert_eq!(error.code, ErrorCode::RemotePathDenied);
    }

    // --- download ------------------------------------------------------------

    fn recording_download_channel(
        events: Arc<Mutex<Vec<DownloadEvent>>>,
    ) -> Channel<DownloadEvent> {
        Channel::new(move |body: InvokeResponseBody| {
            let event: DownloadEvent = match body {
                InvokeResponseBody::Json(text) => serde_json::from_str(&text).expect("event json"),
                InvokeResponseBody::Raw(_) => panic!("download events must be JSON"),
            };
            events.lock().expect("events").push(event);
            Ok(())
        })
    }

    fn temp_target(name: &str) -> (PathBuf, PathBuf) {
        let directory =
            std::env::temp_dir().join(format!("signet-download-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let target = directory.join(name);
        (directory, target)
    }

    #[tokio::test]
    async fn a_download_writes_the_exact_bytes_and_removes_the_temp_file() {
        let (sftp, files) = memory_sftp().await;
        let content = b"downloaded through sftp".to_vec();
        files
            .lock()
            .unwrap()
            .insert("/remote/app.bin".into(), content.clone());
        let (directory, target) = temp_target("app.bin");
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut registry = TransferRegistry::new();
        let handle = handle_for(&mut registry, "s1", "t1");

        let report = run_download(
            &sftp,
            "/remote/app.bin",
            &target,
            content.len() as u64,
            recording_download_channel(Arc::clone(&events)),
            "t1",
            &handle,
        )
        .await;

        assert_eq!(report.outcome, DownloadOutcome::Completed);
        assert_eq!(report.transferred_bytes, content.len() as u64);
        assert_eq!(std::fs::read(&target).unwrap(), content);
        assert!(!directory.join(".signet-t1.part").exists());

        let events = events.lock().unwrap();
        assert!(matches!(
            events.first(),
            Some(DownloadEvent::Started { size_bytes, .. })
                if *size_bytes == content.len() as u64
        ));
        assert!(matches!(
            events.last(),
            Some(DownloadEvent::Finished {
                outcome: DownloadOutcome::Completed,
                error: None,
                ..
            })
        ));
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, DownloadEvent::Finished { .. }))
                .count(),
            1
        );
        for (index, event) in events.iter().enumerate() {
            let seq = match event {
                DownloadEvent::Started { seq, .. }
                | DownloadEvent::Progress { seq, .. }
                | DownloadEvent::Finished { seq, .. } => *seq,
            };
            assert_eq!(seq, index as u32 + 1, "seq must be contiguous");
        }

        std::fs::remove_dir_all(directory).ok();
    }

    #[tokio::test]
    async fn a_completed_download_replaces_an_existing_target() {
        let (sftp, files) = memory_sftp().await;
        let content = b"the newer file".to_vec();
        files
            .lock()
            .unwrap()
            .insert("/remote/app.bin".into(), content.clone());
        let (directory, target) = temp_target("app.bin");
        std::fs::write(&target, b"the older file").unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut registry = TransferRegistry::new();
        let handle = handle_for(&mut registry, "s1", "t1");

        let report = run_download(
            &sftp,
            "/remote/app.bin",
            &target,
            content.len() as u64,
            recording_download_channel(Arc::clone(&events)),
            "t1",
            &handle,
        )
        .await;

        assert_eq!(report.outcome, DownloadOutcome::Completed);
        assert_eq!(std::fs::read(&target).unwrap(), content);
        assert!(!directory.join(".signet-t1.part").exists());

        std::fs::remove_dir_all(directory).ok();
    }

    #[tokio::test]
    async fn a_missing_remote_file_fails_without_touching_the_target() {
        let (sftp, _files) = memory_sftp().await;
        let (directory, target) = temp_target("app.bin");
        std::fs::write(&target, b"keep me").unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut registry = TransferRegistry::new();
        let handle = handle_for(&mut registry, "s1", "t1");

        let report = run_download(
            &sftp,
            "/remote/missing.bin",
            &target,
            0,
            recording_download_channel(Arc::clone(&events)),
            "t1",
            &handle,
        )
        .await;

        assert_eq!(report.outcome, DownloadOutcome::Failed);
        assert_eq!(
            report.error.as_ref().map(|error| error.code),
            Some(ErrorCode::RemotePathDenied)
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"keep me");
        assert!(!directory.join(".signet-t1.part").exists());

        std::fs::remove_dir_all(directory).ok();
    }

    #[tokio::test]
    async fn an_unwritable_local_directory_fails_without_leaking_the_path() {
        let (sftp, files) = memory_sftp().await;
        files
            .lock()
            .unwrap()
            .insert("/remote/app.bin".into(), b"payload".to_vec());
        // The parent directory does not exist, so creating the sibling temp file
        // fails; the error must stay generic and keep the absolute path out.
        let missing =
            std::env::temp_dir().join(format!("signet-download-missing-{}", uuid::Uuid::new_v4()));
        let target = missing.join("app.bin");
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut registry = TransferRegistry::new();
        let handle = handle_for(&mut registry, "s1", "t1");

        let report = run_download(
            &sftp,
            "/remote/app.bin",
            &target,
            b"payload".len() as u64,
            recording_download_channel(Arc::clone(&events)),
            "t1",
            &handle,
        )
        .await;

        assert_eq!(report.outcome, DownloadOutcome::Failed);
        assert_eq!(
            report.error.as_ref().map(|error| error.code),
            Some(ErrorCode::Unavailable)
        );
        let message = report.error.as_ref().unwrap().message.clone();
        assert!(!message.contains("sshai-download-missing"));
        assert!(!missing.exists());
    }

    #[tokio::test]
    async fn a_pre_download_failure_still_sends_started_then_finished() {
        let events = Arc::new(Mutex::new(Vec::new()));

        fail_before_download(
            recording_download_channel(Arc::clone(&events)),
            "t9",
            "/remote/missing.bin",
            CommandError::new(ErrorCode::RemotePathDenied, "远端文件不存在或不可访问。"),
            DownloadOutcome::Failed,
        );

        let events = events.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert!(matches!(
            events[0],
            DownloadEvent::Started {
                seq: 1,
                size_bytes: 0,
                ..
            }
        ));
        assert!(matches!(
            &events[1],
            DownloadEvent::Finished {
                seq: 2,
                outcome: DownloadOutcome::Failed,
                transferred_bytes: 0,
                error: Some(error),
                ..
            } if error.code == ErrorCode::RemotePathDenied
        ));
    }

    #[tokio::test]
    async fn a_cancelled_download_leaves_the_existing_target_untouched() {
        let (sftp, files) = memory_sftp().await;
        files
            .lock()
            .unwrap()
            .insert("/remote/app.bin".into(), vec![7u8; 4096]);
        let (directory, target) = temp_target("app.bin");
        std::fs::write(&target, b"original").unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));

        let mut registry = TransferRegistry::new();
        let handle = handle_for(&mut registry, "s1", "t1");
        registry.cancel("t1");

        let report = run_download(
            &sftp,
            "/remote/app.bin",
            &target,
            4096,
            recording_download_channel(Arc::clone(&events)),
            "t1",
            &handle,
        )
        .await;

        assert_eq!(report.outcome, DownloadOutcome::Cancelled);
        assert_eq!(
            report.error.as_ref().map(|error| error.code),
            Some(ErrorCode::Cancelled)
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"original");
        assert!(!directory.join(".signet-t1.part").exists());
        let events = events.lock().unwrap();
        assert!(matches!(
            events.last(),
            Some(DownloadEvent::Finished {
                outcome: DownloadOutcome::Cancelled,
                ..
            })
        ));

        std::fs::remove_dir_all(directory).ok();
    }

    #[tokio::test]
    async fn a_real_transport_download_writes_bytes_through_the_sftp_subsystem() {
        let (sftp, files, _dirs, _connection) = real_sftp_over_ssh().await;
        let content = b"downloaded over a real ssh channel".to_vec();
        files
            .lock()
            .unwrap()
            .insert("/remote/over-ssh.bin".into(), content.clone());
        let (directory, target) = temp_target("over-ssh.bin");
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut registry = TransferRegistry::new();
        let handle = handle_for(&mut registry, "s1", "t1");

        let report = run_download(
            &sftp,
            "/remote/over-ssh.bin",
            &target,
            content.len() as u64,
            recording_download_channel(Arc::clone(&events)),
            "t1",
            &handle,
        )
        .await;

        assert_eq!(report.outcome, DownloadOutcome::Completed);
        assert_eq!(
            std::fs::read(&target).unwrap(),
            content,
            "the whole file must arrive through the subsystem"
        );
        assert!(matches!(
            events.lock().unwrap().last(),
            Some(DownloadEvent::Finished {
                outcome: DownloadOutcome::Completed,
                ..
            })
        ));

        std::fs::remove_dir_all(directory).ok();
    }

    #[tokio::test]
    async fn a_real_transport_lists_a_remote_directory() {
        let (sftp, _files, dirs, _connection) = real_sftp_over_ssh().await;
        dirs.lock().unwrap().insert(
            "/remote".into(),
            vec![
                (
                    "readme.txt".into(),
                    memory_attrs(FileType::File, Some(5), None),
                ),
                ("docs".into(), memory_attrs(FileType::Dir, None, None)),
            ],
        );

        let listing = list_directory(&sftp, "s1", "/remote")
            .await
            .expect("listing");

        let names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["docs", "readme.txt"]);
    }
}
