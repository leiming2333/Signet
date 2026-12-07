//! LLM provider and model-list persistence (`contract.md` §5.5, v2.0).
//!
//! Scope: the `llm_providers` and `llm_provider_models` tables. API keys live in
//! the OS keychain; this module stores only the account name and the endpoint the
//! key was written for, so the command layer can decide whether the key may be
//! used with the current `base_url`.
//!
//! Validation of user-facing rules belongs to `crate::settings`; the checks here
//! are defensive so a direct storage caller cannot insert values the schema
//! would otherwise accept but the application never produces.

use std::collections::HashMap;

use rusqlite::{params, Connection, Error as SqliteError, ErrorCode, OptionalExtension};

use crate::storage::{now_rfc3339_millis, StorageError};
use crate::types::settings::{LlmProviderInput, LlmProviderKind};

/// One persisted provider row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRow {
    pub provider_id: String,
    pub label: String,
    pub kind: LlmProviderKind,
    pub base_url: String,
    /// Empty when no key has been written, or when the endpoint changed.
    pub api_key_endpoint: String,
    /// Keychain account, never exposed over IPC.
    pub key_account: String,
    pub created_at: String,
    pub updated_at: String,
}

impl ProviderRow {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            provider_id: row.get("provider_id")?,
            label: row.get("label")?,
            kind: parse_kind(&row.get::<_, String>("kind")?)?,
            base_url: row.get("base_url")?,
            api_key_endpoint: row.get("api_key_endpoint")?,
            key_account: row.get("key_account")?,
            created_at: row.get("created_at")?,
            updated_at: row.get("updated_at")?,
        })
    }
}

fn parse_kind(value: &str) -> rusqlite::Result<LlmProviderKind> {
    match value {
        "openaiCompatible" => Ok(LlmProviderKind::OpenaiCompatible),
        "ollama" => Ok(LlmProviderKind::Ollama),
        // The column has a CHECK constraint, so this is unreachable unless the
        // database was modified out of band. Fail instead of guessing.
        other => Err(SqliteError::InvalidColumnType(
            0,
            format!("kind: unknown value {other:?}"),
            rusqlite::types::Type::Text,
        )),
    }
}

pub fn kind_str(kind: LlmProviderKind) -> &'static str {
    match kind {
        LlmProviderKind::OpenaiCompatible => "openaiCompatible",
        LlmProviderKind::Ollama => "ollama",
    }
}

fn fold(value: &str) -> String {
    value.to_lowercase()
}

fn normalize_input(input: &LlmProviderInput) -> Result<(String, String), StorageError> {
    let label = input.label.trim();
    let base_url = input.base_url.trim();

    if label.is_empty() || label.chars().count() > 64 || label.chars().any(char::is_control) {
        return Err(StorageError::InvalidField("label"));
    }
    if base_url.is_empty()
        || base_url.len() > 2048
        || base_url
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err(StorageError::InvalidField("baseUrl"));
    }

    Ok((label.to_string(), base_url.to_string()))
}

fn map_constraint(error: SqliteError) -> StorageError {
    if let SqliteError::SqliteFailure(inner, Some(message)) = &error {
        if inner.code == ErrorCode::ConstraintViolation && message.contains("label_folded") {
            return StorageError::Conflict("label");
        }
    }
    StorageError::Sqlite(error.to_string())
}

const SELECT_COLUMNS: &str = "
    SELECT provider_id, label, kind, base_url, api_key_endpoint, key_account,
           created_at, updated_at
      FROM llm_providers
";

