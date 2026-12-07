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
pub mod known_hosts;
pub mod providers;
pub mod settings;

const SCHEMA_VERSION: i64 = 4;

/// Storage-layer failure.
///
/// `InvalidField` and `Conflict` carry a field name so the command layer can map
/// them to `invalidArgument` / `conflict` with a `field` locator, while keeping
/// SQLite specifics (index names, SQL text) out of the webview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageError {
    Sqlite(String),
    UnsupportedSchema(i64),
    InvalidField(&'static str),
    Conflict(&'static str),
}

impl fmt::Display for StorageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StorageError::Sqlite(error) => write!(formatter, "SQLite error: {error}"),
            StorageError::UnsupportedSchema(version) => {
                write!(
                    formatter,
                    "database schema {version} is newer than supported"
                )
            }
            StorageError::InvalidField(field) => write!(formatter, "invalid field: {field}"),
            StorageError::Conflict(field) => write!(formatter, "conflict on field: {field}"),
        }
    }
}

/// Current UTC time as RFC3339 with milliseconds, e.g. `2026-11-25T08:30:00.000Z`
/// (`contract.md` §3). Metadata only; never applied to a secret.
pub fn now_rfc3339_millis() -> String {
    rfc3339_after(std::time::Duration::ZERO)
}

/// UTC timestamp `duration` from now, in the same RFC3339 shape.
pub fn rfc3339_after(duration: std::time::Duration) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};

    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        + duration;
    format_rfc3339(since_epoch)
}

/// Formats a Unix timestamp (whole seconds) as RFC3339 UTC.
///
/// Used for remote file mtimes from SFTP, which are seconds since the epoch.
pub fn rfc3339_from_unix_seconds(seconds: u64) -> String {
    format_rfc3339(std::time::Duration::from_secs(seconds))
}

fn format_rfc3339(since_epoch: std::time::Duration) -> String {
    // Civil-from-days conversion (Howard Hinnant's algorithm), so this module
    // does not need a date crate for one timestamp format.
    let days = (since_epoch.as_secs() / 86_400) as i64;
    let seconds_of_day = since_epoch.as_secs() % 86_400;
    let millis = since_epoch.subsec_millis();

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

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

impl std::error::Error for StorageError {}

impl From<rusqlite::Error> for StorageError {
    fn from(error: rusqlite::Error) -> Self {
        StorageError::Sqlite(error.to_string())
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

/// Opens an in-memory database with the schema applied.
///
/// Used by tests today. Kept out of the `#[cfg(test)]` gate so storage tests in
/// sibling modules (and later integration tests) share one setup path.
#[cfg_attr(not(test), allow(dead_code))]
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
    if version < 2 {
        // Audit log (contract.md §10.2). Append-only is enforced by triggers, not
        // by convention: a stray UPDATE/DELETE aborts at the SQLite level.
        connection.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS audit_entries (
                entry_id TEXT PRIMARY KEY NOT NULL,
                seq INTEGER NOT NULL UNIQUE,
                at TEXT NOT NULL,
                kind TEXT NOT NULL,
                actor TEXT NOT NULL,
                session_id TEXT,
                host_id TEXT,
                conversation_id TEXT,
                proposal_id TEXT,
                command_redacted TEXT,
                command_ciphertext BLOB,
                command_nonce BLOB,
                command_sha256 TEXT,
                command_ciphertext_sha256 TEXT,
                risk_level TEXT,
                capabilities TEXT NOT NULL,
                policy_version TEXT NOT NULL,
                decision TEXT,
                effective_scope TEXT,
                confirmed_by TEXT,
                exit_code INTEGER,
                duration_ms INTEGER,
                outcome TEXT NOT NULL,
                hash_version INTEGER NOT NULL,
                prev_hash TEXT NOT NULL,
                hash TEXT NOT NULL
            );

            CREATE TRIGGER IF NOT EXISTS audit_entries_no_update
                BEFORE UPDATE ON audit_entries
            BEGIN
                SELECT RAISE(ABORT, 'audit log is append-only');
            END;

            CREATE TRIGGER IF NOT EXISTS audit_entries_no_delete
                BEFORE DELETE ON audit_entries
            BEGIN
                SELECT RAISE(ABORT, 'audit log is append-only');
            END;

            PRAGMA user_version = 2;
            "#,
        )?;
    }
    if version < 3 {
        // LLM settings (contract.md §5.5). Non-secret only; the API key is in the
        // OS keychain.
        connection.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY NOT NULL,
                value TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            PRAGMA user_version = 3;
            "#,
        )?;
    }
    if version < 4 {
        // Multiple providers and their saved model lists (contract.md §5.5,
        // v2.0). A provider row records the keychain account and the endpoint the
        // key was written for; the key itself stays in the OS keychain.
        //
        // The version bump is part of the same transaction as the data move:
        // committing v4 before the migration would make an interrupted run skip
        // the whole block forever, silently losing the old configuration.
        let transaction = connection.unchecked_transaction()?;
        transaction.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS llm_providers (
                provider_id TEXT PRIMARY KEY NOT NULL,
                label TEXT NOT NULL,
                label_folded TEXT NOT NULL,
                kind TEXT NOT NULL CHECK (kind IN ('openaiCompatible', 'ollama')),
                base_url TEXT NOT NULL,
                api_key_endpoint TEXT NOT NULL DEFAULT '',
                key_account TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE (label_folded)
            );

            CREATE TABLE IF NOT EXISTS llm_provider_models (
                provider_id TEXT NOT NULL
                    REFERENCES llm_providers (provider_id) ON DELETE CASCADE,
                model TEXT NOT NULL,
                created_at TEXT NOT NULL,
                PRIMARY KEY (provider_id, model)
            );
            "#,
        )?;

        // Turn the pre-v2 single-provider settings into one saved provider. A
        // fresh install has no such rows and stays empty: the settings page asks
        // the user to add a provider instead of pretending a default exists.
        migrate_legacy_llm_settings(&transaction)?;
        transaction.execute_batch("PRAGMA user_version = 4;")?;
        transaction.commit()?;
    }
    Ok(())
}

