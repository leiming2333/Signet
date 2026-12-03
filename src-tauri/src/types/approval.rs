//! Risk assessment, command proposals and approval decisions
//! (`contract.md` §5.4, §9).
//!
//! The frontend only renders what these types carry. It never derives risk,
//! allowed decisions or scope eligibility on its own.

use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Type,
)]
#[serde(rename_all = "camelCase")]
pub enum CapabilityTag {
    ReadFile,
    WriteFile,
    DeleteFile,
    Privilege,
    NetworkEgress,
    PackageManager,
    ServiceControl,
    ProcessControl,
    SystemConfig,
    BootConfig,
    Disk,
    UserManagement,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalDecisionKind {
    AllowOnce,
    AllowConversationScope,
    Deny,
}

/// A decision submitted by the user. Only an enum is accepted; there is no
/// boolean `approved` field and no caller supplied scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ApprovalDecision {
    AllowOnce,
    AllowConversationScope,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ConfirmationSource {
    NativeDialog,
    ConversationScope,
    Policy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalMode {
    Once,
    ConversationScope,
    PolicyReadOnly,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RiskAssessment {
    pub level: RiskLevel,
    pub capabilities: Vec<CapabilityTag>,
    pub summary: String,
    pub impact: String,
    pub rollback: Option<String>,
    pub reasons: Vec<String>,
    pub requires_approval: bool,
    /// Decisions the backend will accept for this proposal. The UI renders
    /// exactly this list.
    pub allowed_decisions: Vec<ApprovalDecisionKind>,
    pub policy_version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ProposalStatus {
    Pending,
    PendingConfirmation,
    Approved,
    Denied,
    Expired,
    Executing,
    Succeeded,
    Failed,
    Cancelled,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProposalApproval {
    pub mode: ApprovalMode,
    pub confirmed_by: ConfirmationSource,
    pub decided_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ExecutionOutcome {
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProposalExecution {
    pub started_at: String,
    pub finished_at: Option<String>,
    pub duration_ms: Option<u32>,
    pub exit_code: Option<i32>,
    pub outcome: ExecutionOutcome,
    /// Already redacted, at most 2 KiB.
    pub result_preview: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AgentToolName {
    ExecCommand,
    ReadFile,
    ListDir,
    GetSystemInfo,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CommandProposal {
    pub proposal_id: String,
    pub run_id: String,
    pub conversation_id: String,
    pub session_id: String,
    pub host_id: String,
    pub tool: AgentToolName,
    pub command: String,
    pub purpose: String,
    pub risk: RiskAssessment,
    pub status: ProposalStatus,
    pub created_at: String,
    pub expires_at: String,
    pub approval: Option<ProposalApproval>,
    pub execution: Option<ProposalExecution>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalResultStatus {
    Approved,
    Denied,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum EffectiveScope {
    Once,
    Conversation,
    #[serde(rename = "none")]
    NoScope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum NativeConfirmation {
    Confirmed,
    Denied,
    NotRequired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalResult {
    pub proposal_id: String,
    pub status: ApprovalResultStatus,
    pub decision: Option<ApprovalDecisionKind>,
    pub effective_scope: EffectiveScope,
    pub confirmed_by: Option<ConfirmationSource>,
    pub native_confirmation: NativeConfirmation,
    pub decided_at: String,
}
