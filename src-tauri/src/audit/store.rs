//! Append-only audit ledger (`contract.md` §10).
//!
//! One row per audit event. Every row is chained to its predecessor with
//! HMAC-SHA256 over a canonical JSON payload, and the command (when present) is
//! stored AES-256-GCM encrypted with a purpose-bound key.
//!
//! Two invariants shape this module:
//! - **append-only**: SQLite triggers abort UPDATE/DELETE, and no code path here
//!   exposes a mutation;
//! - **detectable truncation**: a separate `audit.head` anchor file records the
//!   last `(seq, hash)`. A hash chain alone cannot notice that its tail was
//!   deleted, so verification compares the anchor with the database.

use std::path::Path;

use aes_gcm::aead::{Aead, Generate, KeyInit, Payload};
use aes_gcm::Aes256Gcm;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use hmac::{Hmac, Mac};
use rusqlite::types::Value as SqlValue;
use rusqlite::{params_from_iter, Connection, OptionalExtension};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::audit::canonical::{canonical_json, integer, text};
use crate::audit::keys::AuditKeys;
use crate::audit::redact::redact_command;
use crate::storage::now_rfc3339_millis;
use crate::types::approval::{
    ApprovalDecisionKind, CapabilityTag, ConfirmationSource, EffectiveScope, RiskLevel,
};
use crate::types::audit::{
    AuditActor, AuditAppendedEvent, AuditEntry, AuditKind, AuditOutcome, AuditPage, AuditQuery,
    AuditVerification,
};

const HASH_VERSION: u32 = 1;
// Frozen cryptographic domain separators. They are baked into every stored row
// hash and into the `audit.head` HMAC, so they are part of the on-disk format,
// not of the product name. Renaming them invalidates the whole existing chain.
const CHAIN_DOMAIN: &str = "sshai-audit-v1";
const HEAD_DOMAIN: &str = "sshai-audit-head-v1";
/// Policy snapshot stamped into every audit row.
///
/// Single source of truth: [`crate::policy::POLICY_VERSION`], which the rule
/// table bumps itself. A second copy here drifts silently and leaves a stored
/// decision unexplainable against the rule table that produced it — which is
/// what happened while this was a standalone placeholder (`contract.md` §10).
pub use crate::policy::POLICY_VERSION;
const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const DEFAULT_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 200;
const HEAD_FILE: &str = "audit.head";

#[derive(Debug)]
#[allow(dead_code)] // payloads are kept for diagnostics even when Display is generic
pub enum AuditError {
    Sqlite(rusqlite::Error),
    Json(serde_json::Error),
    Io(std::io::Error),
    /// Encryption or key setup failed; never includes key material.
    Cipher,
    /// A query or cursor the caller supplied is not usable.
    InvalidQuery(&'static str),
    /// Stored rows are internally inconsistent (corrupt enum, bad JSON).
    Corrupt(&'static str),
    /// The anchor remembers rows this database no longer has, i.e. the tail of
    /// the ledger was deleted. Appending would overwrite that evidence with a
    /// lower `seq`, so the write is refused and the chain stays visibly broken.
    Truncated,
}

impl std::fmt::Display for AuditError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlite(_) | Self::Io(_) => formatter.write_str("audit storage unavailable"),
            Self::Json(_) | Self::Corrupt(_) => formatter.write_str("audit record corrupt"),
            Self::Cipher => formatter.write_str("audit cipher unavailable"),
            Self::InvalidQuery(_) => formatter.write_str("invalid audit query"),
            Self::Truncated => formatter.write_str("audit ledger truncated"),
        }
    }
}

impl std::error::Error for AuditError {}

impl From<rusqlite::Error> for AuditError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

impl From<serde_json::Error> for AuditError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl From<std::io::Error> for AuditError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// One audit event to append. `command` is plaintext: it is encrypted here and
/// never stored or returned in that form.
pub struct NewEntry<'a> {
    pub kind: AuditKind,
    pub actor: AuditActor,
    pub session_id: Option<&'a str>,
    pub host_id: Option<&'a str>,
    pub conversation_id: Option<&'a str>,
    pub proposal_id: Option<&'a str>,
    pub command: Option<&'a str>,
    pub risk_level: Option<RiskLevel>,
    pub capabilities: Vec<CapabilityTag>,
    pub decision: Option<ApprovalDecisionKind>,
    pub effective_scope: Option<EffectiveScope>,
    pub confirmed_by: Option<ConfirmationSource>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u32>,
    pub outcome: AuditOutcome,
}

/// A stored row, including the fields that never reach IPC.
struct StoredRow {
    entry_id: String,
    seq: u32,
    at: String,
    kind: String,
    actor: String,
    session_id: Option<String>,
    host_id: Option<String>,
    conversation_id: Option<String>,
    proposal_id: Option<String>,
    command_redacted: Option<String>,
    command_ciphertext: Option<Vec<u8>>,
    command_nonce: Option<Vec<u8>>,
    command_sha256: Option<String>,
    command_ciphertext_sha256: Option<String>,
    risk_level: Option<String>,
    capabilities: String,
    policy_version: String,
    decision: Option<String>,
    effective_scope: Option<String>,
    confirmed_by: Option<String>,
    exit_code: Option<i32>,
    duration_ms: Option<u32>,
    outcome: String,
    hash_version: u32,
    prev_hash: String,
    hash: String,
}

