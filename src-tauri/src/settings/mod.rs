//! LLM provider settings (`contract.md` §5.5, v2.0).
//!
//! Non-secret values are stored in SQLite; the API key lives **only** in the OS
//! keychain. `LlmProvider` therefore exposes `apiKeyConfigured: bool` and never
//! the key itself.
//!
//! Validation rules come from contract §6.6: `baseUrl` is `http://` or
//! `https://`, non-local hosts must use HTTPS, and credentials or secret-like
//! query parameters are rejected outright.
//!
//! Model names are strict (v2.0): a model can only be **sent** when it is in the
//! provider's saved list. Discovery results are imported explicitly and never
//! become runnable on their own. A self-test may probe a candidate that is not
//! saved yet (v2.2), which is what makes "verify before import" possible.

use std::collections::HashMap;

use rusqlite::Connection;

use crate::credentials::{self, LlmKeyError};
use crate::storage;
use crate::storage::providers::ProviderRow;
use crate::types::settings::{
    AppSettings, AuditKeyStatus, LlmDefaultInput, LlmModelCatalog, LlmModelSource, LlmProvider,
    LlmProviderInput, LlmProviderKind, LlmSettings,
};

const KEY_DEFAULT_PROVIDER: &str = "llm.default_provider_id";
const KEY_DEFAULT_MODEL: &str = "llm.default_model";

/// Local Ollama default. No model default: inventing one would claim a model the
/// user may not have pulled.
pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:11434";

const MAX_LABEL: usize = 64;
const MAX_BASE_URL: usize = 2048;
const MAX_MODEL: usize = 128;
/// Bound on one saved model list (`contract.md` §5.5, v2.0).
pub const MAX_MODELS: usize = 500;
/// Bound on saved providers. Small enough that the settings page stays a list,
/// large enough for every template plus a few self-hosted endpoints.
pub const MAX_PROVIDERS: usize = 20;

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

/// Settings-layer failure. The command layer maps each variant to one contract
/// error code; SQLite text never crosses IPC.
#[derive(Debug)]
pub enum SettingsError {
    Invalid(FieldError),
    NotFound,
    /// A saved or default provider/model is missing or unusable.
    NotConfigured(&'static str),
    Storage(storage::StorageError),
    /// The OS keychain could not be read or written.
    Keychain,
}

impl From<storage::StorageError> for SettingsError {
    fn from(error: storage::StorageError) -> Self {
        Self::Storage(error)
    }
}

/// The provider and model one run or probe will use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTarget {
    pub provider_id: String,
    pub kind: LlmProviderKind,
    pub base_url: String,
    pub model: String,
    pub key_account: String,
    /// The stored key belongs to this exact endpoint.
    pub endpoint_matches: bool,
}

/// Rows read together so the snapshot can fill `models` and check endpoints
/// without a second query per provider.
type SettingsRows = (LlmSettings, Vec<ProviderRow>, HashMap<String, Vec<String>>);

fn read_rows(connection: &Connection) -> Result<SettingsRows, storage::StorageError> {
    let rows = storage::providers::list(connection)?;
    let grouped = storage::providers::all_models(connection)?;

    let mut providers = Vec::with_capacity(rows.len());
    for row in &rows {
        providers.push(LlmProvider {
            provider_id: row.provider_id.clone(),
            label: row.label.clone(),
            kind: row.kind,
            base_url: row.base_url.clone(),
            // Filled by the caller that owns the keychain check.
            api_key_configured: false,
            models: grouped.get(&row.provider_id).cloned().unwrap_or_default(),
            created_at: row.created_at.clone(),
            updated_at: row.updated_at.clone(),
        });
    }

    let stored_provider = storage::settings::get(connection, KEY_DEFAULT_PROVIDER)?;
    let stored_model = storage::settings::get(connection, KEY_DEFAULT_MODEL)?.unwrap_or_default();
    let default_provider_id = stored_provider
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .filter(|value| rows.iter().any(|row| row.provider_id == *value))
        .map(str::to_string);

    // A default that no longer points at an existing provider or model is
    // reported as unset rather than as a runnable choice. The write paths reject
    // such edits; this only guards against an out-of-band database change.
    let default_model = match default_provider_id.as_deref() {
        Some(provider_id) => {
            let models = grouped.get(provider_id);
            if !stored_model.is_empty()
                && models
                    .map(|models| models.iter().any(|model| model == &stored_model))
                    .unwrap_or(false)
            {
                stored_model
            } else {
                String::new()
            }
        }
        None => String::new(),
    };

    Ok((
        LlmSettings {
            providers,
            default_provider_id,
            default_model,
        },
        rows,
        grouped,
    ))
}

