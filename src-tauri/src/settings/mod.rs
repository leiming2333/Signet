//! LLM provider settings (`contract.md` §5.5).
//!
//! Non-secret values are stored in SQLite; the API key lives **only** in the OS
//! keychain. `AppSettings` therefore exposes `apiKeyConfigured: bool` and never
//! the key itself.
//!
//! Validation rules come from contract §6.6: `baseUrl` is `http://` or
//! `https://`, non-local hosts must use HTTPS, and credentials or secret-like
//! query parameters are rejected outright.

use rusqlite::Connection;

use crate::storage;
use crate::types::settings::{
    AppSettings, AuditKeyStatus, LlmModelCatalog, LlmModelSource, LlmProvider, LlmSettings,
    LlmSettingsInput,
};

const KEY_PROVIDER: &str = "llm.provider";
const KEY_BASE_URL: &str = "llm.base_url";
const KEY_MODEL: &str = "llm.model";

/// Local Ollama default. No model default: inventing one would claim a model the
/// user may not have pulled.
pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:11434";
pub const DEFAULT_MODEL: &str = "";

const MAX_BASE_URL: usize = 2048;
const MAX_MODEL: usize = 128;
/// Bound on the advertised model list (`contract.md` §5.5, v1.5).
const MAX_MODELS: usize = 500;

/// Field-level validation failure mapped to `invalidArgument` with `field`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldError {
    pub field: &'static str,
    pub message: &'static str,
}

impl FieldError {
    const fn new(field: &'static str, message: &'static str) -> Self {
        Self { field, message }
    }
}

/// Reads the stored LLM settings, falling back to defaults for missing rows.
pub fn load_llm(connection: &Connection) -> Result<LlmSettings, storage::StorageError> {
    let provider = storage::settings::get(connection, KEY_PROVIDER)?
        .and_then(|value| serde_json::from_value(serde_json::Value::String(value)).ok())
        .unwrap_or(LlmProvider::Ollama);
    let base_url = storage::settings::get(connection, KEY_BASE_URL)?
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
    let model =
        storage::settings::get(connection, KEY_MODEL)?.unwrap_or_else(|| DEFAULT_MODEL.to_string());

    Ok(LlmSettings {
        provider,
        base_url,
        model,
        // Filled by the caller, which owns the keychain check.
        api_key_configured: false,
    })
}

/// Validates and persists one edit. Nothing is written when validation fails.
pub fn update_llm(
    connection: &Connection,
    input: &LlmSettingsInput,
) -> Result<LlmSettings, UpdateError> {
    validate_llm(input).map_err(UpdateError::Invalid)?;

    let provider = serde_json::to_value(input.provider)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| "ollama".to_string());

    let transaction = connection
        .unchecked_transaction()
        .map_err(|error| UpdateError::Storage(error.into()))?;
    storage::settings::set(&transaction, KEY_PROVIDER, &provider).map_err(UpdateError::Storage)?;
    storage::settings::set(&transaction, KEY_BASE_URL, input.base_url.trim())
        .map_err(UpdateError::Storage)?;
    storage::settings::set(&transaction, KEY_MODEL, input.model.trim())
        .map_err(UpdateError::Storage)?;
    transaction
        .commit()
        .map_err(|error| UpdateError::Storage(error.into()))?;

    load_llm(connection).map_err(UpdateError::Storage)
}

#[derive(Debug)]
pub enum UpdateError {
    Invalid(FieldError),
    /// Kept for diagnostics; the command layer only needs "storage failed".
    Storage(#[allow(dead_code)] storage::StorageError),
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(error) => formatter.write_str(error.message),
            Self::Storage(_) => formatter.write_str("settings storage unavailable"),
        }
    }
}

/// Validates the editable fields. Pure, so the rules are unit-tested directly.
pub fn validate_llm(input: &LlmSettingsInput) -> Result<(), FieldError> {
    validate_base_url(&input.base_url)?;
    validate_model(&input.model)
}

