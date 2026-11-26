//! AI conversation, tool call and streaming event types (`contract.md` §5.4, §8.2).

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::CommandError;
use crate::types::approval::{ApprovalResult, CommandProposal};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ChatRole {
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub message_id: String,
    pub role: ChatRole,
    pub text: String,
    pub at: String,
    pub tool_call_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ToolCallStatus {
    Running,
    Ok,
    Error,
    Denied,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallView {
    pub call_id: String,
    pub tool: super::approval::AgentToolName,
    pub title: String,
    pub status: ToolCallStatus,
    pub argument_preview: String,
    pub result_preview: Option<String>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u32>,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConversationView {
    pub conversation_id: String,
    pub session_id: String,
    pub messages: Vec<ChatMessage>,
    pub tool_calls: Vec<ToolCallView>,
    pub proposals: Vec<CommandProposal>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiRunHandle {
    pub run_id: String,
    pub conversation_id: String,
    pub started_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ToolCallFinishStatus {
    Ok,
    Error,
    Denied,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum RunFinishStatus {
    Completed,
    Cancelled,
    Failed,
}

/// Streamed over the `ai_send_message` channel.
///
/// `seq` starts at 1 and is contiguous within a run. Exactly one `runFinished`
/// is sent, and nothing follows it.
///
/// `large_enum_variant` is allowed on purpose: these are short-lived stream
/// events built one at a time and dropped after serialization, so the memory
/// saving from boxing would not pay for itself, and boxing would change the
/// generated TypeScript shape that the contract fixes.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AiEvent {
    RunStarted {
        run_id: String,
        seq: u32,
        at: String,
        conversation_id: String,
    },
    AssistantDelta {
        run_id: String,
        seq: u32,
        at: String,
        text: String,
    },
    AssistantMessage {
        run_id: String,
        seq: u32,
        at: String,
        text: String,
    },
    ToolCallStarted {
        run_id: String,
        seq: u32,
        at: String,
        call_id: String,
        tool: super::approval::AgentToolName,
        title: String,
        argument_preview: String,
    },
    ToolCallFinished {
        run_id: String,
        seq: u32,
        at: String,
        call_id: String,
        status: ToolCallFinishStatus,
        duration_ms: u32,
        result_preview: Option<String>,
        exit_code: Option<i32>,
    },
    ProposalCreated {
        run_id: String,
        seq: u32,
        at: String,
        proposal: CommandProposal,
    },
    ApprovalResolved {
        run_id: String,
        seq: u32,
        at: String,
        proposal_id: String,
        result: ApprovalResult,
    },
    RunFinished {
        run_id: String,
        seq: u32,
        at: String,
        status: RunFinishStatus,
        error: Option<CommandError>,
    },
}
