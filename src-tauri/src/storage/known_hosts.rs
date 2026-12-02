//! Authoritative known-hosts store (`contract.md` §5.2, P1c).
//!
//! The application database is the source of truth for trusted host keys. This
//! module is deliberately small: upsert, lookup, and delete. It never touches
//! files — the `~/.ssh/known_hosts` mirror lives in the SSH layer, because a
//! mirror failure must not affect trust decisions recorded here.

use rusqlite::{params, Connection, OptionalExtension};

use crate::storage::{now_rfc3339_millis, StorageError};

/// A trusted host key as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownHostKey {
    pub host: String,
    pub port: u16,
    pub key_type: String,
    pub fingerprint_sha256: String,
    pub added_at: String,
}

fn fold(value: &str) -> String {
    value.to_lowercase()
}

/// Inserts or replaces the trusted key for `(host, port, keyType)`.
///
/// Replacing is correct here: this is only called after the user explicitly
/// approved this exact fingerprint, and a host may legitimately rotate from one
/// key type to another during the trusted re-add flow.
pub fn upsert(
    connection: &Connection,
    host: &str,
    port: u16,
    key_type: &str,
    fingerprint_sha256: &str,
    added_at: &str,
) -> Result<(), StorageError> {
    let host = host.trim();
    let key_type = key_type.trim();
    let fingerprint_sha256 = fingerprint_sha256.trim();
    if host.is_empty() || key_type.is_empty() || fingerprint_sha256.is_empty() {
        return Err(StorageError::InvalidField("hostKey"));
    }

    connection.execute(
        "INSERT INTO known_hosts (host_folded, host, port, key_type, fingerprint_sha256, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(host_folded, port, key_type)
         DO UPDATE SET fingerprint_sha256 = excluded.fingerprint_sha256,
                       host = excluded.host,
                       added_at = excluded.added_at",
        params![
            fold(host),
            host,
            port,
            key_type,
            fingerprint_sha256,
            added_at
        ],
    )?;
    Ok(())
}