/// Model-name rules (`contract.md` §6.6), shared by the settings command, the
/// per-run override and the self-test.
///
/// Callers that accept an optional override trim first and only call this for a
/// non-empty value; an empty default is reported by the config resolver instead.
pub fn validate_model(model: &str) -> Result<(), FieldError> {
    let model = model.trim();
    if model.is_empty() {
        return Err(FieldError::new("model", "请填写模型名称。"));
    }
    if model.chars().count() > MAX_MODEL {
        return Err(FieldError::new("model", "模型名称过长。"));
    }
    if model.chars().any(|character| character.is_control()) {
        return Err(FieldError::new("model", "模型名称包含控制字符。"));
    }
    Ok(())
}

/// Normalises an optional per-run model override (`contract.md` §6.6, v1.5).
///
/// An empty or whitespace-only value means "use the saved default", so it is not
/// a validation error. A present value is validated with the same rules as the
/// settings page and returned trimmed.
pub fn resolve_model_override(model: Option<&str>) -> Result<Option<String>, FieldError> {
    let Some(raw) = model else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    validate_model(trimmed)?;
    Ok(Some(trimmed.to_string()))
}

/// `baseUrl` rules from contract §6.6.
pub fn validate_base_url(raw: &str) -> Result<(), FieldError> {
    let value = raw.trim();
    if value.is_empty() {
        return Err(FieldError::new("baseUrl", "请填写 Base URL。"));
    }
    if value.len() > MAX_BASE_URL {
        return Err(FieldError::new("baseUrl", "Base URL 过长。"));
    }
    if value
        .chars()
        .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err(FieldError::new(
            "baseUrl",
            "Base URL 不能包含空白或控制字符。",
        ));
    }

    let Some((scheme, rest)) = split_scheme(value) else {
        return Err(FieldError::new(
            "baseUrl",
            "Base URL 必须以 http:// 或 https:// 开头。",
        ));
    };

    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return Err(FieldError::new("baseUrl", "Base URL 缺少主机名。"));
    }
    if authority.contains('@') {
        return Err(FieldError::new(
            "baseUrl",
            "Base URL 不能包含用户名或密码。",
        ));
    }
    let host = authority
        .rsplit_once(':')
        .map(|(host, _port)| host)
        .unwrap_or(authority)
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if host.is_empty() {
        return Err(FieldError::new("baseUrl", "Base URL 缺少主机名。"));
    }

    let is_local = matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1" | "0.0.0.0");
    if scheme == "http" && !is_local {
        return Err(FieldError::new("baseUrl", "非本机地址必须使用 HTTPS。"));
    }

    if let Some((_, query_and_fragment)) = rest.split_once('?') {
        let lowered = query_and_fragment.to_ascii_lowercase();
        const SECRET_HINTS: [&str; 5] = ["key", "token", "secret", "password", "auth"];
        if SECRET_HINTS.iter().any(|hint| lowered.contains(hint)) {
            return Err(FieldError::new(
                "baseUrl",
                "Base URL 不能携带密钥类查询参数。",
            ));
        }
    }

    Ok(())
}

fn split_scheme(value: &str) -> Option<(&'static str, &str)> {
    if let Some(rest) = value.strip_prefix("https://") {
        return Some(("https", rest));
    }
    if let Some(rest) = value.strip_prefix("http://") {
        return Some(("http", rest));
    }
    None
}

/// Builds the IPC snapshot. `audit_key_status` comes from the caller because it
/// depends on keychain availability at startup.
pub fn snapshot(
    connection: &Connection,
    api_key_configured: bool,
    audit_key_status: AuditKeyStatus,
) -> Result<AppSettings, storage::StorageError> {
    let mut llm = load_llm(connection)?;
    llm.api_key_configured = api_key_configured;
    Ok(AppSettings {
        llm,
        policy_version: crate::policy::POLICY_VERSION.to_string(),
        audit_key_status,
    })
}

/// Normalises a provider-reported model list (`contract.md` §5.5, v1.5).
///
/// Provider output is untrusted: entries may repeat, arrive unsorted, carry
/// control characters, exceed the model-name bound or number in the thousands.
/// Only identifiers that would themselves be acceptable model names are kept, so
/// the UI can never offer a value `settings_update_llm` would reject.
pub fn normalise_models<I, S>(raw: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut names: Vec<String> = raw
        .into_iter()
        .filter_map(|value| {
            let trimmed = value.as_ref().trim();
            if trimmed.is_empty() || validate_model(trimmed).is_err() {
                return None;
            }
            Some(trimmed.to_string())
        })
        .collect();
    names.sort();
    names.dedup();
    names.truncate(MAX_MODELS);
    names
}

