//! Persistent application settings (`contract.md` §5.5).
//!
//! Only non-secret values live here. The LLM API key is stored in the OS
//! keychain by `crate::credentials::llm`.

use rusqlite::{params, Connection, OptionalExtension};

use crate::storage::StorageError;

/// Reads one setting value.
pub fn get(connection: &Connection, key: &str) -> Result<Option<String>, StorageError> {
    Ok(connection
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()?)
}

/// Writes one setting value, replacing any previous one.
pub fn set(connection: &Connection, key: &str, value: &str) -> Result<(), StorageError> {
    connection.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, crate::storage::now_rfc3339_millis()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::open_in_memory;

    #[test]
    fn values_round_trip_and_can_be_replaced() {
        let connection = open_in_memory().expect("db");
        assert_eq!(get(&connection, "llm.model").expect("get"), None);

        set(&connection, "llm.model", "qwen2.5").expect("set");
        assert_eq!(
            get(&connection, "llm.model").expect("get").as_deref(),
            Some("qwen2.5")
        );

        set(&connection, "llm.model", "llama3.1").expect("replace");
        assert_eq!(
            get(&connection, "llm.model").expect("get").as_deref(),
            Some("llama3.1")
        );
    }
}