impl StoredRow {
    /// Payload covered by the HMAC. Kept on `StoredRow` so append and verify
    /// cannot drift apart.
    fn payload(&self) -> String {
        canonical_json(vec![
            ("entry_id", Value::String(self.entry_id.clone())),
            ("seq", Value::from(self.seq)),
            ("at", Value::String(self.at.clone())),
            ("kind", Value::String(self.kind.clone())),
            ("actor", Value::String(self.actor.clone())),
            ("session_id", text(self.session_id.as_deref())),
            ("host_id", text(self.host_id.as_deref())),
            ("conversation_id", text(self.conversation_id.as_deref())),
            ("proposal_id", text(self.proposal_id.as_deref())),
            ("command_redacted", text(self.command_redacted.as_deref())),
            ("command_sha256", text(self.command_sha256.as_deref())),
            (
                "command_ciphertext_sha256",
                text(self.command_ciphertext_sha256.as_deref()),
            ),
            ("risk_level", text(self.risk_level.as_deref())),
            ("capabilities", self.capabilities_value()),
            ("policy_version", Value::String(self.policy_version.clone())),
            ("decision", text(self.decision.as_deref())),
            ("effective_scope", text(self.effective_scope.as_deref())),
            ("confirmed_by", text(self.confirmed_by.as_deref())),
            ("exit_code", integer(self.exit_code.map(i64::from))),
            ("duration_ms", integer(self.duration_ms.map(i64::from))),
            ("outcome", Value::String(self.outcome.clone())),
            ("hash_version", Value::from(self.hash_version)),
            ("prev_hash", Value::String(self.prev_hash.clone())),
        ])
    }

    /// Capabilities participate as a JSON array. A stored text that is not the
    /// canonical serialization of its own value is rejected, so quietly editing
    /// array whitespace inside the database cannot pass verification.
    fn capabilities_value(&self) -> Value {
        match serde_json::from_str::<Value>(&self.capabilities) {
            Ok(value) => value,
            Err(_) => Value::String(self.capabilities.clone()),
        }
    }

    fn capabilities_are_canonical(&self) -> bool {
        match self.capabilities_value() {
            Value::Array(_) => {
                serde_json::to_string(&self.capabilities_value()).unwrap_or_default()
                    == self.capabilities
            }
            _ => false,
        }
    }

    fn into_entry(self) -> Result<AuditEntry, AuditError> {
        Ok(AuditEntry {
            entry_id: self.entry_id,
            seq: self.seq,
            at: self.at,
            kind: parse_enum(&self.kind)?,
            actor: parse_enum(&self.actor)?,
            session_id: self.session_id,
            host_id: self.host_id,
            conversation_id: self.conversation_id,
            proposal_id: self.proposal_id,
            command: self.command_redacted,
            command_hash: self.command_sha256,
            risk_level: parse_optional_enum(self.risk_level.as_deref())?,
            capabilities: serde_json::from_str(&self.capabilities)
                .map_err(|_| AuditError::Corrupt("capabilities"))?,
            decision: parse_optional_enum(self.decision.as_deref())?,
            effective_scope: parse_optional_enum(self.effective_scope.as_deref())?,
            confirmed_by: parse_optional_enum(self.confirmed_by.as_deref())?,
            exit_code: self.exit_code,
            duration_ms: self.duration_ms,
            outcome: parse_enum(&self.outcome)?,
            hash_version: self.hash_version,
            prev_hash: self.prev_hash,
            hash: self.hash,
        })
    }
}

fn parse_enum<T: DeserializeOwned>(value: &str) -> Result<T, AuditError> {
    serde_json::from_value(Value::String(value.to_string()))
        .map_err(|_| AuditError::Corrupt("enum"))
}

fn parse_optional_enum<T: DeserializeOwned>(value: Option<&str>) -> Result<Option<T>, AuditError> {
    match value {
        Some(value) => Ok(Some(parse_enum(value)?)),
        None => Ok(None),
    }
}

