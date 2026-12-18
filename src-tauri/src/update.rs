//! GitHub release update check (`contract.md` §6.9, v2.3).
//!
//! Scope is deliberately narrow: read the latest published release of one
//! fixed repository, compare its version number with this build, and let the
//! user open the fixed release page in the system browser. Nothing is
//! downloaded, executed or persisted, and the webview cannot influence the URL
//! or the repository.

use std::time::Duration;

use serde_json::Value;

use crate::types::update::{AppUpdateInfo, AppUpdateStatus};

/// GitHub REST endpoint for the latest non-prerelease, non-draft release of the
/// fixed repository (`leiming2333/Signet`). Never caller supplied.
pub const RELEASE_API_URL: &str = "https://api.github.com/repos/leiming2333/Signet/releases/latest";
/// Human-facing releases page opened in the system browser.
pub const RELEASE_PAGE_URL: &str = "https://github.com/leiming2333/Signet/releases";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_BODY_BYTES: usize = 512 * 1024;
const MAX_VERSION_CHARS: usize = 64;
const MAX_RELEASE_NAME_CHARS: usize = 200;
const MAX_RELEASE_NOTES_CHARS: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateError {
    /// Network failure, non-success status, redirect or unreadable payload.
    Unavailable,
    /// The request exceeded the check timeout.
    Timeout,
}

/// Numeric `major.minor.patch` version. Pre-release and build suffixes are
/// ignored: GitHub's `releases/latest` already excludes prereleases, and a
/// missing patch component (for example `v1.2`) counts as `.0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

fn parse_number(value: &str) -> Option<u64> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

/// Parses `v1.2.3`, `1.2.3`, `1.2.3-rc.1` or `1.2.3+build`. Returns `None` for
/// anything else so a malformed tag is reported instead of guessed.
pub fn parse_version(text: &str) -> Option<Version> {
    let trimmed = text.trim();
    let body = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let core = body.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parse_number(parts.next()?)?;
    let minor = parse_number(parts.next()?)?;
    let patch = match parts.next() {
        Some(value) => parse_number(value)?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some(Version {
        major,
        minor,
        patch,
    })
}

/// Display form of a version tag: whitespace trimmed and one leading `v`
/// removed, bounded to [`MAX_VERSION_CHARS`].
fn display_version(tag: &str) -> Option<String> {
    let trimmed = tag.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if without_v.is_empty() || without_v.chars().count() > MAX_VERSION_CHARS {
        return None;
    }
    if without_v.chars().any(char::is_control) {
        return None;
    }
    Some(without_v.to_string())
}

/// Normalises untrusted release text: drops control characters other than
/// `\n` and `\t`, collapses CRLF, trims and truncates on a character boundary.
fn clean_text(value: &str, max_chars: usize) -> Option<String> {
    let mut kept = String::new();
    let mut count = 0usize;
    for ch in value.chars() {
        if count >= max_chars {
            break;
        }
        match ch {
            '\r' => continue,
            '\n' | '\t' => kept.push(ch),
            other if other.is_control() => continue,
            other => kept.push(other),
        }
        count += 1;
    }
    let trimmed = kept.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Turns one GitHub release payload into the contract result.
///
/// Pure and synchronous so unit tests can cover malformed payloads, draft and
/// prerelease entries, huge bodies and title truncation without a network.
pub fn parse_release(current: &str, body: &[u8]) -> Result<AppUpdateInfo, UpdateError> {
    let current_parsed = parse_version(current).ok_or(UpdateError::Unavailable)?;
    let current_version = clean_text(current, MAX_VERSION_CHARS).ok_or(UpdateError::Unavailable)?;

    let value: Value = serde_json::from_slice(body).map_err(|_| UpdateError::Unavailable)?;
    let draft = value.get("draft").and_then(Value::as_bool).unwrap_or(false);
    let prerelease = value
        .get("prerelease")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if draft || prerelease {
        return Ok(AppUpdateInfo {
            current_version,
            status: AppUpdateStatus::NoRelease,
            latest_version: None,
            release_name: None,
            release_notes: None,
            published_at: None,
        });
    }

    let tag = value
        .get("tag_name")
        .and_then(Value::as_str)
        .ok_or(UpdateError::Unavailable)?;
    let latest = parse_version(tag).ok_or(UpdateError::Unavailable)?;
    let latest_version = display_version(tag).ok_or(UpdateError::Unavailable)?;

    let status = if latest > current_parsed {
        AppUpdateStatus::UpdateAvailable
    } else {
        AppUpdateStatus::UpToDate
    };

    let release_name = value
        .get("name")
        .and_then(Value::as_str)
        .and_then(|name| clean_text(name, MAX_RELEASE_NAME_CHARS))
        .or_else(|| Some(latest_version.clone()));
    let release_notes = value
        .get("body")
        .and_then(Value::as_str)
        .and_then(|body| clean_text(body, MAX_RELEASE_NOTES_CHARS));
    let published_at = value
        .get("published_at")
        .and_then(Value::as_str)
        .and_then(|at| clean_text(at, 64));

    Ok(AppUpdateInfo {
        current_version,
        status,
        latest_version: Some(latest_version),
        release_name,
        release_notes,
        published_at,
    })
}

async fn read_capped(response: reqwest::Response, limit: usize) -> Vec<u8> {
    use futures_util::StreamExt;
    let mut collected: Vec<u8> = Vec::new();
    let mut chunks = response.bytes_stream();
    while let Some(Ok(chunk)) = chunks.next().await {
        let room = limit.saturating_sub(collected.len());
        if room == 0 {
            break;
        }
        collected.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if chunk.len() > room {
            break;
        }
    }
    collected
}

/// Queries the fixed GitHub repository for its latest release.
///
/// Redirects are not followed, the response body is capped, and the request
/// carries no credentials (public endpoint). A failed check is an error, never
/// a fabricated "up to date" result.
pub async fn check(current: &str) -> Result<AppUpdateInfo, UpdateError> {
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(CHECK_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| UpdateError::Unavailable)?;

    let response = client
        .get(RELEASE_API_URL)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header(reqwest::header::USER_AGENT, format!("Signet/{current}"))
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                UpdateError::Timeout
            } else {
                UpdateError::Unavailable
            }
        })?;

    if !response.status().is_success() {
        return Err(UpdateError::Unavailable);
    }

    let body = read_capped(response, MAX_BODY_BYTES).await;
    parse_release(current, &body)
}

