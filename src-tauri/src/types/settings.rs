//! LLM and application settings types (`contract.md` §5.5).
//!
//! The API key itself never appears in these types. Only `apiKeyConfigured` may
//! cross the IPC boundary.

use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LlmProvider {
    OpenaiCompatible,
    Ollama,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LlmSettings {
    pub provider: LlmProvider,
    pub base_url: String,
    pub model: String,
    pub api_key_configured: bool,
}

/// Editable LLM fields. Never contains the API key, and extra fields are
/// rejected so a caller cannot turn this into a key-writing command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LlmSettingsInput {
    pub provider: LlmProvider,
    pub base_url: String,
    pub model: String,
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
    /// The query failed; the caller must fall back to free-text entry instead of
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