fn enum_text<T: Serialize>(value: &T) -> Result<String, AuditError> {
    let value = serde_json::to_value(value)?;
    value
        .as_str()
        .map(str::to_string)
        .ok_or(AuditError::Corrupt("enum"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex(&hasher.finalize())
}

fn hmac_hex(key: &[u8; 32], message: &str) -> String {
    // digest 0.11 的 `Mac` 不再继承 `KeyInit`，且它的 `KeyInit` 与本文件里
    // aead 的 `KeyInit` 同名，因此这里用完全限定路径，避免引入第二个同名 trait。
    let mut mac =
        <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(message.as_bytes());
    hex(&mac.finalize().into_bytes())
}

fn hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

/// Encrypts one command for storage.
fn seal_command(
    keys: &AuditKeys,
    entry_id: &str,
    seq: u32,
    command: &str,
) -> Result<(Vec<u8>, Vec<u8>), AuditError> {
    let cipher = Aes256Gcm::new_from_slice(keys.command_key()).map_err(|_| AuditError::Cipher)?;
    let nonce = <aes_gcm::aead::Nonce<Aes256Gcm>>::generate();
    let aad = format!("{entry_id}:{seq}:{HASH_VERSION}");
    let ciphertext = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: command.as_bytes(),
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| AuditError::Cipher)?;
    Ok((ciphertext, nonce.to_vec()))
}

/// Verifies the AES-GCM authentication tag. The plaintext is deliberately not
/// returned: nothing in this app reads command plaintext back out.
fn open_command(
    keys: &AuditKeys,
    entry_id: &str,
    seq: u32,
    ciphertext: &[u8],
    nonce: &[u8],
) -> bool {
    if nonce.len() != 12 {
        return false;
    }
    let Ok(cipher) = Aes256Gcm::new_from_slice(keys.command_key()) else {
        return false;
    };
    let aad = format!("{entry_id}:{seq}:{HASH_VERSION}");
    let Ok(nonce) = <aes_gcm::aead::Nonce<Aes256Gcm>>::try_from(nonce) else {
        return false;
    };
    cipher
        .decrypt(
            &nonce,
            Payload {
                msg: ciphertext,
                aad: aad.as_bytes(),
            },
        )
        .is_ok()
}

/// Appends one row and updates the head anchor.
///
/// The database transaction commits before the anchor is replaced. A crash in
/// between leaves the database ahead of the anchor, which `reconcile_head`
/// treats as a legal crash window on the next start (§10.4).
///
/// `directory` is the audit directory; the anchor file name is an internal
/// detail, so callers cannot accidentally pass a directory where a file path is
/// expected.
pub fn append(
    connection: &mut Connection,
    keys: &AuditKeys,
    directory: &Path,
    entry: NewEntry<'_>,
) -> Result<AuditAppendedEvent, AuditError> {
    let mut capabilities = entry
        .capabilities
        .iter()
        .map(enum_text)
        .collect::<Result<Vec<_>, _>>()?;
    capabilities.sort();
    let capabilities = serde_json::to_string(&capabilities)?;

    // Tail deletion check, before anything is written.
    //
    // Two shapes count as tampering, and both must refuse the write:
    //
    // - **anchor ahead of the database**: rows were deleted from the tail.
    //   Appending would compute `seq = max + 1` — below the anchor — and then
    //   overwrite the anchor with it, rewinding the evidence so `verify`
    //   reports `valid: true` again.
    // - **non-empty ledger with no anchor**: the anchor file was deleted. A
    //   crash between commit and anchor replacement leaves the *previous*
    //   anchor in place (it is replaced by an atomic rename), so a missing
    //   anchor over stored rows is always deliberate.
    //
    // A *stale* anchor (lower `seq` than the database) is the real crash window
    // and stays writable; `reconcile_head` advances it on the next start.
    let anchor = read_head(&head_path(directory))?;
    let recorded = last_seq(connection)?;
    match &anchor {
        Some(anchor) if anchor.seq > recorded => return Err(AuditError::Truncated),
        None if recorded > 0 => return Err(AuditError::Truncated),
        _ => {}
    }

    let transaction = connection.transaction()?;
    let previous: Option<(u32, String)> = transaction
        .query_row(
            "SELECT seq, hash FROM audit_entries ORDER BY seq DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;

    let seq = previous.as_ref().map(|(seq, _)| seq + 1).unwrap_or(1);
    let prev_hash = previous
        .map(|(_, hash)| hash)
        .unwrap_or_else(|| GENESIS_HASH.to_string());
    let entry_id = uuid::Uuid::new_v4().to_string();
    let at = now_rfc3339_millis();

    let mut command_redacted = None;
    let mut command_sha256 = None;
    let mut command_ciphertext_sha256 = None;
    let mut command_ciphertext = None;
    let mut command_nonce = None;
    if let Some(command) = entry.command.filter(|value| !value.is_empty()) {
        let redacted = redact_command(command);
        let digest = sha256_hex(command.as_bytes());
        let (ciphertext, nonce) = seal_command(keys, &entry_id, seq, command)?;
        command_ciphertext_sha256 = Some(sha256_hex(&ciphertext));
        command_ciphertext = Some(ciphertext);
        command_nonce = Some(nonce);
        command_sha256 = Some(digest);
        command_redacted = Some(redacted);
    }

    let mut row = StoredRow {
        entry_id,
        seq,
        at,
        kind: enum_text(&entry.kind)?,
        actor: enum_text(&entry.actor)?,
        session_id: entry.session_id.map(str::to_string),
        host_id: entry.host_id.map(str::to_string),
        conversation_id: entry.conversation_id.map(str::to_string),
        proposal_id: entry.proposal_id.map(str::to_string),
        command_redacted,
        command_ciphertext,
        command_nonce,
        command_sha256,
        command_ciphertext_sha256,
        risk_level: match entry.risk_level {
            Some(level) => Some(enum_text(&level)?),
            None => None,
        },
        capabilities,
        policy_version: POLICY_VERSION.to_string(),
        decision: match entry.decision {
            Some(decision) => Some(enum_text(&decision)?),
            None => None,
        },
        effective_scope: match entry.effective_scope {
            Some(scope) => Some(enum_text(&scope)?),
            None => None,
        },
        confirmed_by: match entry.confirmed_by {
            Some(source) => Some(enum_text(&source)?),
            None => None,
        },
        exit_code: entry.exit_code,
        duration_ms: entry.duration_ms,
        outcome: enum_text(&entry.outcome)?,
        hash_version: HASH_VERSION,
        prev_hash,
        hash: String::new(),
    };

    let payload = row.payload();
    row.hash = hmac_hex(
        keys.chain_key(),
        &format!("{CHAIN_DOMAIN}\n{}\n{payload}", row.prev_hash),
    );

    transaction.execute(
        "INSERT INTO audit_entries (
            entry_id, seq, at, kind, actor, session_id, host_id, conversation_id,
            proposal_id, command_redacted, command_ciphertext, command_nonce,
            command_sha256, command_ciphertext_sha256, risk_level, capabilities,
            policy_version, decision, effective_scope, confirmed_by, exit_code,
            duration_ms, outcome, hash_version, prev_hash, hash
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
            ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26
        )",
        params_from_iter([
            SqlValue::Text(row.entry_id.clone()),
            SqlValue::Integer(i64::from(row.seq)),
            SqlValue::Text(row.at.clone()),
            SqlValue::Text(row.kind.clone()),
            SqlValue::Text(row.actor.clone()),
            option_text(&row.session_id),
            option_text(&row.host_id),
            option_text(&row.conversation_id),
            option_text(&row.proposal_id),
            option_text(&row.command_redacted),
            option_blob(&row.command_ciphertext),
            option_blob(&row.command_nonce),
            option_text(&row.command_sha256),
            option_text(&row.command_ciphertext_sha256),
            option_text(&row.risk_level),
            SqlValue::Text(row.capabilities.clone()),
            SqlValue::Text(row.policy_version.clone()),
            option_text(&row.decision),
            option_text(&row.effective_scope),
            option_text(&row.confirmed_by),
            option_integer(row.exit_code.map(i64::from)),
            option_integer(row.duration_ms.map(i64::from)),
            SqlValue::Text(row.outcome.clone()),
            SqlValue::Integer(i64::from(row.hash_version)),
            SqlValue::Text(row.prev_hash.clone()),
            SqlValue::Text(row.hash.clone()),
        ]),
    )?;
    transaction.commit()?;

    write_head(&head_path(directory), keys, row.seq, &row.hash)?;

    Ok(AuditAppendedEvent {
        entry_id: row.entry_id,
        seq: row.seq,
        at: row.at,
    })
}

fn option_text(value: &Option<String>) -> SqlValue {
    match value {
        Some(value) => SqlValue::Text(value.clone()),
        None => SqlValue::Null,
    }
}

fn option_blob(value: &Option<Vec<u8>>) -> SqlValue {
    match value {
        Some(value) => SqlValue::Blob(value.clone()),
        None => SqlValue::Null,
    }
}

fn option_integer(value: Option<i64>) -> SqlValue {
    match value {
        Some(value) => SqlValue::Integer(value),
        None => SqlValue::Null,
    }
}

// --- head anchor -----------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize)]
struct HeadAnchor {
    seq: u32,
    hash: String,
    hmac: String,
}

fn head_path(directory: &Path) -> std::path::PathBuf {
    directory.join(HEAD_FILE)
}

fn head_hmac(keys: &AuditKeys, seq: u32, hash: &str) -> String {
    hmac_hex(keys.chain_key(), &format!("{HEAD_DOMAIN}\n{seq}\n{hash}"))
}

fn write_head(path: &Path, keys: &AuditKeys, seq: u32, hash: &str) -> Result<(), AuditError> {
    let anchor = HeadAnchor {
        seq,
        hash: hash.to_string(),
        hmac: head_hmac(keys, seq, hash),
    };
    let temporary = path.with_extension("head.tmp");
    std::fs::write(&temporary, serde_json::to_vec(&anchor)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&temporary, path)?;
    Ok(())
}

fn read_head(path: &Path) -> Result<Option<HeadAnchor>, AuditError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Last `seq` in the ledger, or `0` when it is empty.
fn last_seq(connection: &Connection) -> Result<u32, AuditError> {
    let recorded: Option<i64> = connection
        .query_row("SELECT MAX(seq) FROM audit_entries", [], |row| row.get(0))
        .optional()?
        .flatten();
    Ok(recorded
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0))
}