/// One-time move from `settings` rows to the v4 provider tables.
///
/// The legacy API key account is reused rather than copied: the secret never
/// leaves the keychain. This runs inside the v4 transaction, so a failure leaves
/// `user_version` at 3, the old rows intact and the next startup free to retry.
fn migrate_legacy_llm_settings(connection: &Connection) -> Result<(), StorageError> {
    const KEY_PROVIDER: &str = "llm.provider";
    const KEY_BASE_URL: &str = "llm.base_url";
    const KEY_MODEL: &str = "llm.model";
    const KEY_ENDPOINT: &str = "llm.api_key_endpoint";

    let provider = settings::get(connection, KEY_PROVIDER)?;
    let base_url = settings::get(connection, KEY_BASE_URL)?;
    let model = settings::get(connection, KEY_MODEL)?;
    if provider.is_none() && base_url.is_none() && model.is_none() {
        return Ok(());
    }

    let kind = match provider.as_deref() {
        Some("openaiCompatible") => crate::types::settings::LlmProviderKind::OpenaiCompatible,
        _ => crate::types::settings::LlmProviderKind::Ollama,
    };
    let base_url = base_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(crate::settings::DEFAULT_BASE_URL)
        .to_string();
    let label = match kind {
        crate::types::settings::LlmProviderKind::Ollama => "Ollama",
        crate::types::settings::LlmProviderKind::OpenaiCompatible => "OpenAI 兼容",
    };
    let provider_id = uuid::Uuid::new_v4().to_string();
    let endpoint = settings::get(connection, KEY_ENDPOINT)?.unwrap_or_default();

    providers::create_migrated(
        connection,
        &provider_id,
        &crate::types::settings::LlmProviderInput {
            label: label.to_string(),
            kind,
            base_url,
        },
        crate::credentials::LEGACY_LLM_KEYRING_ACCOUNT,
        &endpoint,
    )?;

    settings::set(connection, "llm.default_provider_id", &provider_id)?;
    if let Some(model) = model
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        providers::replace_models(connection, &provider_id, &[model.to_string()])?;
        settings::set(connection, "llm.default_model", model)?;
    } else {
        settings::set(connection, "llm.default_model", "")?;
    }

    for key in [KEY_PROVIDER, KEY_BASE_URL, KEY_MODEL, KEY_ENDPOINT] {
        connection.execute("DELETE FROM settings WHERE key = ?1", [key])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_database_has_no_providers() {
        let connection = open_in_memory().expect("db");
        assert!(providers::list(&connection).expect("providers").is_empty());
    }

    #[test]
    fn a_v3_database_migrates_to_one_provider_and_default() {
        let connection = Connection::open_in_memory().expect("db");
        configure(&connection).expect("configure");
        // Recreate the v3 shape by hand, then run the same migrator.
        connection
            .execute_batch(
                r#"
                CREATE TABLE settings (
                    key TEXT PRIMARY KEY NOT NULL,
                    value TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                INSERT INTO settings (key, value, updated_at) VALUES
                    ('llm.provider', 'openaiCompatible', '2026-01-01T00:00:00.000Z'),
                    ('llm.base_url', 'https://api.example.test/v1', '2026-01-01T00:00:00.000Z'),
                    ('llm.model', 'gpt-4o-mini', '2026-01-01T00:00:00.000Z'),
                    ('llm.api_key_endpoint', 'https://api.example.test/v1', '2026-01-01T00:00:00.000Z');
                PRAGMA user_version = 3;
                "#,
            )
            .expect("v3 schema");

        migrate(&connection).expect("migrate");

        let rows = providers::list(&connection).expect("providers");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].kind,
            crate::types::settings::LlmProviderKind::OpenaiCompatible
        );
        assert_eq!(rows[0].base_url, "https://api.example.test/v1");
        assert_eq!(
            rows[0].key_account,
            crate::credentials::LEGACY_LLM_KEYRING_ACCOUNT
        );
        assert_eq!(rows[0].api_key_endpoint, "https://api.example.test/v1");
        assert_eq!(
            providers::models(&connection, &rows[0].provider_id).expect("models"),
            vec!["gpt-4o-mini".to_string()]
        );
        assert_eq!(
            settings::get(&connection, "llm.default_provider_id")
                .expect("default")
                .as_deref(),
            Some(rows[0].provider_id.as_str())
        );
        assert_eq!(
            settings::get(&connection, "llm.default_model")
                .expect("model")
                .as_deref(),
            Some("gpt-4o-mini")
        );
        // Legacy rows are gone so a later read cannot resurrect them.
        assert!(settings::get(&connection, "llm.base_url")
            .expect("old")
            .is_none());
    }

    #[test]
    fn a_v3_database_without_llm_rows_stays_without_providers() {
        let connection = Connection::open_in_memory().expect("db");
        configure(&connection).expect("configure");
        connection
            .execute_batch(
                r#"
                CREATE TABLE settings (
                    key TEXT PRIMARY KEY NOT NULL,
                    value TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                PRAGMA user_version = 3;
                "#,
            )
            .expect("v3 schema");

        migrate(&connection).expect("migrate");
        assert!(providers::list(&connection).expect("providers").is_empty());
    }
}
