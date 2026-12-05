//! SSH transport and host-key policy (P1c).
//!
//! Trust model:
//! - an unknown host is **never** trusted silently; the caller must resolve an
//!   explicit challenge (`session_resolve_host_key`);
//! - a changed host key is hard-rejected with no "connect anyway" path;
//! - the challenge pins the fingerprint observed on first contact, so a handshake
//!   that swaps its key mid-flight is rejected as `hostKeyChanged`.
//!
//! The authoritative known-hosts store is the application database
//! (`known_hosts` table); `~/.ssh/known_hosts` is only a best-effort mirror so
//! other tools can see what this app trusts. Mirror failures never affect the
//! trust decision, which is why they are logged and ignored.
//!
//! This module does not own credentials: the caller passes a one-shot secret in
//! and the value is dropped (and zeroized by its own type) when the connect
//! attempt ends.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use russh::client::{self, Handle};
use russh::keys::{self, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate};
use tokio::time::timeout;
use tracing::warn;

use crate::error::{CommandError, ErrorCode};
use crate::storage;
use crate::types::hosts::AuthKind;
use crate::types::sessions::{
    HostKeyChallenge, HostKeyChallengeReason, HostKeyDecision, SessionInfo, SessionState,
};

pub mod exec;
pub mod session_status;
pub mod sftp;
pub mod terminal;

use terminal::Attachment;

/// Network timeouts. Bounded so a black-holed host cannot hang the UI forever.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const AUTH_TIMEOUT: Duration = Duration::from_secs(20);

/// A challenge is single-use and short lived (`contract.md` §5.2).
const CHALLENGE_TTL: Duration = Duration::from_secs(120);

/// One observed server key, shown to the user for an explicit decision.
#[derive(Debug, Clone)]
pub struct ObservedKey {
    pub key_type: String,
    pub fingerprint_sha256: String,
    pub public_key: String,
}

/// russh handler that captures the server key instead of trusting it.
///
/// When `pinned` is set, only that exact fingerprint may proceed: this is the
/// second leg of a resolved challenge, where the user already approved it.
pub struct ClientHandler {
    /// Fingerprint the caller has already accepted, if any.
    pinned: Option<String>,
    /// Observed key, recorded for the challenge flow.
    observed: Arc<std::sync::Mutex<Option<PublicKey>>>,
    /// True when the handshake presented a key different from `pinned`.
    mismatch: Arc<std::sync::Mutex<bool>>,
}

impl ClientHandler {
    fn record(&self, key: PublicKey) {
        if let Ok(mut slot) = self.observed.lock() {
            *slot = Some(key);
        }
    }

    fn record_mismatch(&self) {
        if let Ok(mut slot) = self.mismatch.lock() {
            *slot = true;
        }
    }
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // `public_key()` returns an owned value, so capture it before any move.
        let key = server_public_key.public_key();
        let actual = fingerprint_of(&key);

        if let Some(pinned) = &self.pinned {
            // Second leg of a resolved challenge: only the exact key the user
            // approved may proceed. A swap here means an active attacker.
            if actual != *pinned {
                self.record(key);
                self.record_mismatch();
                return Ok(false);
            }
            self.record(key);
            return Ok(true);
        }

        self.record(key);
        // First contact: let the handshake finish so we can read the key, but
        // report it as untrusted. The caller turns this into a challenge.
        Ok(false)
    }
}

/// SHA256 fingerprint, base64 without padding, OpenSSH style (`SHA256:...`).
fn fingerprint_of(key: &PublicKey) -> String {
    key.fingerprint(Default::default()).to_string()
}

fn key_type_of(key: &PublicKey) -> String {
    key.algorithm().as_str().to_string()
}

fn public_key_openssh(key: &PublicKey) -> String {
    key.to_openssh().unwrap_or_default()
}

/// Result of a probe (key discovery) attempt.
pub enum ProbeResult {
    /// The handshake presented a key. The caller decides whether to trust it.
    KeyObserved(ObservedKey),
    /// The transport failed before any key was observed. Real error, not a
    /// challenge — turning a network failure into "confirm this fingerprint"
    /// would train users to click through a meaningless dialog.
    Failed(CommandError),
}