/// Reads the stored LLM settings. `apiKeyConfigured` is always false here; only
/// [`snapshot`] may consult the keychain.
pub fn load_llm(connection: &Connection) -> Result<LlmSettings, storage::StorageError> {
    Ok(read_rows(connection)?.0)
}

/// Builds the IPC snapshot. `key_configured` is injected so tests never touch
/// the real keychain.
///
/// `apiKeyConfigured` is the keychain answer **and** the endpoint binding: a key
/// stored for a different `baseUrl` is not usable, so the UI asks for it again
/// instead of letting it be sent to a new host.
pub fn snapshot<F>(
    connection: &Connection,
    audit_key_status: AuditKeyStatus,
    key_configured: F,
) -> Result<AppSettings, SettingsError>
where
    F: Fn(&str) -> Result<bool, ()>,
{
    let (mut llm, rows, grouped) = read_rows(connection)?;
    for (provider, row) in llm.providers.iter_mut().zip(rows.iter()) {
        let stored = key_configured(&row.key_account).map_err(|_| SettingsError::Keychain)?;
        provider.api_key_configured = stored && endpoint_matches(row);
        provider.models = grouped.get(&row.provider_id).cloned().unwrap_or_default();
    }
    Ok(AppSettings {
        llm,
        policy_version: crate::policy::POLICY_VERSION.to_string(),
        audit_key_status,
    })
}

fn endpoint_matches(row: &ProviderRow) -> bool {
    let recorded = row.api_key_endpoint.trim();
    !recorded.is_empty() && recorded == row.base_url.trim()
}

fn find_row(connection: &Connection, provider_id: &str) -> Result<ProviderRow, SettingsError> {
    storage::providers::get(connection, provider_id)?.ok_or(SettingsError::NotFound)
}

/// Validates one provider edit. Pure, so the rules are unit-tested directly.
pub fn validate_provider(input: &LlmProviderInput) -> Result<(), FieldError> {
    let label = input.label.trim();
    if label.is_empty() {
        return Err(FieldError::new("label", "请填写供应商名称。"));
    }
    if label.chars().count() > MAX_LABEL {
        return Err(FieldError::new("label", "供应商名称过长。"));
    }
    if label.chars().any(char::is_control) {
        return Err(FieldError::new("label", "供应商名称包含控制字符。"));
    }
    validate_base_url(&input.base_url)
}

/// Adds one provider. The default selection is intentionally untouched: a new
/// provider must not silently take over a working configuration.
pub fn create_provider(
    connection: &Connection,
    input: &LlmProviderInput,
) -> Result<LlmSettings, SettingsError> {
    validate_provider(input).map_err(SettingsError::Invalid)?;
    if storage::providers::count(connection)? >= MAX_PROVIDERS {
        return Err(SettingsError::Invalid(FieldError::new(
            "providers",
            "供应商数量已达上限。",
        )));
    }
    storage::providers::create(connection, input)?;
    load_llm(connection).map_err(SettingsError::Storage)
}