/// Lists providers in creation order, which is the order the settings page uses.
///
/// `rowid` is used instead of `created_at`: timestamps have millisecond
/// precision, so two providers created in the same tick would otherwise sort by
/// random UUID and the list could reorder itself between reads.
pub fn list(connection: &Connection) -> Result<Vec<ProviderRow>, StorageError> {
    let sql = format!("{SELECT_COLUMNS} ORDER BY rowid ASC");
    let mut statement = connection.prepare(&sql)?;
    let rows = statement
        .query_map([], ProviderRow::from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn get(
    connection: &Connection,
    provider_id: &str,
) -> Result<Option<ProviderRow>, StorageError> {
    let sql = format!("{SELECT_COLUMNS} WHERE provider_id = ?1");
    Ok(connection
        .query_row(&sql, params![provider_id], ProviderRow::from_row)
        .optional()?)
}

fn insert_row(
    connection: &Connection,
    provider_id: &str,
    input: &LlmProviderInput,
    key_account: &str,
    api_key_endpoint: &str,
) -> Result<ProviderRow, StorageError> {
    let (label, base_url) = normalize_input(input)?;
    let now = now_rfc3339_millis();

    connection
        .execute(
            "INSERT INTO llm_providers (
                 provider_id, label, label_folded, kind, base_url, api_key_endpoint,
                 key_account, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
            params![
                provider_id,
                label,
                fold(&label),
                kind_str(input.kind),
                base_url,
                api_key_endpoint.trim(),
                key_account,
                now,
            ],
        )
        .map_err(map_constraint)?;

    get(connection, provider_id)?
        .ok_or_else(|| StorageError::Sqlite("inserted provider could not be read back".to_string()))
}

/// Creates a provider with a fresh per-provider keychain account.
pub fn create(
    connection: &Connection,
    input: &LlmProviderInput,
) -> Result<ProviderRow, StorageError> {
    let provider_id = uuid::Uuid::new_v4().to_string();
    let account = crate::credentials::llm_provider_key_account(&provider_id);
    insert_row(connection, &provider_id, input, &account, "")
}

/// Creates the provider migrated from the pre-v2 settings rows.
///
/// The old keychain account is reused so an existing key stays bound to the same
/// endpoint; the key itself is never read or copied here.
pub fn create_migrated(
    connection: &Connection,
    provider_id: &str,
    input: &LlmProviderInput,
    key_account: &str,
    api_key_endpoint: &str,
) -> Result<ProviderRow, StorageError> {
    insert_row(
        connection,
        provider_id,
        input,
        key_account,
        api_key_endpoint,
    )
}

/// Updates provider metadata. `clear_binding` drops the key-to-endpoint binding
/// when the kind or address changed; the keychain entry itself is untouched.
pub fn update(
    connection: &Connection,
    provider_id: &str,
    input: &LlmProviderInput,
    clear_binding: bool,
) -> Result<Option<ProviderRow>, StorageError> {
    let (label, base_url) = normalize_input(input)?;

    let affected = connection
        .execute(
            "UPDATE llm_providers
                SET label = ?2,
                    label_folded = ?3,
                    kind = ?4,
                    base_url = ?5,
                    api_key_endpoint = CASE WHEN ?6 THEN '' ELSE api_key_endpoint END,
                    updated_at = ?7
              WHERE provider_id = ?1",
            params![
                provider_id,
                label,
                fold(&label),
                kind_str(input.kind),
                base_url,
                clear_binding,
                now_rfc3339_millis(),
            ],
        )
        .map_err(map_constraint)?;

    if affected == 0 {
        return Ok(None);
    }
    get(connection, provider_id)
}

/// Deletes one provider. Models cascade through the foreign key. Returns whether
/// a row existed. Credential cleanup belongs to the command layer.
pub fn delete(connection: &Connection, provider_id: &str) -> Result<bool, StorageError> {
    let affected = connection.execute(
        "DELETE FROM llm_providers WHERE provider_id = ?1",
        params![provider_id],
    )?;
    Ok(affected > 0)
}

/// Binds (or clears) the endpoint the keychain entry was written for.
pub fn set_api_key_endpoint(
    connection: &Connection,
    provider_id: &str,
    endpoint: &str,
) -> Result<bool, StorageError> {
    let affected = connection.execute(
        "UPDATE llm_providers
            SET api_key_endpoint = ?2, updated_at = ?3
          WHERE provider_id = ?1",
        params![provider_id, endpoint.trim(), now_rfc3339_millis()],
    )?;
    Ok(affected > 0)
}

/// Models for one provider, sorted by name.
pub fn models(connection: &Connection, provider_id: &str) -> Result<Vec<String>, StorageError> {
    let mut statement = connection.prepare(
        "SELECT model FROM llm_provider_models
          WHERE provider_id = ?1
          ORDER BY model ASC",
    )?;
    let rows = statement
        .query_map(params![provider_id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Models for every provider, grouped by provider id and sorted.
pub fn all_models(connection: &Connection) -> Result<HashMap<String, Vec<String>>, StorageError> {
    let mut statement = connection.prepare(
        "SELECT provider_id, model FROM llm_provider_models
          ORDER BY provider_id ASC, model ASC",
    )?;
    // Grouping order does not matter here; each list is sorted by model above.
    let mut grouped: HashMap<String, Vec<String>> = HashMap::new();
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (provider_id, model) = row?;
        grouped.entry(provider_id).or_default().push(model);
    }
    Ok(grouped)
}

/// Replaces one provider's model list atomically.
///
/// Callers validate and sort the names first; this function still de-duplicates
/// so the primary key cannot turn a UI mistake into a partial write.
pub fn replace_models(
    connection: &Connection,
    provider_id: &str,
    models: &[String],
) -> Result<(), StorageError> {
    // Also called from the v4 schema migration, which already holds a
    // transaction; a nested `BEGIN` would fail there. Only open one when the
    // caller has not, and let an outer transaction own the rollback.
    let transaction = if connection.is_autocommit() {
        Some(connection.unchecked_transaction()?)
    } else {
        None
    };
    let target: &Connection = match &transaction {
        Some(transaction) => transaction,
        None => connection,
    };

    target.execute(
        "DELETE FROM llm_provider_models WHERE provider_id = ?1",
        params![provider_id],
    )?;

    let now = now_rfc3339_millis();
    let mut seen = std::collections::HashSet::new();
    for model in models {
        let trimmed = model.trim();
        if trimmed.is_empty() || !seen.insert(trimmed.to_string()) {
            continue;
        }
        target.execute(
            "INSERT INTO llm_provider_models (provider_id, model, created_at)
             VALUES (?1, ?2, ?3)",
            params![provider_id, trimmed, now],
        )?;
    }

    if let Some(transaction) = transaction {
        transaction.commit()?;
    }
    Ok(())
}

/// Number of configured providers, used to enforce the cap before insert.
pub fn count(connection: &Connection) -> Result<usize, StorageError> {
    let value: i64 =
        connection.query_row("SELECT COUNT(*) FROM llm_providers", [], |row| row.get(0))?;
    Ok(value.max(0) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::open_in_memory;

    fn input(label: &str, base_url: &str) -> LlmProviderInput {
        LlmProviderInput {
            label: label.to_string(),
            kind: LlmProviderKind::Ollama,
            base_url: base_url.to_string(),
        }
    }

    #[test]
    fn create_and_get_round_trip_every_field() {
        let connection = open_in_memory().expect("db");
        let created = create(
            &connection,
            &input(" 本地 Ollama ", " http://127.0.0.1:11434 "),
        )
        .expect("create");

        assert!(!created.provider_id.is_empty());
        assert_eq!(created.label, "本地 Ollama");
        assert_eq!(created.kind, LlmProviderKind::Ollama);
        assert_eq!(created.base_url, "http://127.0.0.1:11434");
        assert!(created.api_key_endpoint.is_empty());
        assert!(
            created.key_account.starts_with("llm-api-key-v2-"),
            "new providers use a per-provider account"
        );

        let loaded = get(&connection, &created.provider_id)
            .expect("get")
            .expect("row");
        assert_eq!(loaded, created);
    }

    #[test]
    fn duplicate_labels_are_rejected_case_insensitively() {
        let connection = open_in_memory().expect("db");
        create(&connection, &input("Work", "http://127.0.0.1:11434")).expect("first");
        let error =
            create(&connection, &input("work", "http://127.0.0.1:11434")).expect_err("duplicate");
        assert_eq!(error, StorageError::Conflict("label"));
    }

    #[test]
    fn update_changes_fields_and_can_clear_the_binding() {
        let connection = open_in_memory().expect("db");
        let created = create(&connection, &input("A", "http://127.0.0.1:11434")).expect("create");
        set_api_key_endpoint(&connection, &created.provider_id, "http://127.0.0.1:11434")
            .expect("bind");

        let updated = update(
            &connection,
            &created.provider_id,
            &LlmProviderInput {
                label: "B".to_string(),
                kind: LlmProviderKind::OpenaiCompatible,
                base_url: "https://api.example.test/v1".to_string(),
            },
            true,
        )
        .expect("update")
        .expect("row");

        assert_eq!(updated.label, "B");
        assert_eq!(updated.kind, LlmProviderKind::OpenaiCompatible);
        assert_eq!(updated.base_url, "https://api.example.test/v1");
        assert!(updated.api_key_endpoint.is_empty());
        assert!(updated.updated_at >= created.updated_at);
    }

    #[test]
    fn update_of_unknown_provider_returns_none() {
        let connection = open_in_memory().expect("db");
        assert!(update(
            &connection,
            "missing",
            &input("A", "http://127.0.0.1:11434"),
            false
        )
        .expect("update")
        .is_none());
    }

    #[test]
    fn deleting_a_provider_cascades_its_models() {
        let connection = open_in_memory().expect("db");
        let created = create(&connection, &input("A", "http://127.0.0.1:11434")).expect("create");
        replace_models(
            &connection,
            &created.provider_id,
            &["b".to_string(), "a".to_string()],
        )
        .expect("models");

        assert!(delete(&connection, &created.provider_id).expect("delete"));
        assert!(models(&connection, &created.provider_id)
            .expect("models")
            .is_empty());
        assert!(!delete(&connection, &created.provider_id).expect("again"));
    }

    #[test]
    fn replace_models_is_sorted_and_deduplicated() {
        let connection = open_in_memory().expect("db");
        let created = create(&connection, &input("A", "http://127.0.0.1:11434")).expect("create");
        replace_models(
            &connection,
            &created.provider_id,
            &[
                "z".to_string(),
                "a".to_string(),
                " z ".to_string(),
                String::new(),
            ],
        )
        .expect("models");

        assert_eq!(
            models(&connection, &created.provider_id).expect("models"),
            vec!["a".to_string(), "z".to_string()]
        );
    }

    #[test]
    fn all_models_groups_by_provider() {
        let connection = open_in_memory().expect("db");
        let first = create(&connection, &input("A", "http://127.0.0.1:11434")).expect("a");
        let second = create(&connection, &input("B", "https://api.example.test/v1")).expect("b");
        replace_models(&connection, &first.provider_id, &["m2".into(), "m1".into()])
            .expect("first models");
        replace_models(&connection, &second.provider_id, &["x".into()]).expect("second models");

        let grouped = all_models(&connection).expect("all");
        assert_eq!(
            grouped.get(&first.provider_id).cloned().unwrap_or_default(),
            vec!["m1".to_string(), "m2".to_string()]
        );
        assert_eq!(
            grouped
                .get(&second.provider_id)
                .cloned()
                .unwrap_or_default(),
            vec!["x".to_string()]
        );
    }

    #[test]
    fn blank_fields_are_rejected_defensively() {
        let connection = open_in_memory().expect("db");
        assert_eq!(
            create(&connection, &input("  ", "http://127.0.0.1:11434")).expect_err("label"),
            StorageError::InvalidField("label")
        );
        assert_eq!(
            create(&connection, &input("A", "http://127.0.0.1:11434/x y")).expect_err("url"),
            StorageError::InvalidField("baseUrl")
        );
    }

    #[test]
    fn count_reflects_rows() {
        let connection = open_in_memory().expect("db");
        assert_eq!(count(&connection).expect("count"), 0);
        create(&connection, &input("A", "http://127.0.0.1:11434")).expect("create");
        assert_eq!(count(&connection).expect("count"), 1);
    }
}