/// Recreates or advances the anchor after a crash (§10.4).
///
/// Direction matters: database ahead of the anchor is a legal crash window and
/// is repaired; anchor ahead of the database is truncation and is left alone so
/// `verify` reports it.
///
/// A **missing** anchor over a non-empty ledger is also left alone: `write_head`
/// commits an atomic rename, so a crash leaves the previous anchor behind
/// rather than none. Recreating it here would launder "delete the anchor, delete
/// the tail, restart" into a chain that verifies.
pub fn reconcile_head(
    connection: &Connection,
    keys: &AuditKeys,
    directory: &Path,
) -> Result<(), AuditError> {
    let path = head_path(directory);
    let last: Option<(u32, String)> = connection
        .query_row(
            "SELECT seq, hash FROM audit_entries ORDER BY seq DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;

    let Some((seq, hash)) = last else {
        // Empty ledger: seed an anchor so verification of a fresh install is
        // meaningful instead of "anchor missing".
        if read_head(&path)?.is_none() {
            write_head(&path, keys, 0, GENESIS_HASH)?;
        }
        return Ok(());
    };

    let current = read_head(&path)?;
    match current {
        // Already at or ahead of the database: nothing to repair. "Ahead" is
        // truncation and is deliberately left for `verify` to report.
        Some(anchor) if anchor.seq >= seq => Ok(()),
        // Non-empty ledger with no anchor: evidence was removed on purpose.
        None => Ok(()),
        _ => write_head(&path, keys, seq, &hash),
    }
}

// --- read models -----------------------------------------------------------

fn select_columns() -> &'static str {
    "entry_id, seq, at, kind, actor, session_id, host_id, conversation_id, \
     proposal_id, command_redacted, command_ciphertext, command_nonce, \
     command_sha256, command_ciphertext_sha256, risk_level, capabilities, \
     policy_version, decision, effective_scope, confirmed_by, exit_code, \
     duration_ms, outcome, hash_version, prev_hash, hash"
}

fn row_to_stored(row: &rusqlite::Row<'_>) -> Result<StoredRow, rusqlite::Error> {
    Ok(StoredRow {
        entry_id: row.get("entry_id")?,
        seq: row.get("seq")?,
        at: row.get("at")?,
        kind: row.get("kind")?,
        actor: row.get("actor")?,
        session_id: row.get("session_id")?,
        host_id: row.get("host_id")?,
        conversation_id: row.get("conversation_id")?,
        proposal_id: row.get("proposal_id")?,
        command_redacted: row.get("command_redacted")?,
        command_ciphertext: row.get("command_ciphertext")?,
        command_nonce: row.get("command_nonce")?,
        command_sha256: row.get("command_sha256")?,
        command_ciphertext_sha256: row.get("command_ciphertext_sha256")?,
        risk_level: row.get("risk_level")?,
        capabilities: row.get("capabilities")?,
        policy_version: row.get("policy_version")?,
        decision: row.get("decision")?,
        effective_scope: row.get("effective_scope")?,
        confirmed_by: row.get("confirmed_by")?,
        exit_code: row.get("exit_code")?,
        duration_ms: row.get("duration_ms")?,
        outcome: row.get("outcome")?,
        hash_version: row.get("hash_version")?,
        prev_hash: row.get("prev_hash")?,
        hash: row.get("hash")?,
    })
}

