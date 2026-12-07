//! Host metadata persistence (`contract.md` §5.1, P1b).
//!
//! Scope: the `hosts` table only. This module stores metadata and a private key
//! *path*, never key material, passwords or passphrases. `CredentialStatus` is
//! composed by the command layer from the in-memory credential store, so nothing
//! secret is ever written here.
//!
//! Every function takes `&Connection` rather than owning one. The caller owns
//! locking and decides whether to run the call on a blocking thread; this module
//! stays free of async and of Tauri.
//!
//! The command layer (`hosts_*`) is not wired to these functions yet, so the
//! whole surface is currently unexercised outside tests.

#![allow(dead_code)] // Consumed by `commands::hosts_*` in the next P1b step.

use rusqlite::{params, Connection, Error as SqliteError, ErrorCode, OptionalExtension};

use crate::storage::{now_rfc3339_millis, StorageError};
use crate::types::hosts::{AuthKind, HostInput};

/// One persisted host row, without the runtime-only fields.
///
/// `credential` and `connection` are deliberately absent: they reflect live
/// process state, not durable metadata, and must not be read back from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostRow {
    pub host_id: String,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_kind: AuthKind,
    pub key_path: Option<String>,
    pub last_connected_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// Derived from the `known_hosts` table; `None` until P1c records a key.
    pub known_host_fingerprint: Option<String>,
}

impl HostRow {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        let auth_kind = match row.get::<_, String>("auth_kind")?.as_str() {
            "password" => AuthKind::Password,
            "privateKey" => AuthKind::PrivateKey,
            // The column has a CHECK constraint, so this is unreachable unless
            // the database was modified out of band. Fail instead of guessing.
            other => {
                return Err(SqliteError::InvalidColumnType(
                    0,
                    format!("auth_kind: unknown value {other:?}"),
                    rusqlite::types::Type::Text,
                ))
            }
        };
        Ok(Self {
            host_id: row.get("host_id")?,
            label: row.get("label")?,
            host: row.get("host")?,
            port: row.get("port")?,
            username: row.get("username")?,
            auth_kind,
            key_path: row.get("key_path")?,
            last_connected_at: row.get("last_connected_at")?,
            created_at: row.get("created_at")?,
            updated_at: row.get("updated_at")?,
            known_host_fingerprint: row.get("known_host_fingerprint")?,
        })
    }
}

/// `authKind` is stored as the same literal the IPC contract uses, so a row is
/// readable without a lookup table.
fn auth_kind_str(kind: AuthKind) -> &'static str {
    match kind {
        AuthKind::Password => "password",
        AuthKind::PrivateKey => "privateKey",
    }
}

/// Case-insensitive fold used for the uniqueness indexes.
///
/// `to_lowercase` (not `to_ascii_lowercase`) so non-ASCII labels cannot collide
/// by differing only in case.
fn fold(value: &str) -> String {
    value.to_lowercase()
}

/// Trims and rejects values the schema would otherwise accept.
///
/// This is defensive only: `contract.md` puts user-facing validation in the
/// command layer, which reports `invalidArgument` with a `field` locator.
fn normalize_input(input: &HostInput) -> Result<HostInput, StorageError> {
    let label = input.label.trim();
    let host = input.host.trim();
    let username = input.username.trim();

    let field = if label.is_empty() || label.chars().count() > 64 {
        Some("label")
    } else if host.is_empty() || host.chars().count() > 255 {
        Some("host")
    } else if username.is_empty() || username.chars().count() > 64 {
        Some("username")
    } else {
        None
    };
    if let Some(field) = field {
        return Err(StorageError::InvalidField(field));
    }
    if !(1..=65535).contains(&input.port) {
        return Err(StorageError::InvalidField("port"));
    }

    // Control characters (including newlines) must never reach storage. Beyond
    // being unrenderable, a newline in `host` would let the best-effort
    // `~/.ssh/known_hosts` mirror write an extra, attacker-shaped line into a
    // file other tools trust. The mock already rejected these; leaving the real
    // side laxer meant a value could pass tests and still be stored.
    if [label, host, username]
        .iter()
        .any(|value| value.chars().any(char::is_control))
    {
        let field = if label.chars().any(char::is_control) {
            "label"
        } else if host.chars().any(char::is_control) {
            "host"
        } else {
            "username"
        };
        return Err(StorageError::InvalidField(field));
    }

    // A host name is a name, not a URL: whitespace, path separators, userinfo
    // and `#` all mean the connection layer would reinterpret it.
    if host.chars().any(|character| {
        character.is_whitespace() || matches!(character, '/' | '@' | '?' | '#' | '<' | '>' | '\\')
    }) {
        return Err(StorageError::InvalidField("host"));
    }

    // A password host has no key path; a private key host must have one.
    let key_path = match input.auth_kind {
        AuthKind::Password => None,
        AuthKind::PrivateKey => {
            let path = input.key_path.as_deref().map(str::trim).unwrap_or("");
            if path.is_empty() {
                return Err(StorageError::InvalidField("keyPath"));
            }
            if path.chars().any(char::is_control) {
                return Err(StorageError::InvalidField("keyPath"));
            }
            Some(path.to_string())
        }
    };

    Ok(HostInput {
        label: label.to_string(),
        host: host.to_string(),
        port: input.port,
        username: username.to_string(),
        auth_kind: input.auth_kind,
        key_path,
    })
}