fn open_url(url: &str) -> Result<(), UpdateError> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()
            .map(|_| ())
            .map_err(|_| UpdateError::Unavailable)
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|_| UpdateError::Unavailable)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|_| UpdateError::Unavailable)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        let _ = url;
        Err(UpdateError::Unavailable)
    }
}

/// Opens the fixed releases page in the system default browser.
///
/// The URL is a constant; the webview cannot pass a target, so a compromised
/// renderer cannot turn this into an arbitrary-URL launcher.
pub fn open_release_page() -> Result<(), UpdateError> {
    open_url(RELEASE_PAGE_URL)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(tag: &str, name: &str, body: &str) -> Vec<u8> {
        serde_json::json!({
            "tag_name": tag,
            "name": name,
            "body": body,
            "published_at": "2026-12-17T08:00:00Z",
            "draft": false,
            "prerelease": false,
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn parses_plain_and_prefixed_versions() {
        let expected = Version {
            major: 1,
            minor: 2,
            patch: 3,
        };
        assert_eq!(parse_version("1.2.3"), Some(expected));
        assert_eq!(parse_version("v1.2.3"), Some(expected));
        assert_eq!(parse_version(" V1.2.3 "), Some(expected));
        assert_eq!(
            parse_version("1.2.3-rc.1"),
            Some(expected),
            "prerelease suffix is ignored"
        );
        assert_eq!(parse_version("1.2.3+build.5"), Some(expected));
        assert_eq!(
            parse_version("1.2"),
            Some(Version {
                major: 1,
                minor: 2,
                patch: 0
            })
        );
        for bad in [
            "",
            "v",
            "1",
            "1.x.3",
            "1.2.3.4",
            "1..3",
            "-1.2.3",
            "1.2.3 extra",
        ] {
            assert_eq!(parse_version(bad), None, "must reject {bad:?}");
        }
    }

    #[test]
    fn newer_and_equal_versions_are_classified() {
        let newer = parse_release("0.3.2", &payload("v0.3.3", "Signet v0.3.3", "notes")).unwrap();
        assert_eq!(newer.status, AppUpdateStatus::UpdateAvailable);
        assert_eq!(newer.latest_version.as_deref(), Some("0.3.3"));
        assert_eq!(newer.current_version, "0.3.2");
        assert_eq!(newer.release_name.as_deref(), Some("Signet v0.3.3"));
        assert_eq!(newer.release_notes.as_deref(), Some("notes"));
        assert_eq!(newer.published_at.as_deref(), Some("2026-12-17T08:00:00Z"));

        let equal = parse_release("0.3.2", &payload("v0.3.2", "same", "notes")).unwrap();
        assert_eq!(equal.status, AppUpdateStatus::UpToDate);
        assert_eq!(equal.latest_version.as_deref(), Some("0.3.2"));

        let older = parse_release("0.4.0", &payload("v0.3.2", "older", "notes")).unwrap();
        assert_eq!(older.status, AppUpdateStatus::UpToDate);
    }

    #[test]
    fn draft_and_prerelease_payloads_report_no_release() {
        for flag in ["draft", "prerelease"] {
            let body = serde_json::json!({
                "tag_name": "v9.9.9",
                "name": "Signet v9.9.9",
                "body": "notes",
                "draft": flag == "draft",
                "prerelease": flag == "prerelease",
            })
            .to_string()
            .into_bytes();
            let info = parse_release("0.3.2", &body).unwrap();
            assert_eq!(info.status, AppUpdateStatus::NoRelease);
            assert_eq!(info.latest_version, None);
        }
    }

    #[test]
    fn malformed_payloads_and_tags_are_errors_not_fake_results() {
        assert_eq!(
            parse_release("0.3.2", b"not json"),
            Err(UpdateError::Unavailable)
        );
        assert_eq!(parse_release("0.3.2", b"{}"), Err(UpdateError::Unavailable));
        assert_eq!(
            parse_release("0.3.2", &payload("not-a-version", "x", "y")),
            Err(UpdateError::Unavailable)
        );
        assert_eq!(
            parse_release("0.3.2", &payload("v1.0.0", "x", "y"))
                .unwrap()
                .status,
            AppUpdateStatus::UpdateAvailable
        );
    }

    #[test]
    fn release_text_is_stripped_of_control_characters_and_truncated() {
        let long_name = "N".repeat(MAX_RELEASE_NAME_CHARS + 50);
        let body = format!("line one\u{7}\r\nline two\u{0}\tend\n{}", "x".repeat(5000));
        let info = parse_release("0.3.2", &payload("v0.4.0", &long_name, &body)).unwrap();
        let name = info.release_name.expect("name");
        assert_eq!(name.chars().count(), MAX_RELEASE_NAME_CHARS);
        let notes = info.release_notes.expect("notes");
        assert!(notes.chars().count() <= MAX_RELEASE_NOTES_CHARS);
        assert!(notes.contains("line one\nline two\tend"));
        assert!(!notes.contains('\u{7}'));
        assert!(!notes.contains('\r'));
    }

    #[test]
    fn a_missing_name_falls_back_to_the_version_and_an_empty_body_is_null() {
        let body = serde_json::json!({
            "tag_name": "v0.3.3",
            "name": "",
            "body": "   \u{0} ",
            "draft": false,
            "prerelease": false,
        })
        .to_string()
        .into_bytes();
        let info = parse_release("0.3.2", &body).unwrap();
        assert_eq!(info.release_name.as_deref(), Some("0.3.3"));
        assert_eq!(info.release_notes, None);
        assert_eq!(info.published_at, None);
    }

    #[test]
    fn the_repository_and_release_page_are_fixed_constants() {
        assert_eq!(
            RELEASE_API_URL,
            "https://api.github.com/repos/leiming2333/Signet/releases/latest"
        );
        assert_eq!(
            RELEASE_PAGE_URL,
            "https://github.com/leiming2333/Signet/releases"
        );
    }
}