/// Opens a TCP+SSH transport purely to observe the server key.
///
/// The handshake is deliberately refused after the key is captured: the caller
/// must decide whether to trust it, then call [`connect_authenticated`] with the
/// accepted fingerprint pinned.
pub async fn probe(host: &str, port: u16) -> ProbeResult {
    let observed = Arc::new(std::sync::Mutex::new(None));
    let mismatch = Arc::new(std::sync::Mutex::new(false));
    let handler = ClientHandler {
        pinned: None,
        observed: observed.clone(),
        mismatch: mismatch.clone(),
    };

    let config = Arc::new(client::Config {
        inactivity_timeout: Some(Duration::from_secs(600)),
        ..Default::default()
    });

    let result = timeout(
        CONNECT_TIMEOUT,
        client::connect(config, (host, port), handler),
    )
    .await;

    // Prefer an observed key: the handshake "failing" is expected here.
    if let Some(key) = observed.lock().ok().and_then(|slot| slot.clone()) {
        return ProbeResult::KeyObserved(ObservedKey {
            key_type: key_type_of(&key),
            fingerprint_sha256: fingerprint_of(&key),
            public_key: public_key_openssh(&key),
        });
    }

    ProbeResult::Failed(match result {
        Ok(Err(error)) => map_transport_error(error),
        Err(_) => CommandError::new(ErrorCode::HostUnreachable, "连接主机超时。"),
        // A completed handshake with no captured key means our handler never ran,
        // which is a programming error, not something to surface as a challenge.
        Ok(Ok(_)) => CommandError::new(ErrorCode::Internal, "无法从握手过程中取得主机密钥。"),
    })
}

/// Connects and authenticates, requiring the server to present `pinned`.
///
/// `pinned: None` means "already trusted": the caller verified the fingerprint
/// against the database before calling, and the handler accepts any key because
/// the database comparison is the authority. This keeps a single verification
/// path instead of two subtly different ones.
pub async fn connect_authenticated(
    host: &str,
    port: u16,
    username: &str,
    auth_kind: AuthKind,
    key_path: Option<&str>,
    secret: Option<&str>,
    pinned: Option<&str>,
) -> Result<(Handle<ClientHandler>, String), CommandError> {
    let observed = Arc::new(std::sync::Mutex::new(None));
    let mismatch = Arc::new(std::sync::Mutex::new(false));
    let handler = ClientHandler {
        pinned: pinned.map(|value| value.to_string()),
        observed: observed.clone(),
        mismatch: mismatch.clone(),
    };

    let config = Arc::new(client::Config {
        inactivity_timeout: Some(Duration::from_secs(600)),
        ..Default::default()
    });

    let mut session = match timeout(
        CONNECT_TIMEOUT,
        client::connect(config, (host, port), handler),
    )
    .await
    {
        Ok(Ok(session)) => session,
        Ok(Err(error)) => {
            if mismatch.lock().map(|value| *value).unwrap_or(false) {
                return Err(CommandError::new(
                    ErrorCode::HostKeyChanged,
                    "主机密钥在握手期间发生变化，已拒绝连接。",
                ));
            }
            return Err(map_transport_error(error));
        }
        Err(_) => {
            return Err(
                CommandError::new(ErrorCode::HostUnreachable, "连接主机超时。")
                    .with_retry_after_ms(0),
            )
        }
    };

    let auth_result = match auth_kind {
        AuthKind::Password => {
            let Some(password) = secret.filter(|value| !value.is_empty()) else {
                return Err(CommandError::new(
                    ErrorCode::CredentialRequired,
                    "该主机使用密码认证，请先输入密码。",
                ));
            };
            timeout(
                AUTH_TIMEOUT,
                session.authenticate_password(username, password),
            )
            .await
        }
        AuthKind::PrivateKey => {
            let Some(path) = key_path.filter(|value| !value.is_empty()) else {
                return Err(CommandError::new(
                    ErrorCode::CredentialRequired,
                    "该主机使用私钥认证，但没有保存私钥路径。",
                ));
            };
            // The passphrase, when present, is consumed by russh and dropped here.
            let key = keys::load_secret_key(path, secret).map_err(|_| {
                // Never include the path or key error text: it can reveal
                // filesystem layout and, for encrypted keys, whether a
                // passphrase was close enough to attempt decryption.
                CommandError::new(
                    ErrorCode::CredentialInvalid,
                    "无法读取或解密私钥，请检查路径与口令。",
                )
            })?;
            let hash_alg = match session.best_supported_rsa_hash().await {
                Ok(value) => value.flatten(),
                Err(_) => None,
            };
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg);
            timeout(AUTH_TIMEOUT, session.authenticate_publickey(username, key)).await
        }
    };

    let auth = match auth_result {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => {
            return Err(CommandError::new(
                ErrorCode::AuthFailed,
                "认证失败，请检查用户名与凭据。",
            ))
        }
        Err(_) => {
            return Err(CommandError::new(
                ErrorCode::AuthFailed,
                "认证超时，请检查网络。",
            ))
        }
    };

    if !auth.success() {
        return Err(CommandError::new(
            ErrorCode::AuthFailed,
            "认证失败，请检查用户名与凭据。",
        ));
    }

    let fingerprint = observed
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .map(|key| fingerprint_of(&key))
        .unwrap_or_default();

    Ok((session, fingerprint))
}