/// Updates provider metadata. Changing the protocol or address drops the
/// key-to-endpoint binding; the keychain entry itself is untouched.
pub fn update_provider(
    connection: &Connection,
    provider_id: &str,
    input: &LlmProviderInput,
) -> Result<LlmSettings, SettingsError> {
    validate_provider(input).map_err(SettingsError::Invalid)?;
    let existing = find_row(connection, provider_id)?;
    let clear_binding =
        existing.kind != input.kind || existing.base_url.trim() != input.base_url.trim();
    storage::providers::update(connection, provider_id, input, clear_binding)?
        .ok_or(SettingsError::NotFound)?;
    load_llm(connection).map_err(SettingsError::Storage)
}

/// Deletes one provider, its models and its keychain entry.
///
/// If the key cannot be removed the delete fails: leaving a secret behind for a
/// provider that no longer exists would make it unreachable and un-clearable.
pub fn delete_provider(
    connection: &Connection,
    provider_id: &str,
) -> Result<LlmSettings, SettingsError> {
    let row = find_row(connection, provider_id)?;
    credentials::clear_llm_api_key(&row.key_account).map_err(|_| SettingsError::Keychain)?;

    if !storage::providers::delete(connection, provider_id)? {
        return Err(SettingsError::NotFound);
    }

    let current = load_llm(connection)?;
    if current.default_provider_id.as_deref() == Some(provider_id) {
        storage::settings::set(connection, KEY_DEFAULT_PROVIDER, "")?;
        storage::settings::set(connection, KEY_DEFAULT_MODEL, "")?;
    }
    load_llm(connection).map_err(SettingsError::Storage)
}

/// Stores one API key and binds it to the provider's current endpoint.
pub fn set_provider_api_key(
    connection: &Connection,
    provider_id: &str,
    api_key: &str,
) -> Result<LlmSettings, SettingsError> {
    let row = find_row(connection, provider_id)?;
    match credentials::set_llm_api_key(&row.key_account, api_key) {
        Ok(()) => {}
        Err(LlmKeyError::InvalidLength) => {
            return Err(SettingsError::Invalid(FieldError::new(
                "apiKey",
                "API Key 不能为空或过长。",
            )))
        }
        Err(LlmKeyError::Unavailable) => return Err(SettingsError::Keychain),
    }

    if let Err(error) =
        storage::providers::set_api_key_endpoint(connection, provider_id, &row.base_url)
    {
        // Never leave a stored key without its endpoint binding: an unbound key
        // would become usable again when the address moved back.
        let _ = credentials::clear_llm_api_key(&row.key_account);
        return Err(SettingsError::Storage(error));
    }
    load_llm(connection).map_err(SettingsError::Storage)
}

/// Removes one provider's API key. Idempotent.
pub fn clear_provider_api_key(
    connection: &Connection,
    provider_id: &str,
) -> Result<LlmSettings, SettingsError> {
    let row = find_row(connection, provider_id)?;
    credentials::clear_llm_api_key(&row.key_account).map_err(|_| SettingsError::Keychain)?;
    storage::providers::set_api_key_endpoint(connection, provider_id, "")?;
    load_llm(connection).map_err(SettingsError::Storage)
}

/// Replaces one provider's model list.
///
/// The current default model is protected: removing it would leave a default
/// that cannot be sent, so the edit is rejected until the user picks another
/// default.
pub fn update_provider_models(
    connection: &Connection,
    provider_id: &str,
    models: &[String],
) -> Result<LlmSettings, SettingsError> {
    let row = find_row(connection, provider_id)?;
    let normalised = normalise_models(models);
    let current = load_llm(connection)?;
    if current.default_provider_id.as_deref() == Some(provider_id)
        && !current.default_model.is_empty()
        && !normalised
            .iter()
            .any(|model| model == &current.default_model)
    {
        return Err(SettingsError::Invalid(FieldError::new(
            "models",
            "模型清单必须包含当前默认模型，请先更换默认模型。",
        )));
    }
    storage::providers::replace_models(connection, &row.provider_id, &normalised)?;
    load_llm(connection).map_err(SettingsError::Storage)
}