/// Wraps a normalised list in the IPC shape. `available` distinguishes "the
/// provider listed nothing" from "the query failed".
pub fn model_catalog<I, S>(raw: I, available: bool) -> LlmModelCatalog
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    LlmModelCatalog {
        models: normalise_models(raw),
        source: if available {
            LlmModelSource::Provider
        } else {
            LlmModelSource::Unavailable
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::open_in_memory;

    fn input(provider: LlmProvider, base_url: &str, model: &str) -> LlmSettingsInput {
        LlmSettingsInput {
            provider,
            base_url: base_url.to_string(),
            model: model.to_string(),
        }
    }

    #[test]
    fn local_http_and_remote_https_are_accepted() {
        assert!(validate_base_url("http://127.0.0.1:11434").is_ok());
        assert!(validate_base_url("http://localhost:11434/v1").is_ok());
        assert!(validate_base_url("https://api.example.test/v1").is_ok());
        assert!(validate_base_url("https://192.168.1.10:8443").is_ok());
    }

    #[test]
    fn plain_http_to_a_remote_host_is_rejected() {
        let error = validate_base_url("http://api.example.test/v1").expect_err("must reject");
        assert_eq!(error.field, "baseUrl");
        assert!(error.message.contains("HTTPS"));
    }

    #[test]
    fn other_schemes_are_rejected() {
        for value in ["ftp://example.test", "example.test", "file:///tmp/x"] {
            assert!(
                validate_base_url(value).is_err(),
                "{value} must be rejected"
            );
        }
    }

    #[test]
    fn credentials_in_the_url_are_rejected() {
        assert!(validate_base_url("https://user:pass@example.test").is_err());
        assert!(validate_base_url("https://user@example.test").is_err());
    }

    #[test]
    fn secret_like_query_parameters_are_rejected() {
        assert!(validate_base_url("https://example.test/v1?api_key=abc").is_err());
        assert!(validate_base_url("https://example.test/v1?token=abc").is_err());
        // A harmless query is allowed: the rule targets secret material.
        assert!(validate_base_url("https://example.test/v1?stream=true").is_ok());
    }

    #[test]
    fn blank_or_oversized_values_are_rejected() {
        assert!(validate_base_url("   ").is_err());
        assert!(validate_base_url(&format!("https://example.test/{}", "a".repeat(2100))).is_err());
        assert!(validate_base_url("http://").is_err());
    }

    #[test]
    fn a_model_name_is_required() {
        let record = input(LlmProvider::Ollama, DEFAULT_BASE_URL, "  ");
        assert_eq!(
            validate_llm(&record).expect_err("blank model").field,
            "model"
        );
        let control = input(LlmProvider::Ollama, DEFAULT_BASE_URL, "bad\u{7}model");
        assert!(validate_llm(&control).is_err());
        assert!(validate_llm(&input(LlmProvider::Ollama, DEFAULT_BASE_URL, "qwen2.5")).is_ok());
    }

    #[test]
    fn defaults_are_ollama_local_without_a_model() {
        let connection = open_in_memory().expect("db");
        let llm = load_llm(&connection).expect("load");
        assert_eq!(llm.provider, LlmProvider::Ollama);
        assert_eq!(llm.base_url, DEFAULT_BASE_URL);
        assert_eq!(llm.model, DEFAULT_MODEL);
        assert!(!llm.api_key_configured);
    }

    #[test]
    fn updates_persist_and_are_trimmed() {
        let connection = open_in_memory().expect("db");
        update_llm(
            &connection,
            &input(
                LlmProvider::OpenaiCompatible,
                " https://api.example.test/v1 ",
                " gpt-4o-mini ",
            ),
        )
        .expect("update");

        let llm = load_llm(&connection).expect("load");
        assert_eq!(llm.provider, LlmProvider::OpenaiCompatible);
        assert_eq!(llm.base_url, "https://api.example.test/v1");
        assert_eq!(llm.model, "gpt-4o-mini");
    }

    #[test]
    fn an_invalid_update_writes_nothing() {
        let connection = open_in_memory().expect("db");
        update_llm(
            &connection,
            &input(LlmProvider::Ollama, DEFAULT_BASE_URL, "qwen2.5"),
        )
        .expect("update");

        let rejected = update_llm(
            &connection,
            &input(
                LlmProvider::Ollama,
                "http://remote.example.test",
                "llama3.1",
            ),
        );
        assert!(matches!(rejected, Err(UpdateError::Invalid(_))));

        // The stored values are untouched.
        let llm = load_llm(&connection).expect("load");
        assert_eq!(llm.base_url, DEFAULT_BASE_URL);
        assert_eq!(llm.model, "qwen2.5");
    }

    #[test]
    fn snapshot_reports_key_and_audit_state_without_secrets() {
        let connection = open_in_memory().expect("db");
        let settings = snapshot(&connection, true, AuditKeyStatus::Available).expect("snapshot");
        assert!(settings.llm.api_key_configured);
        assert_eq!(settings.audit_key_status, AuditKeyStatus::Available);
        assert_eq!(settings.policy_version, crate::policy::POLICY_VERSION);
    }

    // --- v1.5: per-run model override ---------------------------------------

    #[test]
    fn a_missing_or_blank_override_means_use_the_saved_model() {
        assert_eq!(resolve_model_override(None).expect("none"), None);
        assert_eq!(resolve_model_override(Some("")).expect("empty"), None);
        assert_eq!(resolve_model_override(Some("   ")).expect("blank"), None);
    }

    #[test]
    fn a_present_override_is_validated_and_trimmed() {
        assert_eq!(
            resolve_model_override(Some("  llama3.1:8b ")).expect("ok"),
            Some("llama3.1:8b".to_string())
        );
        // Same rules as the settings page, so a run cannot bypass them.
        let control = resolve_model_override(Some("bad\u{7}model")).expect_err("control");
        assert_eq!(control.field, "model");
        let oversized = resolve_model_override(Some(&"a".repeat(MAX_MODEL + 1))).expect_err("long");
        assert_eq!(oversized.field, "model");
    }

    #[test]
    fn an_override_is_never_persisted() {
        let connection = open_in_memory().expect("db");
        update_llm(
            &connection,
            &input(LlmProvider::Ollama, DEFAULT_BASE_URL, "default-model"),
        )
        .expect("update");

        // Resolving an override touches nothing; the stored default survives.
        let resolved = resolve_model_override(Some("temporary-model")).expect("ok");
        assert_eq!(resolved.as_deref(), Some("temporary-model"));
        let llm = load_llm(&connection).expect("load");
        assert_eq!(llm.model, "default-model");
    }

    // --- v1.5: model catalogue normalisation --------------------------------

    #[test]
    fn model_names_are_deduplicated_sorted_and_trimmed() {
        let models = normalise_models(vec!["  b ", "a", "b", "A", ""]);
        // Sorting is byte-wise, so uppercase sorts before lowercase; the point is
        // a stable order, not a locale-aware one.
        assert_eq!(
            models,
            vec!["A".to_string(), "a".to_string(), "b".to_string()]
        );
    }

    #[test]
    fn unusable_model_names_are_dropped_from_the_catalogue() {
        // A provider may advertise names the settings page would reject; offering
        // them would produce a value that cannot be saved.
        let models = normalise_models(vec!["ok-model", "bad\u{7}name", &"x".repeat(MAX_MODEL + 1)]);
        assert_eq!(models, vec!["ok-model".to_string()]);
    }

    #[test]
    fn the_catalogue_is_bounded() {
        let many: Vec<String> = (0..MAX_MODELS + 50)
            .map(|index| format!("m{index:04}"))
            .collect();
        assert_eq!(normalise_models(many).len(), MAX_MODELS);
    }

    #[test]
    fn a_failed_query_is_not_reported_as_an_empty_catalogue() {
        let failed = model_catalog(Vec::<String>::new(), false);
        assert!(failed.models.is_empty());
        assert_eq!(failed.source, LlmModelSource::Unavailable);

        // A successful query that listed nothing is a different answer.
        let empty = model_catalog(Vec::<String>::new(), true);
        assert!(empty.models.is_empty());
        assert_eq!(empty.source, LlmModelSource::Provider);
    }
}