fn map_transport_error(error: russh::Error) -> CommandError {
    // Message is deliberately generic: russh errors can embed server banners and
    // internal details that must not reach the webview.
    let _ = error;
    CommandError::new(
        ErrorCode::HostUnreachable,
        "无法连接主机，请检查地址、端口与网络。",
    )
}

// --- session registry -------------------------------------------------------

/// One live SSH connection.
///
/// `handle` is behind an async mutex because russh's `Handle` is `Send` but not
/// `Sync`; opening a PTY channel needs `&Handle` across an `await`, which cannot
/// happen while the registry's synchronous mutex is held.
pub struct Session {
    pub info: SessionInfo,
    pub handle: Arc<tokio::sync::Mutex<Handle<ClientHandler>>>,
    pub state: SessionState,
    /// Immutable snapshot of the host config this session was opened with.
    pub host_id: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_kind: AuthKind,
    pub key_path: Option<String>,
}

/// Pending host-key challenge. Single use and short lived.
pub struct PendingChallenge {
    pub challenge: HostKeyChallenge,
    pub host_id: String,
    /// Pinned fingerprint: the resolve step only continues if the server still
    /// presents exactly this key.
    pub pinned: String,
    pub auth_kind: AuthKind,
    pub key_path: Option<String>,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub expires_at_ms: u128,
}

/// Owns all live sessions, pending challenges and PTY attachments.
#[derive(Default)]
pub struct SessionRegistry {
    sessions: HashMap<String, Session>,
    challenges: HashMap<String, PendingChallenge>,
    /// Hosts with a connect attempt in flight (contract §6.3 `sessionBusy`).
    connecting: std::collections::HashSet<String>,
    /// Sessions with a `terminal_attach` in flight, so a double click cannot
    /// open two PTYs on one transport.
    pub(crate) attaching: std::collections::HashSet<String>,
    /// At most one PTY per session, keyed by session id (contract §6.3).
    pub(crate) terminals: HashMap<String, Attachment>,
}

fn now_ms() -> u128 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

/// Milliseconds since the epoch. Exposed so the command layer can stamp a
/// challenge expiry with the same clock the registry prunes with.
pub fn now_millis() -> u128 {
    now_ms()
}