/// Sets the default provider and model. Both must already be saved together.
pub fn update_default(
    connection: &Connection,
    input: &LlmDefaultInput,
) -> Result<LlmSettings, SettingsError> {
    validate_model(&input.default_model).map_err(SettingsError::Invalid)?;
    let row = find_row(connection, &input.default_provider_id)?;
    let model = input.default_model.trim();
    let models = storage::providers::models(connection, &row.provider_id)?;
    if !models.iter().any(|candidate| candidate == model) {
        return Err(SettingsError::Invalid(FieldError::new(
            "defaultModel",
            "该模型不在供应商的模型清单中。",
        )));
    }

    let transaction = connection
        .unchecked_transaction()
        .map_err(|error| SettingsError::Storage(error.into()))?;
    storage::settings::set(&transaction, KEY_DEFAULT_PROVIDER, &row.provider_id)?;
    storage::settings::set(&transaction, KEY_DEFAULT_MODEL, model)?;
    transaction
        .commit()
        .map_err(|error| SettingsError::Storage(error.into()))?;
    load_llm(connection).map_err(SettingsError::Storage)
}

/// Resolves the provider + model pair for one AI run (`contract.md` §6.4, v2.0).
///
/// `providerId` and `model` are a pair: sending only one is ambiguous and is
/// rejected instead of guessing the other half. Both absent means "use the
/// saved default". A model must belong to the provider's saved list.
pub fn resolve_target(
    connection: &Connection,
    provider_id: Option<&str>,
    model: Option<&str>,
) -> Result<ResolvedTarget, SettingsError> {
    let settings = load_llm(connection)?;
    let requested_provider = provider_id.map(str::trim).filter(|value| !value.is_empty());
    let requested_model = model.map(str::trim).filter(|value| !value.is_empty());

    if requested_provider.is_some() && requested_model.is_none() {
        return Err(SettingsError::Invalid(FieldError::new(
            "model",
            "选择供应商时必须同时指定模型。",
        )));
    }
    if requested_model.is_some() && requested_provider.is_none() {
        // A model alone means "this model on the default provider"; that is the
        // pre-v2 behaviour and stays useful for the workspace picker.
        if settings.default_provider_id.is_none() {
            return Err(SettingsError::NotConfigured(
                "尚未配置模型供应商，请前往设置添加。",
            ));
        }
    }

    let provider_id = match requested_provider {
        Some(value) => value.to_string(),
        None => settings
            .default_provider_id
            .clone()
            .ok_or(SettingsError::NotConfigured(
                "尚未配置模型供应商，请前往设置添加。",
            ))?,
    };
    let row = find_row(connection, &provider_id)?;

    let model = match requested_model {
        Some(value) => {
            validate_model(value).map_err(SettingsError::Invalid)?;
            value.to_string()
        }
        None => {
            let default = settings.default_model.trim();
            if default.is_empty() {
                return Err(SettingsError::NotConfigured(
                    "尚未配置默认模型，请前往设置填写。",
                ));
            }
            default.to_string()
        }
    };

    let models = storage::providers::models(connection, &row.provider_id)?;
    if !models.iter().any(|candidate| candidate == &model) {
        return Err(SettingsError::Invalid(FieldError::new(
            "model",
            "该模型不在供应商的模型清单中。",
        )));
    }

    let endpoint_matches = endpoint_matches(&row);
    Ok(ResolvedTarget {
        provider_id: row.provider_id,
        kind: row.kind,
        base_url: row.base_url,
        model,
        endpoint_matches,
        key_account: row.key_account,
    })
}

/// Resolves a provider for model discovery, before any model is saved.
///
/// The returned target has an empty `model`; only the endpoint and key account
/// are meaningful.
pub fn provider_endpoint(
    connection: &Connection,
    provider_id: &str,
) -> Result<ResolvedTarget, SettingsError> {
    let row = find_row(connection, provider_id)?;
    let endpoint_matches = endpoint_matches(&row);
    Ok(ResolvedTarget {
        provider_id: row.provider_id,
        kind: row.kind,
        base_url: row.base_url,
        model: String::new(),
        endpoint_matches,
        key_account: row.key_account,
    })
}

