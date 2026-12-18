//! Software update check types (`contract.md` §5.7, v2.3).
//!
//! Only metadata about the latest GitHub release crosses IPC. No downloaded
//! file, installer path or arbitrary URL is exposed: opening the release page
//! is a separate Rust command with a fixed target.

use serde::{Deserialize, Serialize};
use specta::Type;

/// Result category of one update check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AppUpdateStatus {
    /// The latest published release is not newer than this build.
    UpToDate,
    /// A newer release exists on GitHub.
    UpdateAvailable,
    /// The repository has no published (non-draft, non-prerelease) release.
    NoRelease,
}

/// Outcome of one update check against GitHub Releases.
///
/// The release notes are plain text taken from the release body, stripped of
/// control characters and truncated by the backend; the UI must render them as
/// text, never as HTML.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInfo {
    /// Version of the running build (`CARGO_PKG_VERSION`).
    pub current_version: String,
    pub status: AppUpdateStatus,
    /// Latest release version without a leading `v`; `null` when none exists.
    pub latest_version: Option<String>,
    /// Release title, truncated to 200 characters.
    pub release_name: Option<String>,
    /// Release body as plain text, truncated to 4000 characters.
    pub release_notes: Option<String>,
    /// Publication time as reported by GitHub (UTC RFC3339).
    pub published_at: Option<String>,
}