fn decode_cursor(cursor: &str) -> Result<u32, AuditError> {
    let bytes = BASE64
        .decode(cursor.as_bytes())
        .map_err(|_| AuditError::InvalidQuery("cursor"))?;
    let text = String::from_utf8(bytes).map_err(|_| AuditError::InvalidQuery("cursor"))?;
    text.strip_prefix("seq:")
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|seq| *seq > 0)
        .ok_or(AuditError::InvalidQuery("cursor"))
}

fn encode_cursor(seq: u32) -> String {
    BASE64.encode(format!("seq:{seq}"))
}

/// Lists entries newest first, with an opaque cursor.
pub fn list(connection: &Connection, query: &AuditQuery) -> Result<AuditPage, AuditError> {
    let limit = match query.limit {
        None => DEFAULT_LIMIT,
        Some(limit) if limit == 0 || limit > MAX_LIMIT => {
            return Err(AuditError::InvalidQuery("limit"))
        }
        Some(limit) => limit,
    };

    let mut sql = format!("SELECT {} FROM audit_entries WHERE 1 = 1", select_columns());
    let mut values: Vec<SqlValue> = Vec::new();

    if let Some(host_id) = &query.host_id {
        sql.push_str(" AND host_id = ?");
        values.push(SqlValue::Text(host_id.clone()));
    }
    if let Some(session_id) = &query.session_id {
        sql.push_str(" AND session_id = ?");
        values.push(SqlValue::Text(session_id.clone()));
    }
    if let Some(kind) = &query.kind {
        sql.push_str(" AND kind = ?");
        values.push(SqlValue::Text(enum_text(kind)?));
    }
    if let Some(outcome) = &query.outcome {
        sql.push_str(" AND outcome = ?");
        values.push(SqlValue::Text(enum_text(outcome)?));
    }
    if let Some(from) = &query.from {
        sql.push_str(" AND at >= ?");
        values.push(SqlValue::Text(from.clone()));
    }
    if let Some(to) = &query.to {
        sql.push_str(" AND at <= ?");
        values.push(SqlValue::Text(to.clone()));
    }
    if let Some(cursor) = &query.cursor {
        sql.push_str(" AND seq < ?");
        values.push(SqlValue::Integer(i64::from(decode_cursor(cursor)?)));
    }
    sql.push_str(" ORDER BY seq DESC LIMIT ?");
    values.push(SqlValue::Integer(i64::from(limit) + 1));

    let mut statement = connection.prepare(&sql)?;
    let rows = statement
        .query_map(params_from_iter(values), row_to_stored)?
        .collect::<Result<Vec<_>, _>>()?;

    let has_more = rows.len() > limit as usize;
    let rows = rows.into_iter().take(limit as usize).collect::<Vec<_>>();
    let next_cursor = if has_more {
        rows.last().map(|row| encode_cursor(row.seq))
    } else {
        None
    };

    let entries = rows
        .into_iter()
        .map(StoredRow::into_entry)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(AuditPage {
        entries,
        next_cursor,
    })
}

/// Reads one entry by id.
pub fn get(connection: &Connection, entry_id: &str) -> Result<Option<AuditEntry>, AuditError> {
    let sql = format!(
        "SELECT {} FROM audit_entries WHERE entry_id = ?1",
        select_columns()
    );
    let stored = connection
        .query_row(&sql, [entry_id], row_to_stored)
        .optional()?;
    match stored {
        Some(row) => Ok(Some(row.into_entry()?)),
        None => Ok(None),
    }
}