/// Looks up a stored key for the given key type.
#[cfg_attr(not(test), allow(dead_code))] // exercised by tests; first_for_host serves IPC
pub fn get(
    connection: &Connection,
    host: &str,
    port: u16,
    key_type: &str,
) -> Result<Option<KnownHostKey>, StorageError> {
    let row = connection
        .query_row(
            "SELECT host, port, key_type, fingerprint_sha256, added_at
               FROM known_hosts
              WHERE host_folded = ?1 AND port = ?2 AND key_type = ?3",
            params![fold(host.trim()), port, key_type.trim()],
            |row| {
                Ok(KnownHostKey {
                    host: row.get("host")?,
                    port: row.get("port")?,
                    key_type: row.get("key_type")?,
                    fingerprint_sha256: row.get("fingerprint_sha256")?,
                    added_at: row.get("added_at")?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

/// Returns the most recently added key for a host/port, whatever its key type.
///
/// Used at connect time: the server's key algorithm is unknown before the
/// handshake, so the caller compares whatever is stored against what the server
/// presented. `None` means the host has never been trusted.
pub fn first_for_host(
    connection: &Connection,
    host: &str,
    port: u16,
) -> Result<Option<KnownHostKey>, StorageError> {
    let row = connection
        .query_row(
            "SELECT host, port, key_type, fingerprint_sha256, added_at
               FROM known_hosts
              WHERE host_folded = ?1 AND port = ?2
              ORDER BY added_at DESC
              LIMIT 1",
            params![fold(host.trim()), port],
            |row| {
                Ok(KnownHostKey {
                    host: row.get("host")?,
                    port: row.get("port")?,
                    key_type: row.get("key_type")?,
                    fingerprint_sha256: row.get("fingerprint_sha256")?,
                    added_at: row.get("added_at")?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

/// Removes every stored key for a host/port pair.
///
/// Used when a host is deleted: re-adding it must produce a fresh unknown-host
/// challenge rather than silently reusing the old trust.
pub fn delete_for_host(
    connection: &Connection,
    host: &str,
    port: u16,
) -> Result<usize, StorageError> {
    let affected = connection.execute(
        "DELETE FROM known_hosts WHERE host_folded = ?1 AND port = ?2",
        params![fold(host.trim()), port],
    )?;
    Ok(affected)
}

/// Verifies that `fingerprint_sha256` matches what is stored.
///
/// Returns:
/// - `Ok(Some(true))` — matches;
/// - `Ok(Some(false))` — stored key exists but differs (a **changed** key);
/// - `Ok(None)` — nothing stored yet (an **unknown** host).
///
/// The command layer compares `first_for_host` directly today; this stays as the
/// explicit intent-revealing helper for the P1d terminal re-check and for tests.
#[cfg_attr(not(test), allow(dead_code))]
pub fn verify(
    connection: &Connection,
    host: &str,
    port: u16,
    key_type: &str,
    fingerprint_sha256: &str,
) -> Result<Option<bool>, StorageError> {
    let stored = get(connection, host, port, key_type)?;
    Ok(stored.map(|key| key.fingerprint_sha256 == fingerprint_sha256.trim()))
}

/// Timestamp helper so callers do not each format their own.
#[cfg_attr(not(test), allow(dead_code))] // tests only; callers pass an explicit stamp
pub fn stamp() -> String {
    now_rfc3339_millis()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::open_in_memory;

    #[test]
    fn verify_returns_none_for_an_unknown_host() {
        let connection = open_in_memory().unwrap();
        assert_eq!(
            verify(&connection, "new.example", 22, "ssh-ed25519", "SHA256:abc").unwrap(),
            None
        );
    }

    #[test]
    fn upsert_then_verify_matches() {
        let connection = open_in_memory().unwrap();
        upsert(
            &connection,
            "host.example",
            22,
            "ssh-ed25519",
            "SHA256:abc",
            &stamp(),
        )
        .unwrap();

        assert_eq!(
            verify(&connection, "host.example", 22, "ssh-ed25519", "SHA256:abc").unwrap(),
            Some(true)
        );
    }

    #[test]
    fn verify_detects_a_changed_key() {
        let connection = open_in_memory().unwrap();
        upsert(
            &connection,
            "host.example",
            22,
            "ssh-ed25519",
            "SHA256:old",
            &stamp(),
        )
        .unwrap();

        // Same host and key type, different fingerprint: this is the MITM signal.
        assert_eq!(
            verify(&connection, "host.example", 22, "ssh-ed25519", "SHA256:new").unwrap(),
            Some(false)
        );
    }

    #[test]
    fn host_lookup_is_case_insensitive_but_port_sensitive() {
        let connection = open_in_memory().unwrap();
        upsert(
            &connection,
            "Host.Example",
            22,
            "ssh-ed25519",
            "SHA256:abc",
            &stamp(),
        )
        .unwrap();

        assert!(get(&connection, "host.example", 22, "ssh-ed25519")
            .unwrap()
            .is_some());
        // A different port is a different trust decision.
        assert!(get(&connection, "host.example", 2222, "ssh-ed25519")
            .unwrap()
            .is_none());
    }

    #[test]
    fn different_key_types_are_tracked_separately() {
        let connection = open_in_memory().unwrap();
        upsert(&connection, "h", 22, "ssh-ed25519", "SHA256:ed", &stamp()).unwrap();
        upsert(&connection, "h", 22, "rsa-sha2-512", "SHA256:rsa", &stamp()).unwrap();

        assert_eq!(
            verify(&connection, "h", 22, "ssh-ed25519", "SHA256:ed").unwrap(),
            Some(true)
        );
        assert_eq!(
            verify(&connection, "h", 22, "rsa-sha2-512", "SHA256:rsa").unwrap(),
            Some(true)
        );
    }

    #[test]
    fn upsert_replaces_the_existing_fingerprint() {
        let connection = open_in_memory().unwrap();
        upsert(&connection, "h", 22, "ssh-ed25519", "SHA256:old", &stamp()).unwrap();
        upsert(&connection, "h", 22, "ssh-ed25519", "SHA256:new", &stamp()).unwrap();

        // Only one row, holding the newest approved key.
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM known_hosts", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(
            verify(&connection, "h", 22, "ssh-ed25519", "SHA256:new").unwrap(),
            Some(true)
        );
    }

    #[test]
    fn deleting_a_host_drops_its_keys_so_it_is_unknown_again() {
        let connection = open_in_memory().unwrap();
        upsert(&connection, "h", 22, "ssh-ed25519", "SHA256:abc", &stamp()).unwrap();

        assert_eq!(delete_for_host(&connection, "h", 22).unwrap(), 1);
        assert_eq!(
            verify(&connection, "h", 22, "ssh-ed25519", "SHA256:abc").unwrap(),
            None
        );
    }

    #[test]
    fn blank_key_material_is_rejected() {
        let connection = open_in_memory().unwrap();
        assert_eq!(
            upsert(&connection, "h", 22, "ssh-ed25519", "  ", &stamp()).unwrap_err(),
            StorageError::InvalidField("hostKey")
        );
    }
}