impl SessionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn list(&self) -> Vec<SessionInfo> {
        self.sessions.values().map(|s| s.info.clone()).collect()
    }

    pub fn get(&self, session_id: &str) -> Option<&Session> {
        self.sessions.get(session_id)
    }

    pub fn get_mut(&mut self, session_id: &str) -> Option<&mut Session> {
        self.sessions.get_mut(session_id)
    }

    /// Session snapshots with their current state, for `sessions_list`.
    pub fn states(&self) -> Vec<(SessionInfo, SessionState)> {
        self.sessions
            .values()
            .map(|session| (session.info.clone(), session.state))
            .collect()
    }

    /// Removes every session belonging to a host (used by `hosts_delete`).
    pub fn remove_sessions_for_host(&mut self, host_id: &str) -> Vec<String> {
        let ids: Vec<String> = self
            .sessions
            .values()
            .filter(|session| session.host_id == host_id)
            .map(|session| session.info.session_id.clone())
            .collect();
        for id in &ids {
            self.remove_session(id);
        }
        ids
    }

    pub fn is_connected(&self, session_id: &str) -> bool {
        self.sessions
            .get(session_id)
            .map(|s| s.state == SessionState::Connected)
            .unwrap_or(false)
    }

    /// Hosts with an active (connected) session; used for `hostInUse`.
    pub fn in_use(&self, host_id: &str) -> bool {
        self.sessions
            .values()
            .any(|session| session.host_id == host_id && session.state == SessionState::Connected)
    }

    pub fn insert_session(&mut self, session: Session) {
        self.sessions
            .insert(session.info.session_id.clone(), session);
    }

    pub fn remove_session(&mut self, session_id: &str) -> Option<Session> {
        self.attaching.remove(session_id);
        // A PTY must never outlive its transport; dropping the attachment stops
        // its reader task. The command layer emits `terminal-closed` explicitly
        // so the reason matches the user action.
        self.terminals.remove(session_id);
        self.sessions.remove(session_id)
    }

    pub fn insert_challenge(&mut self, challenge: PendingChallenge) {
        // Drop expired entries here rather than on lookup, so a lookup can still
        // tell "expired" (`challengeExpired`) from "never existed"
        // (`challengeNotFound`).
        self.prune_expired();
        // A host has at most one pending challenge: a new one supersedes the old,
        // so a user cannot have two live approvals for the same host.
        self.challenges
            .retain(|_, value| value.host_id != challenge.host_id);
        self.challenges
            .insert(challenge.challenge.challenge_id.clone(), challenge);
    }

    pub fn take_challenge(&mut self, challenge_id: &str) -> Option<PendingChallenge> {
        self.challenges.remove(challenge_id)
    }

    /// Claims the connect slot for a host.
    ///
    /// Returns `false` when another attempt is already in flight, which the
    /// command layer turns into `sessionBusy`. One transport per host is a
    /// contract requirement (§6.3), and a second concurrent connect would open a
    /// second transport to the same target.
    pub fn begin_connecting(&mut self, host_id: &str) -> bool {
        self.connecting.insert(host_id.to_string())
    }

    pub fn finish_connecting(&mut self, host_id: &str) {
        self.connecting.remove(host_id);
    }

    pub fn is_connecting(&self, host_id: &str) -> bool {
        self.connecting.contains(host_id)
    }

    pub fn drop_challenges_for_host(&mut self, host_id: &str) {
        self.challenges.retain(|_, value| value.host_id != host_id);
    }

    /// Removes expired challenges. Called before every challenge lookup.
    pub fn prune_expired(&mut self) {
        let now = now_ms();
        self.challenges.retain(|_, value| value.expires_at_ms > now);
    }
}

/// Builds the IPC challenge view from an observed key.
pub fn build_challenge(
    challenge_id: String,
    host: &str,
    port: u16,
    key: &ObservedKey,
    reason: HostKeyChallengeReason,
) -> HostKeyChallenge {
    let allowed_decisions = match reason {
        // A changed key has exactly one path forward: reject. Recovery is
        // "delete the host and re-add it", not "ignore the mismatch".
        HostKeyChallengeReason::Changed => vec![HostKeyDecision::Reject],
        HostKeyChallengeReason::Unknown => {
            vec![HostKeyDecision::TrustAndSave, HostKeyDecision::Reject]
        }
    };
    HostKeyChallenge {
        challenge_id,
        host: host.to_string(),
        port,
        key_type: key.key_type.clone(),
        fingerprint_sha256: key.fingerprint_sha256.clone(),
        public_key: key.public_key.clone(),
        reason,
        allowed_decisions,
        expires_at: rfc3339_after(CHALLENGE_TTL),
    }
}

pub fn challenge_ttl_ms() -> u128 {
    CHALLENGE_TTL.as_millis()
}

