//! Rust-owned native confirmation dialog (`contract.md` §9.2).
//!
//! The webview never supplies the text shown here. Every line is derived from
//! the backend proposal and the policy assessment. The dialog is a real OS
//! message box (`rfd`), not an in-app modal, and only one can be open at a time.
//!
//! On Windows the custom button labels require the Common Controls 6.0
//! assembly. `build.rs` already embeds that manifest for the app and test
//! binaries; the `rfd/common-controls-v6` feature enables the matching API.

use std::sync::Mutex;

use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};

use crate::types::approval::{
    AgentToolName, ApprovalDecisionKind, CapabilityTag, RiskAssessment, RiskLevel,
};

/// Everything the dialog needs. Built from the stored proposal, never from a
/// webview argument.
#[derive(Debug, Clone)]
pub struct NativeRequest {
    pub host_label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub tool: AgentToolName,
    pub command: String,
    pub purpose: String,
    pub risk: RiskAssessment,
    pub allow_scope: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeChoice {
    AllowOnce,
    AllowConversationScope,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeError {
    /// Another dialog is already open (`contract.md` §9.2: no dialog storms).
    Busy,
    /// The platform could not create the dialog. The caller must not execute.
    Unavailable,
}

pub trait NativeConfirmer: Send + Sync {
    fn confirm(&self, request: &NativeRequest) -> Result<NativeChoice, NativeError>;
}

/// OS-native implementation. The blocking call is run on a blocking task by
/// the approval service so the async runtime is never stalled.
pub struct RfdConfirmer;

static DIALOG: Mutex<()> = Mutex::new(());

impl NativeConfirmer for RfdConfirmer {
    fn confirm(&self, request: &NativeRequest) -> Result<NativeChoice, NativeError> {
        let _guard = DIALOG.try_lock().map_err(|_| NativeError::Busy)?;

        let buttons = if request.allow_scope {
            MessageButtons::YesNoCancelCustom(
                "允许本对话同类".to_string(),
                "仅本次".to_string(),
                "拒绝".to_string(),
            )
        } else {
            MessageButtons::OkCancelCustom("仅本次允许".to_string(), "拒绝".to_string())
        };
        let level = if request.risk.level >= RiskLevel::High {
            MessageLevel::Warning
        } else {
            MessageLevel::Info
        };

        let result = MessageDialog::new()
            .set_title("Signet 执行确认")
            .set_description(description(request))
            .set_buttons(buttons)
            .set_level(level)
            .show();

        Ok(match result {
            MessageDialogResult::Ok => NativeChoice::AllowOnce,
            MessageDialogResult::Yes => NativeChoice::AllowConversationScope,
            MessageDialogResult::Custom(label) if label == "仅本次" => NativeChoice::AllowOnce,
            MessageDialogResult::Custom(label) if label == "允许本对话同类" => {
                NativeChoice::AllowConversationScope
            }
            // Cancel, No, an unknown custom label, or a closed dialog all mean
            // "do not execute". A closed dialog must never default to allow.
            _ => NativeChoice::Deny,
        })
    }
}

fn description(request: &NativeRequest) -> String {
    let risk = risk_label(request.risk.level);
    let capabilities = if request.risk.capabilities.is_empty() {
        "无".to_string()
    } else {
        request
            .risk
            .capabilities
            .iter()
            .map(capability_label)
            .collect::<Vec<_>>()
            .join("、")
    };
    let rollback = request
        .risk
        .rollback
        .clone()
        .unwrap_or_else(|| "无自动回滚".to_string());
    let scope = if request.allow_scope {
        "本对话同类：15 分钟内自动批准同一工具、同一能力集合、同一目标类别的中低危命令。"
    } else {
        "仅本次：只执行这一次，不创建任何范围授权。"
    };
    let tool = tool_label(request.tool);

    format!(
        "主机：{label}（{username}@{host}:{port}）\n\
         工具：{tool}\n\
         命令：\n{command}\n\n\
         目的（模型说明，未经验证）：{purpose}\n\
         风险：{risk}\n\
         能力：{capabilities}\n\
         影响：{impact}\n\
         回滚：{rollback}\n\
         授权：{scope}\n\n\
         取消或关闭此窗口等同于拒绝。",
        label = request.host_label,
        username = request.username,
        host = request.host,
        port = request.port,
        tool = tool,
        command = request.command,
        purpose = request.purpose,
        risk = risk,
        capabilities = capabilities,
        impact = request.risk.impact,
        rollback = rollback,
        scope = scope,
    )
}

fn tool_label(tool: AgentToolName) -> &'static str {
    match tool {
        AgentToolName::ExecCommand => "执行命令",
        AgentToolName::ReadFile => "读取文件",
        AgentToolName::ListDir => "列出目录",
        AgentToolName::GetSystemInfo => "读取系统信息",
    }
}

fn risk_label(level: RiskLevel) -> &'static str {
    match level {
        RiskLevel::Low => "低",
        RiskLevel::Medium => "中",
        RiskLevel::High => "高",
        RiskLevel::Critical => "严重",
    }
}