/// Maps a uniqueness violation to the contract's `conflict` error with the
/// offending field, instead of leaking SQLite's index name to the webview.
fn map_constraint(error: SqliteError) -> StorageError {
    if let SqliteError::SqliteFailure(inner, Some(message)) = &error {
        if inner.code == ErrorCode::ConstraintViolation {
            if message.contains("label_folded") {
                return StorageError::Conflict("label");
            }
            if message.contains("host_folded") {
                return StorageError::Conflict("host");
            }
        }
    }
    StorageError::Sqlite(error.to_string())
}

const SELECT_COLUMNS: &str = "
    SELECT h.host_id, h.label, h.host, h.port, h.username, h.auth_kind, h.key_path,
           h.last_connected_at, h.created_at, h.updated_at,
           (SELECT k.fingerprint_sha256
              FROM known_hosts k
             WHERE k.host_folded = h.host_folded AND k.port = h.port
             ORDER BY k.added_at DESC
             LIMIT 1) AS known_host_fingerprint
      FROM hosts h
";

/// Lists hosts ordered by label, case-insensitively.
pub fn list(connection: &Connection) -> Result<Vec<HostRow>, StorageError> {
    let sql = format!("{SELECT_COLUMNS} ORDER BY h.label_folded ASC, h.host_id ASC");
    let mut statement = connection.prepare(&sql)?;
    let rows = statement
        .query_map([], HostRow::from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Returns one host, or `None` when it does not exist.
///
/// `None` rather than an error: the command layer decides whether a missing row
/// is `notFound` (it always is today) or a benign race.
pub fn get(connection: &Connection, host_id: &str) -> Result<Option<HostRow>, StorageError> {
    let sql = format!("{SELECT_COLUMNS} WHERE h.host_id = ?1");
    let row = connection
        .query_row(&sql, params![host_id], HostRow::from_row)
        .optional()?;
    Ok(row)
}

/// Inserts a new host and returns the stored row.
///
/// The `host_id` is generated here, never accepted from the webview.
pub fn create(connection: &Connection, input: &HostInput) -> Result<HostRow, StorageError> {
    let value = normalize_input(input)?;
    let host_id = uuid::Uuid::new_v4().to_string();
    let now = now_rfc3339_millis();

    connection
        .execute(
            "INSERT INTO hosts (
                 host_id, label, label_folded, host, host_folded, port, username,
                 auth_kind, key_path, last_connected_at, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10, ?10)",
            params![
                host_id,
                value.label,
                fold(&value.label),
                value.host,
                fold(&value.host),
                value.port,
                value.username,
                auth_kind_str(value.auth_kind),
                value.key_path,
                now,
            ],
        )
        .map_err(map_constraint)?;

    get(connection, &host_id)?.ok_or_else(|| {
        // The row was inserted in the same transaction-less call and the id is
        // freshly generated, so a miss here means the database is unusable.
        StorageError::Sqlite("inserted host could not be read back".to_string())
    })
}

/// Updates metadata for an existing host.
///
/// Credential invalidation (changed `authKind` / `keyPath`) is **not** done here:
/// secrets live in the credential store, and the command layer must clear them
/// atomically with this write.
pub fn update(
    connection: &Connection,
    host_id: &str,
    input: &HostInput,
) -> Result<Option<HostRow>, StorageError> {
    let value = normalize_input(input)?;
    let affected = connection
        .execute(
            "UPDATE hosts
                SET label = ?2, label_folded = ?3, host = ?4, host_folded = ?5,
                    port = ?6, username = ?7, auth_kind = ?8, key_path = ?9,
                    updated_at = ?10
              WHERE host_id = ?1",
            params![
                host_id,
                value.label,
                fold(&value.label),
                value.host,
                fold(&value.host),
                value.port,
                value.username,
                auth_kind_str(value.auth_kind),
                value.key_path,
                now_rfc3339_millis(),
            ],
        )
        .map_err(map_constraint)?;

    if affected == 0 {
        return Ok(None);
    }
    get(connection, host_id)
}

/// Records a successful connection time.
///
/// `updated_at` is deliberately untouched: connecting is not an edit, and the
/// host list sorts on the label, not on activity.
pub fn mark_connected(
    connection: &Connection,
    host_id: &str,
    at: &str,
) -> Result<(), StorageError> {
    connection.execute(
        "UPDATE hosts SET last_connected_at = ?2 WHERE host_id = ?1",
        params![host_id, at],
    )?;
    Ok(())
}

/// Deletes a host. Returns `false` when it was already gone.
///
/// The `hostInUse` check needs live session state, so it belongs to the command
/// layer; this function only deletes metadata.
pub fn delete(connection: &Connection, host_id: &str) -> Result<bool, StorageError> {
    let affected = connection.execute("DELETE FROM hosts WHERE host_id = ?1", params![host_id])?;
    Ok(affected > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::open_in_memory;

    fn sample(label: &str, host: &str) -> HostInput {
        HostInput {
            label: label.to_string(),
            host: host.to_string(),
            port: 22,
            username: "demo".to_string(),
            auth_kind: AuthKind::PrivateKey,
            key_path: Some("~/.ssh/id_ed25519".to_string()),
        }
    }

    #[test]
    fn create_then_get_round_trips_every_field() {
        let connection = open_in_memory().unwrap();
        let created = create(&connection, &sample("演示服务器", "demo.example")).unwrap();

        assert!(!created.host_id.is_empty());
        assert_eq!(created.label, "演示服务器");
        assert_eq!(created.host, "demo.example");
        assert_eq!(created.port, 22);
        assert_eq!(created.username, "demo");
        assert_eq!(created.auth_kind, AuthKind::PrivateKey);
        assert_eq!(created.key_path.as_deref(), Some("~/.ssh/id_ed25519"));
        assert_eq!(created.last_connected_at, None);
        // No known_hosts row exists until P1c.
        assert_eq!(created.known_host_fingerprint, None);
        assert!(created.created_at.ends_with('Z'));
        assert!(
            created.created_at.contains('.'),
            "timestamp needs milliseconds"
        );
        assert_eq!(created.created_at, created.updated_at);

        let fetched = get(&connection, &created.host_id).unwrap().unwrap();
        assert_eq!(fetched, created);
    }

    #[test]
    fn get_missing_host_returns_none() {
        let connection = open_in_memory().unwrap();
        assert_eq!(get(&connection, "does-not-exist").unwrap(), None);
    }

    #[test]
    fn mark_connected_records_the_time_without_touching_updated_at() {
        let connection = open_in_memory().unwrap();
        let created = create(&connection, &sample("演示服务器", "demo.example")).unwrap();
        assert_eq!(created.last_connected_at, None);

        let stamp = "2026-11-27T10:00:00.000Z";
        mark_connected(&connection, &created.host_id, stamp).unwrap();

        let fetched = get(&connection, &created.host_id).unwrap().unwrap();
        assert_eq!(fetched.last_connected_at.as_deref(), Some(stamp));
        // Connecting is not an edit.
        assert_eq!(fetched.updated_at, created.updated_at);
    }

    #[test]
    fn list_is_sorted_by_folded_label() {
        let connection = open_in_memory().unwrap();
        create(&connection, &sample("Zulu", "z.example")).unwrap();
        create(&connection, &sample("alpha", "a.example")).unwrap();
        create(&connection, &sample("Mike", "m.example")).unwrap();

        let labels: Vec<_> = list(&connection)
            .unwrap()
            .into_iter()
            .map(|r| r.label)
            .collect();
        assert_eq!(labels, vec!["alpha", "Mike", "Zulu"]);
    }

    #[test]
    fn duplicate_label_is_rejected_case_insensitively() {
        let connection = open_in_memory().unwrap();
        create(&connection, &sample("Prod", "one.example")).unwrap();
        let error = create(&connection, &sample("prod", "two.example")).unwrap_err();
        assert_eq!(error, StorageError::Conflict("label"));
    }

    #[test]
    fn duplicate_host_port_username_is_rejected() {
        let connection = open_in_memory().unwrap();
        create(&connection, &sample("first", "same.example")).unwrap();
        let error = create(&connection, &sample("second", "same.example")).unwrap_err();
        assert_eq!(error, StorageError::Conflict("host"));
    }

    #[test]
    fn same_host_on_different_port_is_allowed() {
        let connection = open_in_memory().unwrap();
        create(&connection, &sample("first", "same.example")).unwrap();
        let mut other = sample("second", "same.example");
        other.port = 2222;
        assert!(create(&connection, &other).is_ok());
    }

    #[test]
    fn input_is_trimmed_before_storage() {
        let connection = open_in_memory().unwrap();
        let mut input = sample("  padded  ", "  host.example  ");
        input.username = "  demo  ".to_string();
        let created = create(&connection, &input).unwrap();
        assert_eq!(created.label, "padded");
        assert_eq!(created.host, "host.example");
        assert_eq!(created.username, "demo");
    }

    #[test]
    fn blank_fields_are_rejected_with_a_field_locator() {
        let connection = open_in_memory().unwrap();
        let mut input = sample("", "host.example");
        assert_eq!(
            create(&connection, &input).unwrap_err(),
            StorageError::InvalidField("label")
        );

        input = sample("ok", "   ");
        assert_eq!(
            create(&connection, &input).unwrap_err(),
            StorageError::InvalidField("host")
        );

        input = sample("ok", "host.example");
        input.username = String::new();
        assert_eq!(
            create(&connection, &input).unwrap_err(),
            StorageError::InvalidField("username")
        );
    }

    /// Control characters must never reach storage. A newline in `host` would
    /// otherwise let the `~/.ssh/known_hosts` mirror write an extra forged line
    /// into a file OpenSSH trusts.
    #[test]
    fn control_characters_are_rejected_in_every_text_field() {
        let connection = open_in_memory().unwrap();

        let mut input = sample("ok", "host.example");
        input.host = "good.example\nevil.example ssh-ed25519 AAAA".to_string();
        assert_eq!(
            create(&connection, &input).unwrap_err(),
            StorageError::InvalidField("host")
        );

        let mut input = sample("ok", "host.example");
        input.label = "line\nbreak".to_string();
        assert_eq!(
            create(&connection, &input).unwrap_err(),
            StorageError::InvalidField("label")
        );

        let mut input = sample("ok", "host.example");
        input.username = "user\u{7}".to_string();
        assert_eq!(
            create(&connection, &input).unwrap_err(),
            StorageError::InvalidField("username")
        );

        let mut input = sample("key-host", "key.example");
        input.key_path = Some("/home/u/.ssh/id\n_rsa".to_string());
        assert_eq!(
            create(&connection, &input).unwrap_err(),
            StorageError::InvalidField("keyPath")
        );
    }

    /// A host is a name, not a URL. Shape characters that the connection layer
    /// would reinterpret are rejected, matching what the mock has always done.
    #[test]
    fn host_shape_is_rejected_the_same_way_the_mock_does() {
        let connection = open_in_memory().unwrap();
        for host in [
            "user@host.example",
            "https://host.example",
            "host.example/path",
            "host?q=1",
            "host#frag",
            "host example",
        ] {
            let input = sample("ok", host);
            assert_eq!(
                create(&connection, &input).unwrap_err(),
                StorageError::InvalidField("host"),
                "{host} must be rejected"
            );
        }
        // Ordinary names, absolute paths and IPv4/IPv6 literals still work.
        for host in ["host.example", "10.0.0.1", "::1", "[::1]"] {
            let input = sample(host, host);
            assert!(
                create(&connection, &input).is_ok(),
                "{host} must be accepted"
            );
        }
    }

    #[test]
    fn password_auth_never_persists_a_key_path() {
        let connection = open_in_memory().unwrap();
        let mut input = sample("pw-host", "pw.example");
        input.auth_kind = AuthKind::Password;
        input.key_path = Some("/should/be/dropped".to_string());
        let created = create(&connection, &input).unwrap();
        assert_eq!(created.key_path, None);
    }

    #[test]
    fn private_key_auth_requires_a_key_path() {
        let connection = open_in_memory().unwrap();
        let mut input = sample("key-host", "key.example");
        input.key_path = None;
        assert_eq!(
            create(&connection, &input).unwrap_err(),
            StorageError::InvalidField("keyPath")
        );
    }

    #[test]
    fn update_replaces_metadata_and_bumps_updated_at() {
        let connection = open_in_memory().unwrap();
        let created = create(&connection, &sample("before", "old.example")).unwrap();

        let mut change = sample("after", "new.example");
        change.port = 2200;
        let updated = update(&connection, &created.host_id, &change)
            .unwrap()
            .unwrap();

        assert_eq!(updated.host_id, created.host_id);
        assert_eq!(updated.label, "after");
        assert_eq!(updated.host, "new.example");
        assert_eq!(updated.port, 2200);
        assert_eq!(updated.created_at, created.created_at);
    }

    #[test]
    fn update_of_unknown_host_returns_none() {
        let connection = open_in_memory().unwrap();
        assert_eq!(
            update(&connection, "missing", &sample("x", "x.example")).unwrap(),
            None
        );
    }

    #[test]
    fn update_allows_keeping_its_own_label() {
        let connection = open_in_memory().unwrap();
        let created = create(&connection, &sample("same", "a.example")).unwrap();
        // Renaming nothing must not trip the unique index against itself.
        assert!(update(&connection, &created.host_id, &sample("same", "a.example")).is_ok());
    }

    #[test]
    fn update_cannot_take_another_hosts_label() {
        let connection = open_in_memory().unwrap();
        create(&connection, &sample("taken", "a.example")).unwrap();
        let second = create(&connection, &sample("mine", "b.example")).unwrap();
        let error =
            update(&connection, &second.host_id, &sample("taken", "b.example")).unwrap_err();
        assert_eq!(error, StorageError::Conflict("label"));
    }

    #[test]
    fn delete_reports_whether_a_row_existed() {
        let connection = open_in_memory().unwrap();
        let created = create(&connection, &sample("gone", "g.example")).unwrap();
        assert!(delete(&connection, &created.host_id).unwrap());
        assert!(!delete(&connection, &created.host_id).unwrap());
        assert_eq!(get(&connection, &created.host_id).unwrap(), None);
    }

    #[test]
    fn delete_frees_the_label_for_reuse() {
        let connection = open_in_memory().unwrap();
        let first = create(&connection, &sample("reuse", "a.example")).unwrap();
        delete(&connection, &first.host_id).unwrap();
        assert!(create(&connection, &sample("reuse", "b.example")).is_ok());
    }

    #[test]
    fn unknown_auth_kind_in_the_table_is_an_error_not_a_guess() {
        let connection = open_in_memory().unwrap();
        let created = create(&connection, &sample("tampered", "t.example")).unwrap();
        // Simulate out-of-band modification that the CHECK constraint would
        // normally prevent on insert; read paths must still refuse to guess.
        connection
            .execute_batch("PRAGMA ignore_check_constraints = ON;")
            .unwrap();
        connection
            .execute(
                "UPDATE hosts SET auth_kind = 'nonsense' WHERE host_id = ?1",
                params![created.host_id],
            )
            .unwrap();

        assert!(matches!(
            get(&connection, &created.host_id),
            Err(StorageError::Sqlite(_))
        ));
    }
}