fn rfc3339_after(duration: Duration) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let target = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        + duration;
    let millis = target.as_millis();
    let secs = (millis / 1000) as i64;
    let ms = millis % 1000;

    // Civil-from-days (Howard Hinnant), same algorithm as the storage timestamps.
    let days = secs.div_euclid(86_400);
    let seconds_of_day = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    let hour = seconds_of_day / 3600;
    let minute = (seconds_of_day % 3600) / 60;
    let second = seconds_of_day % 60;

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{ms:03}Z")
}

/// Records a trusted host key in the authoritative store and mirrors it to
/// `~/.ssh/known_hosts`.
///
/// The mirror is best effort by contract: a failure must not undo a trust
/// decision the user already made, but it is logged so the divergence is visible.
pub fn remember_host_key(
    connection: &rusqlite::Connection,
    host: &str,
    port: u16,
    key_type: &str,
    fingerprint_sha256: &str,
    public_key: &str,
) -> Result<(), CommandError> {
    storage::known_hosts::upsert(
        connection,
        host,
        port,
        key_type,
        fingerprint_sha256,
        &storage::now_rfc3339_millis(),
    )
    .map_err(|error| {
        let _ = error;
        CommandError::new(ErrorCode::Internal, "无法保存主机指纹。")
    })?;

    if let Err(error) = mirror_to_user_known_hosts(host, port, public_key) {
        warn!(host = %host, port, error = %error, "could not mirror host key to ~/.ssh/known_hosts");
    }
    Ok(())
}

