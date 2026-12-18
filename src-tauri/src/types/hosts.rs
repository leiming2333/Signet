//! Host metadata and credential lifecycle types (`contract.md` §5.1).

use std::fmt;

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::ErrorCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AuthKind {
    Password,
    PrivateKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionState {
    Idle,
    Connecting,
    Connected,
    Disconnected,
    Failed,
}

/// One-shot credential input.
///
/// The custom `Debug` impl is deliberate: this type must never leak a password
/// or passphrase through `tracing`, panic messages or error formatting.
#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum CredentialInput {
    Password { password: String },
    PrivateKeyPassphrase { passphrase: String },
}

impl fmt::Debug for CredentialInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CredentialInput::Password { .. } => {
                f.write_str("CredentialInput::Password(<redacted>)")
            }
            CredentialInput::PrivateKeyPassphrase { .. } => {
                f.write_str("CredentialInput::PrivateKeyPassphrase(<redacted>)")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CredentialStatus {
    /// A usable secret exists in this process or in the OS keychain.
    pub configured: bool,
    /// The secret has been written to the OS keychain; `false` means memory only.
    pub persisted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HostConnection {
    pub state: ConnectionState,
    pub session_id: Option<String>,
    pub error_code: Option<ErrorCode>,
    pub error_message: Option<String>,
}

#[allow(dead_code)] // Producer side lands with host listing (P1b).
impl HostConnection {
    pub fn idle() -> Self {
        Self {
            state: ConnectionState::Idle,
            session_id: None,
            error_code: None,
            error_message: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HostSummary {
    pub host_id: String,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_kind: AuthKind,
    pub credential: CredentialStatus,
    pub known_host_fingerprint: Option<String>,
    pub connection: HostConnection,
    pub last_connected_at: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HostDetail {
    pub host_id: String,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_kind: AuthKind,
    pub credential: CredentialStatus,
    pub known_host_fingerprint: Option<String>,
    pub connection: HostConnection,
    pub last_connected_at: Option<String>,
    pub updated_at: String,
    /// Private key path, never private key material.
    pub key_path: Option<String>,
    pub created_at: String,
}

/// Create/update payload. `deny_unknown_fields` prevents the webview from
/// smuggling fields that the Rust side would otherwise ignore (for example a
/// credential) into a metadata write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostInput {
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_kind: AuthKind,
    pub key_path: Option<String>,
}

/// 一条 `~/.ssh/config` 导入警告。枚举而不是自由文本，前端才能稳定映射文案。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SshConfigWarning {
    /// 没有 `User`，使用了本机登录用户名。
    MissingUserDefaulted,
    /// 没有 `User` 且无法解析本机用户名；该候选不能直接导入。
    UserUnresolved,
    /// 文件包含 `Match` 块，导入只按 `Host` 计算，结果可能不完整。
    MatchIgnored,
    /// `Include` 指向 `~/.ssh` 之外，已跳过。
    IncludeOutsideSshDir,
    /// `Include` 的文件不存在或不可读。
    IncludeNotFound,
    /// `Include` 的文件存在但读取失败。
    IncludeUnreadable,
    /// `Include` 使用了通配符或 `~user`，当前版本不展开。
    IncludeUnsupportedPattern,
    /// `Include` 嵌套超过深度上限。
    IncludeDepthExceeded,
    /// `Include` 文件数量超过上限。
    IncludeLimitExceeded,
    /// 同一个主机匹配到多把 `IdentityFile`，只取第一把。
    MultipleIdentityFiles,
    /// `ProxyJump` / `ProxyCommand` 不在导入支持范围内。
    ProxyJumpUnsupported,
    /// 行无法解析（例如端口非法），该行被忽略。
    MalformedLine,
}

/// 一个可导入的 SSH 配置候选。只含元数据，不含私钥内容或任何秘密。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SshConfigImportEntry {
    /// `Host` 中不带通配符的别名。
    pub alias: String,
    /// `HostName`，缺省等于 `alias`。
    pub host: String,
    pub port: u16,
    /// `User`；缺省时回退本机登录用户名，无法解析时为 `None`。
    pub username: Option<String>,
    pub auth_kind: AuthKind,
    /// `IdentityFile` 展开后的路径；只回传路径，不读取文件。
    pub key_path: Option<String>,
    /// 该候选来自哪个配置文件（便于用户核对 Include）。
    pub source: String,
    /// `Host` 指令所在行号。
    pub line: u32,
    /// 已对现有主机标签去重后的建议名称。
    pub suggested_label: String,
    /// 已存在同一 `host + port + username` 的主机时，返回其 id。
    pub existing_host_id: Option<String>,
    pub warnings: Vec<SshConfigWarning>,
}

/// `hosts_import_ssh_config` 的预览结果，不产生任何写入或连接。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SshConfigImportPreview {
    /// `~/.ssh/config` 是否存在。文件不存在是正常空态，不是错误。
    pub found: bool,
    /// 只回显读取的路径，不回传文件内容。
    pub path: String,
    pub entries: Vec<SshConfigImportEntry>,
    /// 文件级警告（Include、Match、畸形行）。
    pub warnings: Vec<SshConfigWarning>,
}