/// Scans the whole ledger and reports the first broken link (§10.4).
pub fn verify(
    connection: &Connection,
    keys: Option<&AuditKeys>,
    directory: &Path,
) -> Result<AuditVerification, AuditError> {
    let checked_at = now_rfc3339_millis();
    let sql = format!(
        "SELECT {} FROM audit_entries ORDER BY seq ASC",
        select_columns()
    );
    let mut statement = connection.prepare(&sql)?;
    let rows = statement
        .query_map([], row_to_stored)?
        .collect::<Result<Vec<_>, _>>()?;

    let Some(keys) = keys else {
        // Without the chain key nothing about authenticity can be asserted.
        return Ok(AuditVerification {
            valid: false,
            checked_entries: 0,
            first_broken_seq: None,
            key_available: false,
            checked_at,
        });
    };

    let mut first_broken: Option<u32> = None;
    let mut expected_prev = GENESIS_HASH.to_string();

    for (index, row) in rows.iter().enumerate() {
        let expected_seq = index as u32 + 1;
        if row.seq != expected_seq {
            first_broken = Some(expected_seq);
            break;
        }
        if row.prev_hash != expected_prev {
            first_broken = Some(row.seq);
            break;
        }
        if !row.capabilities_are_canonical() {
            first_broken = Some(row.seq);
            break;
        }
        if row.hash_version != HASH_VERSION {
            first_broken = Some(row.seq);
            break;
        }
        let expected_hash = hmac_hex(
            keys.chain_key(),
            &format!("{CHAIN_DOMAIN}\n{}\n{}", row.prev_hash, row.payload()),
        );
        if expected_hash != row.hash {
            first_broken = Some(row.seq);
            break;
        }
        match (&row.command_ciphertext, &row.command_ciphertext_sha256) {
            (Some(ciphertext), Some(expected)) => {
                if sha256_hex(ciphertext) != *expected {
                    first_broken = Some(row.seq);
                    break;
                }
                let nonce = row.command_nonce.as_deref().unwrap_or_default();
                if !open_command(keys, &row.entry_id, row.seq, ciphertext, nonce) {
                    first_broken = Some(row.seq);
                    break;
                }
            }
            (None, None) => {}
            // A half-present ciphertext pair cannot be authentic.
            _ => {
                first_broken = Some(row.seq);
                break;
            }
        }
        expected_prev = row.hash.clone();
    }

    let max_seq = rows.last().map(|row| row.seq).unwrap_or(0);
    let mut valid = first_broken.is_none();

    match read_head(&head_path(directory))? {
        None => valid = false,
        Some(anchor) => {
            if anchor.hmac != head_hmac(keys, anchor.seq, &anchor.hash) {
                valid = false;
                first_broken = first_broken.or(Some(anchor.seq));
            }
            if anchor.seq > max_seq {
                // Tail deletion: the anchor remembers rows the database no longer
                // has. Point at the first missing seq (§10.4).
                valid = false;
                first_broken = first_broken.or(Some(max_seq.saturating_add(1)));
            } else if anchor.seq == 0 {
                if anchor.hash != GENESIS_HASH || max_seq != 0 {
                    valid = false;
                    first_broken = first_broken.or(Some(1));
                }
            } else {
                match rows.iter().find(|row| row.seq == anchor.seq) {
                    Some(row) if row.hash == anchor.hash => {}
                    _ => {
                        valid = false;
                        first_broken = first_broken.or(Some(anchor.seq));
                    }
                }
            }
        }
    }

    Ok(AuditVerification {
        valid,
        checked_entries: rows.len() as u32,
        first_broken_seq: first_broken,
        key_available: true,
        checked_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::open_in_memory;

    fn keys() -> AuditKeys {
        AuditKeys::derive(&[5u8; 32]).expect("derive")
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let directory =
            std::env::temp_dir().join(format!("signet-audit-test-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        directory
    }

    fn connection_entry<'a>(session: &'a str) -> NewEntry<'a> {
        NewEntry {
            kind: AuditKind::Connection,
            actor: AuditActor::Human,
            session_id: Some(session),
            host_id: Some("host-1"),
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
            outcome: AuditOutcome::Connected,
        }
    }

    #[test]
    fn appending_chains_rows_and_verify_passes() {
        let mut connection = open_in_memory().expect("db");
        let directory = temp_dir("chain");
        let keys = keys();
        reconcile_head(&connection, &keys, &directory).expect("reconcile");

        let first =
            append(&mut connection, &keys, &directory, connection_entry("s1")).expect("append");
        let second =
            append(&mut connection, &keys, &directory, connection_entry("s2")).expect("append");
        assert_eq!(first.seq, 1);
        assert_eq!(second.seq, 2);

        let verification = verify(&connection, Some(&keys), &directory).expect("verify");
        assert!(verification.valid);
        assert_eq!(verification.checked_entries, 2);
        assert_eq!(verification.first_broken_seq, None);
        assert!(verification.key_available);
    }

    #[test]
    fn every_row_stamps_the_live_policy_version() {
        // Guards the single-source rule: the column must follow the policy
        // engine, never a literal kept next to the insert statement.
        let mut connection = open_in_memory().expect("db");
        let directory = temp_dir("policy-version");
        let keys = keys();
        reconcile_head(&connection, &keys, &directory).expect("reconcile");
        append(&mut connection, &keys, &directory, connection_entry("s1")).expect("append");

        let stored: String = connection
            .query_row(
                "SELECT policy_version FROM audit_entries WHERE seq = 1",
                [],
                |row| row.get(0),
            )
            .expect("policy version column");
        assert_eq!(stored, crate::policy::POLICY_VERSION);
    }

    #[test]
    fn the_chain_is_verifiable_after_a_restart_with_the_same_keys() {
        let mut connection = open_in_memory().expect("db");
        let directory = temp_dir("restart");
        reconcile_head(&connection, &keys(), &directory).expect("reconcile");
        append(&mut connection, &keys(), &directory, connection_entry("s1")).expect("append");

        // Same master key, freshly derived: the chain still validates.
        let verification = verify(&connection, Some(&keys()), &directory).expect("verify");
        assert!(verification.valid);
    }

    #[test]
    fn a_different_key_breaks_verification() {
        let mut connection = open_in_memory().expect("db");
        let directory = temp_dir("other-key");
        let keys = keys();
        reconcile_head(&connection, &keys, &directory).expect("reconcile");
        append(&mut connection, &keys, &directory, connection_entry("s1")).expect("append");

        let other = AuditKeys::derive(&[6u8; 32]).expect("derive");
        let verification = verify(&connection, Some(&other), &directory).expect("verify");
        assert!(!verification.valid);
        assert_eq!(verification.first_broken_seq, Some(1));
    }

    #[test]
    fn sqlite_rejects_update_and_delete() {
        let mut connection = open_in_memory().expect("db");
        let directory = temp_dir("immutable");
        let keys = keys();
        reconcile_head(&connection, &keys, &directory).expect("reconcile");
        append(&mut connection, &keys, &directory, connection_entry("s1")).expect("append");

        let update = connection.execute("UPDATE audit_entries SET outcome = 'failed'", []);
        assert!(update.is_err(), "audit rows must not be updatable");
        let delete = connection.execute("DELETE FROM audit_entries", []);
        assert!(delete.is_err(), "audit rows must not be deletable");
    }

    #[test]
    fn deleting_the_tail_is_detected_by_the_head_anchor() {
        let mut connection = open_in_memory().expect("db");
        let directory = temp_dir("truncate");
        let keys = keys();
        reconcile_head(&connection, &keys, &directory).expect("reconcile");
        append(&mut connection, &keys, &directory, connection_entry("s1")).expect("append");
        append(&mut connection, &keys, &directory, connection_entry("s2")).expect("append");

        // Bypass the trigger the way an attacker with file access would.
        connection
            .execute_batch("DROP TRIGGER audit_entries_no_delete;")
            .expect("drop trigger");
        connection
            .execute("DELETE FROM audit_entries WHERE seq = 2", [])
            .expect("delete");

        let verification = verify(&connection, Some(&keys), &directory).expect("verify");
        assert!(!verification.valid);
        // The anchor remembered seq 2, which no longer exists.
        assert_eq!(verification.first_broken_seq, Some(2));
    }

    #[test]
    fn a_missing_anchor_is_never_valid() {
        let mut connection = open_in_memory().expect("db");
        let directory = temp_dir("no-anchor");
        let keys = keys();
        append(&mut connection, &keys, &directory, connection_entry("s1")).expect("append");

        // The row is intact, but without the anchor nothing rules out a deleted
        // tail, so verification must not claim success.
        std::fs::remove_file(head_path(&directory)).expect("remove head");
        let verification = verify(&connection, Some(&keys), &directory).expect("verify");
        assert!(!verification.valid);
    }

    #[test]
    fn verify_without_keys_reports_key_unavailable() {
        let mut connection = open_in_memory().expect("db");
        let directory = temp_dir("no-keys");
        let keys = keys();
        reconcile_head(&connection, &keys, &directory).expect("reconcile");
        append(&mut connection, &keys, &directory, connection_entry("s1")).expect("append");

        let verification = verify(&connection, None, &directory).expect("verify");
        assert!(!verification.valid);
        assert!(!verification.key_available);
        assert_eq!(verification.checked_entries, 0);
    }

    #[test]
    fn a_tampered_field_is_detected() {
        let mut connection = open_in_memory().expect("db");
        let directory = temp_dir("tamper");
        let keys = keys();
        reconcile_head(&connection, &keys, &directory).expect("reconcile");
        append(&mut connection, &keys, &directory, connection_entry("s1")).expect("append");

        // Drop the trigger and edit the host id: the HMAC no longer matches.
        connection
            .execute_batch("DROP TRIGGER audit_entries_no_update;")
            .expect("drop trigger");
        connection
            .execute(
                "UPDATE audit_entries SET host_id = 'host-2' WHERE seq = 1",
                [],
            )
            .expect("update");

        let verification = verify(&connection, Some(&keys), &directory).expect("verify");
        assert!(!verification.valid);
        assert_eq!(verification.first_broken_seq, Some(1));
    }

    #[test]
    fn command_plaintext_is_encrypted_and_only_redacted_text_is_stored() {
        let mut connection = open_in_memory().expect("db");
        let directory = temp_dir("command");
        let keys = keys();
        reconcile_head(&connection, &keys, &directory).expect("reconcile");

        let mut entry = connection_entry("s1");
        entry.kind = AuditKind::Proposal;
        entry.command = Some("mysql -u root --password=hunter2 /var/www");
        append(&mut connection, &keys, &directory, entry).expect("append");

        let entry = get(
            &connection,
            &list(&connection, &AuditQuery::default())
                .expect("list")
                .entries[0]
                .entry_id,
        )
        .expect("get")
        .expect("entry");
        let command = entry.command.expect("redacted command");
        assert!(command.contains("--password=<redacted>"));
        assert!(!command.contains("hunter2"));

        // The raw row holds ciphertext and never the plaintext.
        let ciphertext: Vec<u8> = connection
            .query_row(
                "SELECT command_ciphertext FROM audit_entries WHERE seq = 1",
                [],
                |row| row.get(0),
            )
            .expect("ciphertext");
        assert!(!String::from_utf8_lossy(&ciphertext).contains("hunter2"));
        assert!(
            verify(&connection, Some(&keys), &directory)
                .expect("verify")
                .valid
        );
    }

    #[test]
    fn list_filters_and_paginates_newest_first() {
        let mut connection = open_in_memory().expect("db");
        let directory = temp_dir("list");
        let keys = keys();
        reconcile_head(&connection, &keys, &directory).expect("reconcile");
        for session in ["s1", "s2", "s3"] {
            append(
                &mut connection,
                &keys,
                &directory,
                connection_entry(session),
            )
            .expect("append");
        }

        let page = list(
            &connection,
            &AuditQuery {
                limit: Some(2),
                ..AuditQuery::default()
            },
        )
        .expect("list");
        assert_eq!(page.entries.len(), 2);
        // Newest first.
        assert_eq!(page.entries[0].seq, 3);
        assert_eq!(page.entries[1].seq, 2);
        let cursor = page.next_cursor.expect("cursor");

        let next = list(
            &connection,
            &AuditQuery {
                cursor: Some(cursor),
                limit: Some(2),
                ..AuditQuery::default()
            },
        )
        .expect("list");
        assert_eq!(next.entries.len(), 1);
        assert_eq!(next.entries[0].seq, 1);
        assert_eq!(next.next_cursor, None);

        let filtered = list(
            &connection,
            &AuditQuery {
                session_id: Some("s2".to_string()),
                ..AuditQuery::default()
            },
        )
        .expect("list");
        assert_eq!(filtered.entries.len(), 1);
        assert_eq!(filtered.entries[0].session_id.as_deref(), Some("s2"));

        // Outcome filtering is exact (contract §5.5): every seeded row is a
        // `connection/connected` entry, so other outcomes match nothing.
        let connected = list(
            &connection,
            &AuditQuery {
                outcome: Some(AuditOutcome::Connected),
                ..AuditQuery::default()
            },
        )
        .expect("list");
        assert_eq!(connected.entries.len(), 3);
        let denied = list(
            &connection,
            &AuditQuery {
                outcome: Some(AuditOutcome::Denied),
                ..AuditQuery::default()
            },
        )
        .expect("list");
        assert!(denied.entries.is_empty());
    }

    #[test]
    fn an_invalid_cursor_or_limit_is_rejected() {
        let connection = open_in_memory().expect("db");
        assert!(list(
            &connection,
            &AuditQuery {
                cursor: Some("not-a-cursor".to_string()),
                ..AuditQuery::default()
            },
        )
        .is_err());
        assert!(list(
            &connection,
            &AuditQuery {
                limit: Some(0),
                ..AuditQuery::default()
            },
        )
        .is_err());
        assert!(list(
            &connection,
            &AuditQuery {
                limit: Some(MAX_LIMIT + 1),
                ..AuditQuery::default()
            },
        )
        .is_err());
    }

    #[test]
    fn get_returns_none_for_an_unknown_entry() {
        let connection = open_in_memory().expect("db");
        assert!(get(&connection, "missing").expect("get").is_none());
    }

    #[test]
    fn reconcile_repairs_a_database_ahead_of_the_anchor() {
        let mut connection = open_in_memory().expect("db");
        let directory = temp_dir("reconcile");
        let keys = keys();
        reconcile_head(&connection, &keys, &directory).expect("reconcile");
        append(&mut connection, &keys, &directory, connection_entry("s1")).expect("append");

        // A real crash window leaves the *previous* anchor behind, because
        // `write_head` replaces the file by an atomic rename and never deletes
        // it. Rewind the anchor to seq 0 to model "commit landed, anchor did
        // not".
        write_head(&head_path(&directory), &keys, 0, GENESIS_HASH).expect("rewind head");
        reconcile_head(&connection, &keys, &directory).expect("reconcile");

        assert!(
            verify(&connection, Some(&keys), &directory)
                .expect("verify")
                .valid
        );
    }

    /// Deleting the tail row must not be launderable by simply appending again.
    /// Before this was covered, the next append rewound `audit.head` to a lower
    /// `seq` and `verify` went straight back to `valid: true`.
    #[test]
    fn appending_after_a_tail_delete_is_refused_and_stays_detectable() {
        let mut connection = open_in_memory().expect("db");
        let directory = temp_dir("truncation");
        let keys = keys();
        reconcile_head(&connection, &keys, &directory).expect("reconcile");
        for session in ["s1", "s2", "s3"] {
            append(
                &mut connection,
                &keys,
                &directory,
                connection_entry(session),
            )
            .expect("append");
        }
        assert!(
            verify(&connection, Some(&keys), &directory)
                .expect("verify")
                .valid
        );

        // An attacker removes the last row (the trigger is the only thing in the
        // way, and an attacker with file access can drop it).
        connection
            .execute_batch(
                "DROP TRIGGER audit_entries_no_delete; \
                 DELETE FROM audit_entries WHERE seq = 3;",
            )
            .expect("tamper");
        let broken = verify(&connection, Some(&keys), &directory).expect("verify");
        assert!(!broken.valid, "the truncation must be visible");
        assert_eq!(broken.first_broken_seq, Some(3));

        // The next append must refuse, so the anchor keeps pointing at seq 3.
        let refused = append(&mut connection, &keys, &directory, connection_entry("s3"));
        assert!(
            matches!(refused, Err(AuditError::Truncated)),
            "append after truncation must fail closed, got {refused:?}"
        );

        // Still detectable afterwards: nothing rewound the evidence.
        let after = verify(&connection, Some(&keys), &directory).expect("verify");
        assert!(!after.valid);
        assert_eq!(after.first_broken_seq, Some(3));
        assert_eq!(after.checked_entries, 2);
    }

    /// Deleting the anchor file is not a crash window either: `write_head` is an
    /// atomic rename, so a crash leaves the previous anchor, never none.
    #[test]
    fn a_missing_anchor_over_stored_rows_is_tampering() {
        let mut connection = open_in_memory().expect("db");
        let directory = temp_dir("missing-anchor");
        let keys = keys();
        reconcile_head(&connection, &keys, &directory).expect("reconcile");
        append(&mut connection, &keys, &directory, connection_entry("s1")).expect("append");

        std::fs::remove_file(head_path(&directory)).expect("remove head");
        // Reconciliation must not recreate it over a populated ledger.
        reconcile_head(&connection, &keys, &directory).expect("reconcile");
        assert!(
            !head_path(&directory).exists(),
            "the anchor must stay missing so the tampering remains visible"
        );

        let verification = verify(&connection, Some(&keys), &directory).expect("verify");
        assert!(!verification.valid);

        assert!(matches!(
            append(&mut connection, &keys, &directory, connection_entry("s2")),
            Err(AuditError::Truncated)
        ));
    }

    #[test]
    fn an_empty_ledger_with_its_seed_anchor_verifies() {
        let connection = open_in_memory().expect("db");
        let directory = temp_dir("empty");
        let keys = keys();
        reconcile_head(&connection, &keys, &directory).expect("reconcile");

        let verification = verify(&connection, Some(&keys), &directory).expect("verify");
        assert!(verification.valid);
        assert_eq!(verification.checked_entries, 0);
    }
}
