//! Error model used only by the legacy prototype commands (`ssh_*`).
//!
//! It is intentionally separate from [`crate::error`]: the prototype frontend
//! (`src/lib/api.ts` and `App.tsx`) still branches on string codes such as
//! `unknownHostKey`, which are outside the target closed `ErrorCode` set. This
//! module disappears together with the legacy commands once the prototype is
//! migrated to `src/lib/runtime`.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_key: Option<String>,
}

impl CommandError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            fingerprint: None,
            host_key: None,
        }
    }

    pub fn not_connected() -> Self {
        Self::new("notConnected", "SSH 会话不存在或已断开")
    }

    pub fn auth_failed() -> Self {
        Self::new("authFailed", "认证失败，请检查用户名和凭据")
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self::new("timeout", message)
    }

    pub fn ssh(error: russh::Error) -> Self {
        Self::new("sshError", format!("SSH 操作失败：{error}"))
    }

    pub fn host_key(
        code: impl Into<String>,
        message: impl Into<String>,
        fingerprint: impl Into<String>,
        host_key: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            fingerprint: Some(fingerprint.into()),
            host_key: Some(host_key.into()),
        }
    }
}