/// Picks the model for a self-test (`contract.md` §6.6, v2.2).
///
/// An explicit candidate only has to be a well-formed model name: probing a
/// discovered model **before** it is imported is one purpose of the command, so
/// list membership is not required here. Runs stay strict ([`resolve_target`]).
/// Without a candidate the saved default is used when this provider is the
/// default provider; a provider with exactly one model uses that model; anything
/// else asks the caller to choose.
pub fn resolve_probe_target(
    connection: &Connection,
    provider_id: &str,
    model: Option<&str>,
) -> Result<ResolvedTarget, SettingsError> {
    let row = find_row(connection, provider_id)?;
    let models = storage::providers::models(connection, &row.provider_id)?;
    let settings = load_llm(connection)?;

    let candidate = match model.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => {
            validate_model(value).map_err(SettingsError::Invalid)?;
            value.to_string()
        }
        None => {
            let default = settings.default_model.trim().to_string();
            if settings.default_provider_id.as_deref() == Some(row.provider_id.as_str())
                && models.iter().any(|model| model == &default)
            {
                default
            } else if models.len() == 1 {
                models[0].clone()
            } else {
                return Err(SettingsError::NotConfigured(
                    "请选择要测试的模型（先保存模型清单）。",
                ));
            }
        }
    };

    let endpoint_matches = endpoint_matches(&row);
    Ok(ResolvedTarget {
        provider_id: row.provider_id,
        kind: row.kind,
        base_url: row.base_url,
        model: candidate,
        endpoint_matches,
        key_account: row.key_account,
    })
}

/// Reads the stored key for one target. A key bound to another endpoint is not
/// returned at all, so it cannot be sent to the current one.
pub fn target_api_key(
    target: &ResolvedTarget,
) -> Result<Option<zeroize::Zeroizing<String>>, SettingsError> {
    if !target.endpoint_matches {
        return Ok(None);
    }
    credentials::llm_api_key(&target.key_account).map_err(|_| SettingsError::Keychain)
}

/// Model-name rules (`contract.md` §6.6), shared by settings, the run resolver
/// and the self-test.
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

