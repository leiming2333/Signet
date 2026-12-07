//! LLM and application settings types (`contract.md` §5.5, v2.0).
//!
//! The API key itself never appears in these types. Only `apiKeyConfigured` may
//! cross the IPC boundary. Providers and their saved model lists are non-secret
//! metadata stored in SQLite; the key stays in the OS keychain.

use serde::{Deserialize, Serialize};
use specta::Type;

/// Wire protocol a provider speaks (`contract.md` §5.5, v2.0).
///
/// This used to be called `LlmProvider`, but a provider is now the saved
/// supplier record below; the protocol is only one of its fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LlmProviderKind {
    OpenaiCompatible,
    Ollama,
}

/// One saved provider, never carrying key material.
///
/// `models` is the user-managed list for this provider. It is sorted and bounded
/// by the backend; discovery results are only imported through an explicit
/// settings command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LlmProvider {
    pub provider_id: String,
    pub label: String,
    pub kind: LlmProviderKind,
    pub base_url: String,
    pub api_key_configured: bool,
    pub models: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Editable provider fields. Never contains the API key, and extra fields are
/// rejected so a caller cannot turn this into a key-writing command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LlmProviderInput {
    pub label: String,
    pub kind: LlmProviderKind,
    pub base_url: String,
}

/// The single saved default selection (`contract.md` §5.5, v2.0).
///
/// Both fields must belong to the same provider. A default can be absent only
/// when no provider is configured; deleting the default provider clears it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LlmSettings {
    pub providers: Vec<LlmProvider>,
    pub default_provider_id: Option<String>,
    pub default_model: String,
}

/// Editable default selection. Never contains an API key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LlmDefaultInput {
    pub default_provider_id: String,
    pub default_model: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AuditKeyStatus {
    Available,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub llm: LlmSettings,
    pub policy_version: String,
    pub audit_key_status: AuditKeyStatus,
}

/// Outcome of one model connectivity self-test (`contract.md` §5.5, §6.6).
///
/// `reply_preview` is redacted and capped before it crosses IPC. The probe never
/// returns the prompt, the endpoint or the API key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LlmTestResult {
    pub latency_ms: u64,
    pub reply_preview: String,
}

/// Where a model list came from (`contract.md` §5.5, v1.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LlmModelSource {
    /// The provider answered with its model identifiers.
    Provider,
    /// The query failed; the caller must fall back to manual entry instead of
    /// concluding that no models exist.
    Unavailable,
}

/// One provider's advertised models (`contract.md` §5.5, v1.5).
///
/// Only identifiers are carried. Names are deduplicated, sorted and truncated by
/// the backend so the UI can render a bounded list without trusting the provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LlmModelCatalog {
    pub models: Vec<String>,
    pub source: LlmModelSource,
}