fn capability_label(capability: &CapabilityTag) -> &'static str {
    match capability {
        CapabilityTag::ReadFile => "读取文件",
        CapabilityTag::WriteFile => "写入文件",
        CapabilityTag::DeleteFile => "删除文件",
        CapabilityTag::Privilege => "提权",
        CapabilityTag::NetworkEgress => "网络出站",
        CapabilityTag::PackageManager => "包管理",
        CapabilityTag::ServiceControl => "服务控制",
        CapabilityTag::ProcessControl => "进程控制",
        CapabilityTag::SystemConfig => "系统配置",
        CapabilityTag::BootConfig => "启动配置",
        CapabilityTag::Disk => "磁盘操作",
        CapabilityTag::UserManagement => "用户管理",
        CapabilityTag::Unknown => "未知能力",
    }
}

/// Maps the native dialog's choice back to the decision it actually grants.
/// A scope request that the user downgrades to "仅本次" must not create a grant.
pub fn granted_decision(choice: NativeChoice) -> Option<ApprovalDecisionKind> {
    match choice {
        NativeChoice::AllowOnce => Some(ApprovalDecisionKind::AllowOnce),
        NativeChoice::AllowConversationScope => Some(ApprovalDecisionKind::AllowConversationScope),
        NativeChoice::Deny => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(allow_scope: bool) -> NativeRequest {
        NativeRequest {
            host_label: "演示服务器".to_string(),
            host: "demo.example".to_string(),
            port: 22,
            username: "demo".to_string(),
            tool: AgentToolName::ExecCommand,
            command: "systemctl restart nginx".to_string(),
            purpose: "重启演示服务".to_string(),
            risk: RiskAssessment {
                level: RiskLevel::Medium,
                capabilities: vec![CapabilityTag::ServiceControl],
                summary: "改变服务运行状态".to_string(),
                impact: "服务将短暂中断".to_string(),
                rollback: Some("如服务异常，可重新启动".to_string()),
                reasons: vec!["识别到服务控制".to_string()],
                requires_approval: true,
                allowed_decisions: vec![
                    ApprovalDecisionKind::AllowOnce,
                    ApprovalDecisionKind::AllowConversationScope,
                    ApprovalDecisionKind::Deny,
                ],
                policy_version: "test".to_string(),
            },
            allow_scope,
        }
    }

    #[test]
    fn description_is_generated_from_the_proposal_only() {
        let text = description(&request(true));
        assert!(text.contains("演示服务器"));
        assert!(text.contains("systemctl restart nginx"));
        assert!(text.contains("目的（模型说明，未经验证）"));
        assert!(text.contains("本对话同类"));
        assert!(text.contains("取消或关闭此窗口等同于拒绝"));
    }

    #[test]
    fn high_risk_description_does_not_offer_scope() {
        let mut value = request(false);
        value.risk.level = RiskLevel::Critical;
        // The policy returns `None` for irreversible operations; this fixture
        // previously kept the medium-risk rollback text and contradicted itself.
        value.risk.rollback = None;
        let text = description(&value);
        assert!(text.contains("仅本次"));
        assert!(!text.contains("本对话同类：15 分钟"));
        assert!(text.contains("无自动回滚"));
    }

    #[test]
    fn a_cancelled_dialog_never_maps_to_an_allow() {
        assert_eq!(granted_decision(NativeChoice::Deny), None);
        assert_eq!(
            granted_decision(NativeChoice::AllowOnce),
            Some(ApprovalDecisionKind::AllowOnce)
        );
        assert_eq!(
            granted_decision(NativeChoice::AllowConversationScope),
            Some(ApprovalDecisionKind::AllowConversationScope)
        );
    }
}
