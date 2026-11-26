//! Local SQLite storage.
//!
//! The application database is the authoritative store for host metadata and
//! (from P1c) known host keys. It is not a secret store: passwords and
//! passphrases never reach SQLite. File permissions are tightened on Unix; on
//! Windows the file inherits the current user's profile ACL.

use std::fmt;
use std::path::Path;

use rusqlite::Connection;

pub mod hosts;

const SCHEMA_VERSION: i64 = 1;

#[derive(Debug)]
pub enum StorageError {
    Sqlite(rusqlite::Error),
    UnsupportedSchema(i64),
}

impl fmt::Display for StorageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StorageError::Sqlite(error) => write!(formatter, "SQLite error: {error}"),
            StorageError::UnsupportedSchema(version) => {
                write!(formatter, "database schema {version} is newer than supported")
            }
        }
    }
}

impl std::error::Error for StorageError {}

impl From<rusqlite::Error> for StorageError {
    fn from(error: rusqlite::Error) -> Self {
        StorageError::Sqlite(error)
    }
}

/// Opens or creates the application database and applies the schema.
pub fn open_database(path: &Path) -> Result<Connection, StorageError> {
    let connection = Connection::open(path)?;
    configure(&connection)?;
    migrate(&connection)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Best effort: the data is not secret, but host inventory is private.
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }

    Ok(connection)
}

#[cfg(test)]
pub fn open_in_memory() -> Result<Connection, StorageError> {
    let connection = Connection::open_in_memory()?;
    configure(&connection)?;
    migrate(&connection)?;
    Ok(connection)
}

fn configure(connection: &Connection) -> Result<(), StorageError> {
    connection.busy_timeout(std::time::Duration::from_secs(5))?;
    connection.execute_batch("PRAGMA foreign_keys = ON;")?;
    Ok(())
}

fn migrate(connection: &Connection) -> Result<(), StorageError> {
    let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version > SCHEMA_VERSION {
        return Err(StorageError::UnsupportedSchema(version));
    }
    if version < 1 {
        connection.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS hosts (
                host_id TEXT PRIMARY KEY NOT NULL,
                label TEXT NOT NULL,
                label_folded TEXT NOT NULL,
                host TEXT NOT NULL,
                host_folded TEXT NOT NULL,
                port INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
                username TEXT NOT NULL,
                auth_kind TEXT NOT NULL CHECK (auth_kind IN ('password', 'privateKey')),
                key_path TEXT,
                last_connected_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE (label_folded),
                UNIQUE (host_folded, port, username)
            );

            CREATE TABLE IF NOT EXISTS known_hosts (
                host_folded TEXT NOT NULL,
                host TEXT NOT NULL,
                port INTEGER NOT NULL,
                key_type TEXT NOT NULL,
                fingerprint_sha256 TEXT NOT NULL,
                added_at TEXT NOT NULL,
                PRIMARY KEY (host_folded, port, key_type)
            );

            PRAGMA user_version = 1;
            "#,
        )?;
    }
    Ok(())
}