/// Normalises a provider-reported model list (`contract.md` §5.5).
///
/// Provider output is untrusted: entries may repeat, arrive unsorted, carry
/// control characters, exceed the model-name bound or number in the thousands.
/// Only identifiers that would themselves be acceptable model names are kept, so
/// the UI can never offer a value the backend would reject.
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

    fn provider(label: &str, base_url: &str) -> LlmProviderInput {
        LlmProviderInput {
            label: label.to_string(),
            kind: LlmProviderKind::Ollama,
            base_url: base_url.to_string(),
        }
    }

    fn create_with_models(
        connection: &Connection,
        label: &str,
        base_url: &str,
        models: &[&str],
    ) -> String {
        create_provider(connection, &provider(label, base_url)).expect("create");
        let settings = load_llm(connection).expect("load");
        let id = settings
            .providers
            .iter()
            .find(|candidate| candidate.label == label)
            .expect("provider")
            .provider_id
            .clone();
        update_provider_models(
            connection,
            &id,
            &models
                .iter()
                .map(|value| value.to_string())
                .collect::<Vec<_>>(),
        )
        .expect("models");
        id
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
        assert!(validate_base_url("https://example.test/v1?stream=true").is_ok());
    }

    #[test]
    fn blank_or_oversized_values_are_rejected() {
        assert!(validate_base_url("   ").is_err());
        assert!(validate_base_url(&format!("https://example.test/{}", "a".repeat(2100))).is_err());
        assert!(validate_base_url("http://").is_err());
    }

    #[test]
    fn a_new_database_has_no_provider_and_no_default() {
        let connection = open_in_memory().expect("db");
        let llm = load_llm(&connection).expect("load");
        assert!(llm.providers.is_empty());
        assert_eq!(llm.default_provider_id, None);
        assert_eq!(llm.default_model, "");
    }

    #[test]
    fn providers_are_created_sorted_and_without_touching_the_default() {
        let connection = open_in_memory().expect("db");
        create_with_models(&connection, "B", "https://b.example.test/v1", &["m2", "m1"]);
        create_with_models(&connection, "A", "http://127.0.0.1:11434", &["qwen2.5"]);

        let llm = load_llm(&connection).expect("load");
        assert_eq!(
            llm.providers
                .iter()
                .map(|provider| provider.label.as_str())
                .collect::<Vec<_>>(),
            vec!["B", "A"]
        );
        assert_eq!(
            llm.providers[0].models,
            vec!["m1".to_string(), "m2".to_string()]
        );
        assert_eq!(llm.default_provider_id, None);
    }

    #[test]
    fn labels_are_unique_case_insensitively() {
        let connection = open_in_memory().expect("db");
        create_provider(&connection, &provider("Work", "http://127.0.0.1:11434")).expect("first");
        let error = create_provider(&connection, &provider("work", "http://127.0.0.1:11434"))
            .expect_err("duplicate");
        assert!(matches!(
            error,
            SettingsError::Storage(storage::StorageError::Conflict("label"))
        ));
    }

    #[test]
    fn provider_count_is_bounded() {
        let connection = open_in_memory().expect("db");
        for index in 0..MAX_PROVIDERS {
            create_provider(
                &connection,
                &provider(
                    &format!("p{index}"),
                    &format!("http://127.0.0.1:{}", 11_000 + index),
                ),
            )
            .expect("create");
        }
        let error = create_provider(&connection, &provider("extra", "http://127.0.0.1:12000"))
            .expect_err("cap");
        assert!(matches!(error, SettingsError::Invalid(field) if field.field == "providers"));
    }

    #[test]
    fn updating_kind_or_address_clears_the_endpoint_binding() {
        let connection = open_in_memory().expect("db");
        let id = create_with_models(&connection, "A", "http://127.0.0.1:11434", &["m"]);
        // Simulate a stored key binding without touching the keychain.
        storage::providers::set_api_key_endpoint(&connection, &id, "http://127.0.0.1:11434")
            .expect("bind");

        update_provider(
            &connection,
            &id,
            &LlmProviderInput {
                label: "A".to_string(),
                kind: LlmProviderKind::Ollama,
                base_url: "https://remote.example.test/v1".to_string(),
            },
        )
        .expect("update");
        let row = storage::providers::get(&connection, &id)
            .expect("get")
            .expect("row");
        assert!(row.api_key_endpoint.is_empty());
    }

    #[test]
    fn updating_an_unknown_provider_is_not_found() {
        let connection = open_in_memory().expect("db");
        let error = update_provider(
            &connection,
            "missing",
            &provider("A", "http://127.0.0.1:11434"),
        )
        .expect_err("missing");
        assert!(matches!(error, SettingsError::NotFound));
    }

    #[test]
    fn deleting_the_default_provider_clears_the_default() {
        let connection = open_in_memory().expect("db");
        let id = create_with_models(&connection, "A", "http://127.0.0.1:11434", &["m"]);
        update_default(
            &connection,
            &LlmDefaultInput {
                default_provider_id: id.clone(),
                default_model: "m".to_string(),
            },
        )
        .expect("default");

        delete_provider(&connection, &id).expect("delete");
        let llm = load_llm(&connection).expect("load");
        assert!(llm.providers.is_empty());
        assert_eq!(llm.default_provider_id, None);
        assert_eq!(llm.default_model, "");
    }

    #[test]
    fn model_lists_are_normalised_and_bounded() {
        let connection = open_in_memory().expect("db");
        let id = create_with_models(
            &connection,
            "A",
            "http://127.0.0.1:11434",
            &[" z ", "a", "z", "bad\u{7}name"],
        );
        assert_eq!(
            storage::providers::models(&connection, &id).expect("models"),
            vec!["a".to_string(), "z".to_string()]
        );

        let many: Vec<String> = (0..MAX_MODELS + 20)
            .map(|index| format!("m{index:04}"))
            .collect();
        update_provider_models(&connection, &id, &many).expect("many");
        assert_eq!(
            storage::providers::models(&connection, &id)
                .expect("models")
                .len(),
            MAX_MODELS
        );
    }

    #[test]
    fn a_default_model_must_belong_to_the_provider() {
        let connection = open_in_memory().expect("db");
        let id = create_with_models(&connection, "A", "http://127.0.0.1:11434", &["m"]);
        let error = update_default(
            &connection,
            &LlmDefaultInput {
                default_provider_id: id,
                default_model: "other".to_string(),
            },
        )
        .expect_err("not in list");
        assert!(matches!(error, SettingsError::Invalid(field) if field.field == "defaultModel"));
    }

    #[test]
    fn removing_the_current_default_model_is_rejected() {
        let connection = open_in_memory().expect("db");
        let id = create_with_models(
            &connection,
            "A",
            "http://127.0.0.1:11434",
            &["keep", "default"],
        );
        update_default(
            &connection,
            &LlmDefaultInput {
                default_provider_id: id.clone(),
                default_model: "default".to_string(),
            },
        )
        .expect("default");

        let error = update_provider_models(&connection, &id, &["keep".to_string()])
            .expect_err("must keep default");
        assert!(matches!(error, SettingsError::Invalid(field) if field.field == "models"));
        // The rejected edit wrote nothing.
        assert_eq!(
            storage::providers::models(&connection, &id).expect("models"),
            vec!["default".to_string(), "keep".to_string()]
        );
    }

    #[test]
    fn resolving_a_pair_requires_both_halves_and_membership() {
        let connection = open_in_memory().expect("db");
        let id = create_with_models(&connection, "A", "http://127.0.0.1:11434", &["m1", "m2"]);
        update_default(
            &connection,
            &LlmDefaultInput {
                default_provider_id: id.clone(),
                default_model: "m1".to_string(),
            },
        )
        .expect("default");

        let target = resolve_target(&connection, Some(&id), Some("m2")).expect("pair");
        assert_eq!(target.model, "m2");

        let target = resolve_target(&connection, None, Some("m2")).expect("default provider");
        assert_eq!(target.provider_id, id);

        let missing_model =
            resolve_target(&connection, Some(&id), None).expect_err("provider without model");
        assert!(matches!(missing_model, SettingsError::Invalid(field) if field.field == "model"));

        let unknown =
            resolve_target(&connection, Some(&id), Some("nope")).expect_err("not in list");
        assert!(matches!(unknown, SettingsError::Invalid(field) if field.field == "model"));

        let default = resolve_target(&connection, None, None).expect("default pair");
        assert_eq!(default.model, "m1");
    }

    #[test]
    fn a_run_without_a_default_provider_is_not_configured() {
        let connection = open_in_memory().expect("db");
        let error = resolve_target(&connection, None, None).expect_err("no provider");
        assert!(matches!(error, SettingsError::NotConfigured(_)));
    }

    #[test]
    fn probing_without_a_candidate_uses_the_default_or_a_single_model() {
        let connection = open_in_memory().expect("db");
        let single = create_with_models(&connection, "A", "http://127.0.0.1:11434", &["only"]);
        assert_eq!(
            resolve_probe_target(&connection, &single, None)
                .expect("single")
                .model,
            "only"
        );

        let multi = create_with_models(&connection, "B", "https://b.example.test/v1", &["x", "y"]);
        assert!(matches!(
            resolve_probe_target(&connection, &multi, None).expect_err("ambiguous"),
            SettingsError::NotConfigured(_)
        ));
        let chosen = resolve_probe_target(&connection, &multi, Some("y")).expect("candidate");
        assert_eq!(chosen.model, "y");
    }

    #[test]
    fn a_probe_accepts_an_unsaved_candidate_but_a_run_does_not() {
        let connection = open_in_memory().expect("db");
        let id = create_with_models(&connection, "A", "http://127.0.0.1:11434", &["m1"]);

        // v2.2: verifying a discovered model before importing it must not require
        // the model to be saved first.
        let probed =
            resolve_probe_target(&connection, &id, Some("discovered")).expect("unsaved candidate");
        assert_eq!(probed.model, "discovered");

        // Runs are unchanged: an unsaved model can never be sent.
        assert!(matches!(
            resolve_target(&connection, Some(&id), Some("discovered")),
            Err(SettingsError::Invalid(field)) if field.field == "model"
        ));

        // The name rules still apply to a candidate.
        for bad in ["bad\u{7}name", &"x".repeat(MAX_MODEL + 1)] {
            assert!(matches!(
                resolve_probe_target(&connection, &id, Some(bad)),
                Err(SettingsError::Invalid(field)) if field.field == "model"
            ));
        }
    }

    #[test]
    fn a_stale_default_is_not_reported_as_runnable() {
        let connection = open_in_memory().expect("db");
        let id = create_with_models(&connection, "A", "http://127.0.0.1:11434", &["m"]);
        storage::settings::set(&connection, KEY_DEFAULT_PROVIDER, &id).expect("provider");
        storage::settings::set(&connection, KEY_DEFAULT_MODEL, "gone").expect("model");

        let llm = load_llm(&connection).expect("load");
        assert_eq!(llm.default_provider_id.as_deref(), Some(id.as_str()));
        assert_eq!(llm.default_model, "");
    }

    #[test]
    fn snapshot_reports_key_and_audit_state_without_secrets() {
        let connection = open_in_memory().expect("db");
        let id = create_with_models(&connection, "A", "http://127.0.0.1:11434", &["m"]);
        storage::providers::set_api_key_endpoint(&connection, &id, "http://127.0.0.1:11434")
            .expect("bind");

        let settings =
            snapshot(&connection, AuditKeyStatus::Available, |_| Ok(true)).expect("snapshot");
        assert!(settings.llm.providers[0].api_key_configured);
        assert_eq!(settings.audit_key_status, AuditKeyStatus::Available);
        assert_eq!(settings.policy_version, crate::policy::POLICY_VERSION);

        // A key stored for another endpoint must not be reported as usable.
        storage::providers::set_api_key_endpoint(&connection, &id, "https://other.example.test")
            .expect("other binding");
        let settings =
            snapshot(&connection, AuditKeyStatus::Available, |_| Ok(true)).expect("snapshot");
        assert!(!settings.llm.providers[0].api_key_configured);
    }

    #[test]
    fn snapshot_reports_keychain_failure_instead_of_guessing() {
        let connection = open_in_memory().expect("db");
        create_with_models(&connection, "A", "http://127.0.0.1:11434", &["m"]);
        let error =
            snapshot(&connection, AuditKeyStatus::Available, |_| Err(())).expect_err("keychain");
        assert!(matches!(error, SettingsError::Keychain));
    }

    #[test]
    fn model_names_are_deduplicated_sorted_and_trimmed() {
        let models = normalise_models(vec!["  b ", "a", "b", "A", ""]);
        assert_eq!(
            models,
            vec!["A".to_string(), "a".to_string(), "b".to_string()]
        );
    }

    #[test]
    fn unusable_model_names_are_dropped_from_the_catalogue() {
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

        let empty = model_catalog(Vec::<String>::new(), true);
        assert!(empty.models.is_empty());
        assert_eq!(empty.source, LlmModelSource::Provider);
    }
}