fn mirror_to_user_known_hosts(host: &str, port: u16, public_key: &str) -> std::io::Result<()> {
    if public_key.trim().is_empty() {
        return Ok(());
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    let Some(home) = home else { return Ok(()) };
    let dir = std::path::PathBuf::from(home).join(".ssh");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("known_hosts");

    // Non-default ports use the `[host]:port` form OpenSSH expects.
    let entry_host = if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    };
    let line = format!("{entry_host} {public_key}\n");

    // Append only when the same key is not already present, so repeated trusts
    // do not grow the file without bound.
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    if !existing.lines().any(|value| value.trim() == line.trim()) {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        file.write_all(line.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_for_unknown_host_allows_trust_and_reject() {
        let key = ObservedKey {
            key_type: "ssh-ed25519".to_string(),
            fingerprint_sha256: "SHA256:fixture".to_string(),
            public_key: "ssh-ed25519 AAAA".to_string(),
        };
        let challenge = build_challenge(
            "c1".to_string(),
            "example.test",
            22,
            &key,
            HostKeyChallengeReason::Unknown,
        );
        assert_eq!(
            challenge.allowed_decisions,
            vec![HostKeyDecision::TrustAndSave, HostKeyDecision::Reject]
        );
        assert_eq!(challenge.reason, HostKeyChallengeReason::Unknown);
    }

    #[test]
    fn challenge_for_changed_key_only_allows_reject() {
        let key = ObservedKey {
            key_type: "ssh-ed25519".to_string(),
            fingerprint_sha256: "SHA256:changed".to_string(),
            public_key: "ssh-ed25519 BBBB".to_string(),
        };
        let challenge = build_challenge(
            "c2".to_string(),
            "example.test",
            22,
            &key,
            HostKeyChallengeReason::Changed,
        );
        // No "trust anyway": a changed key has no recovery path but reject.
        assert_eq!(challenge.allowed_decisions, vec![HostKeyDecision::Reject]);
        assert_eq!(challenge.reason, HostKeyChallengeReason::Changed);
    }

    #[test]
    fn expired_challenges_are_pruned() {
        let mut registry = SessionRegistry::new();
        registry.challenges.insert(
            "expired".to_string(),
            PendingChallenge {
                challenge: build_challenge(
                    "expired".to_string(),
                    "h",
                    22,
                    &ObservedKey {
                        key_type: "k".to_string(),
                        fingerprint_sha256: "f".to_string(),
                        public_key: "p".to_string(),
                    },
                    HostKeyChallengeReason::Unknown,
                ),
                host_id: "host".to_string(),
                pinned: "f".to_string(),
                auth_kind: AuthKind::Password,
                key_path: None,
                host: "h".to_string(),
                port: 22,
                username: "u".to_string(),
                // Already in the past.
                expires_at_ms: 0,
            },
        );
        registry.prune_expired();
        assert!(registry.take_challenge("expired").is_none());
    }

    #[test]
    fn a_new_challenge_supersedes_the_previous_one_for_the_same_host() {
        let mut registry = SessionRegistry::new();
        let make = |id: &str| PendingChallenge {
            challenge: build_challenge(
                id.to_string(),
                "h",
                22,
                &ObservedKey {
                    key_type: "k".to_string(),
                    fingerprint_sha256: "f".to_string(),
                    public_key: "p".to_string(),
                },
                HostKeyChallengeReason::Unknown,
            ),
            host_id: "host-1".to_string(),
            pinned: "f".to_string(),
            auth_kind: AuthKind::Password,
            key_path: None,
            host: "h".to_string(),
            port: 22,
            username: "u".to_string(),
            expires_at_ms: now_ms() + 60_000,
        };
        registry.insert_challenge(make("first"));
        registry.insert_challenge(make("second"));

        assert!(registry.take_challenge("first").is_none());
        assert!(registry.take_challenge("second").is_some());
    }

    #[test]
    fn dropping_challenges_for_a_host_removes_only_that_host() {
        let mut registry = SessionRegistry::new();
        let make = |id: &str, host_id: &str| PendingChallenge {
            challenge: build_challenge(
                id.to_string(),
                "h",
                22,
                &ObservedKey {
                    key_type: "k".to_string(),
                    fingerprint_sha256: "f".to_string(),
                    public_key: "p".to_string(),
                },
                HostKeyChallengeReason::Unknown,
            ),
            host_id: host_id.to_string(),
            pinned: "f".to_string(),
            auth_kind: AuthKind::Password,
            key_path: None,
            host: "h".to_string(),
            port: 22,
            username: "u".to_string(),
            expires_at_ms: now_ms() + 60_000,
        };
        registry.insert_challenge(make("a", "host-1"));
        registry.insert_challenge(make("b", "host-2"));

        registry.drop_challenges_for_host("host-1");
        assert!(registry.take_challenge("a").is_none());
        assert!(registry.take_challenge("b").is_some());
    }

    /// The registry's session bookkeeping is pure map logic; a real
    /// `Handle` cannot be constructed without a live transport, so session-level
    /// behaviour is exercised end to end rather than here.
    #[test]
    fn an_empty_registry_reports_nothing_in_use() {
        let registry = SessionRegistry::new();
        assert!(!registry.in_use("host-1"));
        assert!(registry.list().is_empty());
        assert!(registry.get("missing").is_none());
    }

    #[test]
    fn a_second_connect_attempt_for_the_same_host_is_refused() {
        let mut registry = SessionRegistry::new();
        assert!(registry.begin_connecting("host-1"));
        // A second concurrent attempt must not open a second transport.
        assert!(!registry.begin_connecting("host-1"));
        assert!(registry.is_connecting("host-1"));

        // Another host is unaffected.
        assert!(registry.begin_connecting("host-2"));

        // Releasing the slot makes the host connectable again.
        registry.finish_connecting("host-1");
        assert!(!registry.is_connecting("host-1"));
        assert!(registry.begin_connecting("host-1"));
    }

    #[test]
    fn inserting_a_challenge_drops_expired_ones() {
        let mut registry = SessionRegistry::new();
        let make = |id: &str, expires_at_ms: u128| PendingChallenge {
            challenge: build_challenge(
                id.to_string(),
                "h",
                22,
                &ObservedKey {
                    key_type: "k".to_string(),
                    fingerprint_sha256: "f".to_string(),
                    public_key: "p".to_string(),
                },
                HostKeyChallengeReason::Unknown,
            ),
            host_id: format!("host-{id}"),
            pinned: "f".to_string(),
            auth_kind: AuthKind::Password,
            key_path: None,
            host: "h".to_string(),
            port: 22,
            username: "u".to_string(),
            expires_at_ms,
        };
        registry.insert_challenge(make("stale", 0));
        registry.insert_challenge(make("live", now_ms() + 60_000));

        assert!(registry.take_challenge("stale").is_none());
        assert!(registry.take_challenge("live").is_some());
    }
}
