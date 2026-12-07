//! AI conversation service (P3, `contract.md` §6.4 / §8.2).
//!
//! One conversation per SSH session, held in memory and deleted when the
//! session closes. A run may contain several model turns: the model proposes a
//! tool call, the backend creates a proposal, a human decision (and the native
//! dialog) gates execution, and the redacted result is fed back to the model.
//!
//! Security properties:
//! - the backend never accepts terminal scrollback: context is the conversation
//!   plus host metadata, both bounded;
//! - the model cannot execute anything. It can only ask for a tool call; the
//!   approval service owns the decision and the run loop owns execution;
//! - every proposal, approval and execution is audited fail-closed before the
//!   next step; a missing audit key stops execution;
//! - every delta, tool result and final message is redacted before it leaves the
//!   process;
//! - one active run per session; cancel stops reading the provider stream and
//!   rejects pending proposals;
//! - `session_close` / reconnect drop the conversation and cancel the run.

pub mod provider;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use tauri::ipc::Channel;
use tokio::sync::Notify;
use uuid::Uuid;

use crate::approval::{ApprovalService, Gate, ProposalDraft, APPROVAL_TTL};
use crate::audit::record::AuditSink;
use crate::audit::NewEntry;
use crate::error::{CommandError, ErrorCode};
use crate::ssh::SessionRegistry;
use crate::storage::now_rfc3339_millis;
use crate::types::ai::{
    AiEvent, AiRunHandle, ChatMessage, ChatRole, ConversationView, RunFinishStatus,
    ToolCallFinishStatus, ToolCallStatus, ToolCallView,
};
use crate::types::approval::{
    AgentToolName, ApprovalResult, ApprovalResultStatus, CommandProposal, ExecutionOutcome,
    ProposalExecution, ProposalStatus,
};
use crate::types::audit::{AuditActor, AuditKind, AuditOutcome};

use self::provider::{ChatTurn, LlmRequest, ProviderError, ToolCall, ToolSpec};

/// `ConversationView` returns at most this many messages (§5.4).
const MAX_MESSAGES: usize = 200;
/// Hard cap on one user message. Larger pastes belong in the terminal.
pub const MAX_USER_TEXT_BYTES: usize = 16 * 1024;
/// Context window sent to the model: newest first, bounded by count and bytes.
const MAX_CONTEXT_MESSAGES: usize = 40;
const MAX_CONTEXT_BYTES: usize = 48 * 1024;
/// Stream coalescing (§8.2): 30 ms or 2 KiB, whichever comes first.
const DELTA_FLUSH_INTERVAL: Duration = Duration::from_millis(30);
const DELTA_FLUSH_BYTES: usize = 2 * 1024;
/// A runaway answer stops the stream instead of growing without bound.
const MAX_RESPONSE_BYTES: usize = 512 * 1024;
/// A run may ask for at most this many model turns.
const MAX_TOOL_ROUNDS: usize = 4;
/// Hard cap on tool calls in one run, across all model turns.
const MAX_TOOL_CALLS_PER_RUN: usize = 8;
/// Tool results sent back to the model are capped (`contract.md` §10.5).
const MAX_TOOL_RESULT_BYTES: usize = 64 * 1024;
/// `toolCallFinished.resultPreview` is capped at 2 KiB.
const MAX_PREVIEW_BYTES: usize = 2 * 1024;
/// View history for tool calls and proposals.
const MAX_TOOL_CALLS: usize = 100;
const MAX_PROPOSALS: usize = 100;

const TOOL_EXEC_COMMAND: &str = "exec_command";
const TOOL_READ_FILE: &str = "read_file";
const TOOL_LIST_DIR: &str = "list_dir";
const TOOL_GET_SYSTEM_INFO: &str = "get_system_info";

/// In-memory conversations keyed by `sessionId`.
#[derive(Default)]
pub struct AiService {
    conversations: Mutex<HashMap<String, ConversationEntry>>,
}

impl AiService {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the conversation for a session, creating an empty one on first
    /// read. The caller has already checked that the session exists.
    pub fn view(&self, session_id: &str) -> ConversationView {
        let Ok(mut conversations) = self.conversations.lock() else {
            // A poisoned lock means a previous panic left state unknown. Return an
            // empty view rather than fabricated history; the command layer has
            // already validated the session.
            return empty_view(session_id);
        };
        let entry = conversations
            .entry(session_id.to_string())
            .or_insert_with(ConversationEntry::new);
        entry.view(session_id)
    }

    /// Records the user message and reserves the single run slot.
    ///
    /// Returns the handle, the cancel flag and the context snapshot. Nothing is
    /// written when another run is active.
    pub fn begin_run(&self, session_id: &str, text: &str) -> Result<RunStart, CommandError> {
        let mut conversations = self
            .conversations
            .lock()
            .map_err(|_| CommandError::internal("对话状态当前不可用。"))?;
        let entry = conversations
            .entry(session_id.to_string())
            .or_insert_with(ConversationEntry::new);

        if entry.active.is_some() {
            return Err(CommandError::new(
                ErrorCode::RunBusy,
                "当前会话已有 AI 运行，请等待完成或先取消。",
            ));
        }

        let at = now_rfc3339_millis();
        entry.push(ChatMessage {
            message_id: Uuid::new_v4().to_string(),
            role: ChatRole::User,
            text: text.to_string(),
            at: at.clone(),
            tool_call_id: None,
        });

        let run_id = Uuid::new_v4().to_string();
        let cancel = Arc::new(CancelFlag::new());
        entry.active = Some(ActiveRun {
            run_id: run_id.clone(),
            cancel: Arc::clone(&cancel),
        });
        entry.updated_at = at.clone();

        Ok(RunStart {
            handle: AiRunHandle {
                run_id,
                conversation_id: entry.conversation_id.clone(),
                started_at: at,
            },
            cancel,
            context: entry.recent_messages(),
        })
    }

    /// Releases the run slot and, when the run produced text, appends the
    /// assistant message. Ignored when the entry was already dropped or a newer
    /// run owns the slot.
    pub fn finish_run(&self, session_id: &str, run_id: &str, assistant: Option<&str>) {
        let Ok(mut conversations) = self.conversations.lock() else {
            return;
        };
        let Some(entry) = conversations.get_mut(session_id) else {
            return;
        };
        if entry.active.as_ref().map(|run| run.run_id.as_str()) != Some(run_id) {
            return;
        }
        if let Some(text) = assistant.filter(|text| !text.trim().is_empty()) {
            entry.push(ChatMessage {
                message_id: Uuid::new_v4().to_string(),
                role: ChatRole::Assistant,
                text: text.to_string(),
                at: now_rfc3339_millis(),
                tool_call_id: None,
            });
        }
        // A cancelled or failed run must not leave a card that looks live.
        for call in &mut entry.tool_calls {
            if call.status == ToolCallStatus::Running {
                call.status = ToolCallStatus::Cancelled;
                if call.result_preview.is_none() {
                    call.result_preview = Some("AI 运行已结束，未执行。".to_string());
                }
                call.duration_ms.get_or_insert(0);
            }
        }
        entry.active = None;
        entry.updated_at = now_rfc3339_millis();
    }

    /// Marks a run cancelled. The run task observes the flag, stops reading the
    /// provider stream and emits `runFinished(cancelled)`.
    pub fn cancel(&self, run_id: &str) -> Result<(), CommandError> {
        let conversations = self
            .conversations
            .lock()
            .map_err(|_| CommandError::internal("对话状态当前不可用。"))?;
        for entry in conversations.values() {
            if let Some(active) = &entry.active {
                if active.run_id == run_id {
                    active.cancel.cancel();
                    return Ok(());
                }
            }
        }
        Err(CommandError::new(
            ErrorCode::RunNotFound,
            "该 AI 运行已结束或不存在。",
        ))
    }

    /// Cancels the active run for a session but keeps its history. Used when the
    /// transport drops: the user may reconnect, but the old run must stop.
    pub fn cancel_session(&self, session_id: &str) {
        let Ok(conversations) = self.conversations.lock() else {
            return;
        };
        if let Some(entry) = conversations.get(session_id) {
            if let Some(active) = &entry.active {
                active.cancel.cancel();
            }
        }
    }

    /// Drops a session's conversation and cancels any active run. Called from
    /// `session_close` and reconnect: history must not leak into a new session.
    pub fn drop_session(&self, session_id: &str) {
        let Ok(mut conversations) = self.conversations.lock() else {
            return;
        };
        if let Some(entry) = conversations.remove(session_id) {
            if let Some(active) = entry.active {
                active.cancel.cancel();
            }
        }
    }

    /// Adds one tool call card to the conversation view.
    pub fn record_tool_call(&self, session_id: &str, call: ToolCallView) {
        let Ok(mut conversations) = self.conversations.lock() else {
            return;
        };
        let Some(entry) = conversations.get_mut(session_id) else {
            return;
        };
        entry.tool_calls.push_back(call);
        while entry.tool_calls.len() > MAX_TOOL_CALLS {
            entry.tool_calls.pop_front();
        }
        entry.updated_at = now_rfc3339_millis();
    }

    /// Mutates one tool call card. Unknown ids are ignored.
    pub fn update_tool_call<F>(&self, session_id: &str, call_id: &str, update: F)
    where
        F: FnOnce(&mut ToolCallView),
    {
        let Ok(mut conversations) = self.conversations.lock() else {
            return;
        };
        let Some(entry) = conversations.get_mut(session_id) else {
            return;
        };
        if let Some(call) = entry
            .tool_calls
            .iter_mut()
            .find(|call| call.call_id == call_id)
        {
            update(call);
        }
        entry.updated_at = now_rfc3339_millis();
    }

    /// Adds one proposal to the conversation view.
    pub fn record_proposal(&self, session_id: &str, proposal: CommandProposal) {
        let Ok(mut conversations) = self.conversations.lock() else {
            return;
        };
        let Some(entry) = conversations.get_mut(session_id) else {
            return;
        };
        entry.proposals.push_back(proposal);
        while entry.proposals.len() > MAX_PROPOSALS {
            entry.proposals.pop_front();
        }
        entry.updated_at = now_rfc3339_millis();
    }

    /// Mutates one proposal snapshot. Unknown ids are ignored.
    pub fn update_proposal<F>(&self, session_id: &str, proposal_id: &str, update: F)
    where
        F: FnOnce(&mut CommandProposal),
    {
        let Ok(mut conversations) = self.conversations.lock() else {
            return;
        };
        let Some(entry) = conversations.get_mut(session_id) else {
            return;
        };
        if let Some(proposal) = entry
            .proposals
            .iter_mut()
            .find(|proposal| proposal.proposal_id == proposal_id)
        {
            update(proposal);
        }
        entry.updated_at = now_rfc3339_millis();
    }

    /// True when a session has a live run. Diagnostics and tests only.
    #[cfg(test)]
    fn has_active_run(&self, session_id: &str) -> bool {
        self.conversations
            .lock()
            .ok()
            .and_then(|map| map.get(session_id).map(|entry| entry.active.is_some()))
            .unwrap_or(false)
    }
}

/// Run reservation returned by `begin_run`.
pub struct RunStart {
    pub handle: AiRunHandle,
    pub cancel: Arc<CancelFlag>,
    pub context: Vec<ChatMessage>,
}

/// Cooperative cancellation shared between the command layer and the run task.
pub struct CancelFlag {
    cancelled: AtomicBool,
    notify: Notify,
}

impl CancelFlag {
    fn new() -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            notify: Notify::new(),
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        // `notify_one` stores a permit when no waiter is registered yet, so a
        // cancel that lands before the task reaches its select is not lost.
        self.notify.notify_one();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Resolves when `cancel` is called.
    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        self.notify.notified().await;
    }
}

struct ConversationEntry {
    conversation_id: String,
    messages: VecDeque<ChatMessage>,
    tool_calls: VecDeque<ToolCallView>,
    proposals: VecDeque<CommandProposal>,
    updated_at: String,
    active: Option<ActiveRun>,
}

struct ActiveRun {
    run_id: String,
    cancel: Arc<CancelFlag>,
}

impl ConversationEntry {
    fn new() -> Self {
        Self {
            conversation_id: Uuid::new_v4().to_string(),
            messages: VecDeque::new(),
            tool_calls: VecDeque::new(),
            proposals: VecDeque::new(),
            updated_at: now_rfc3339_millis(),
            active: None,
        }
    }

    fn push(&mut self, message: ChatMessage) {
        self.messages.push_back(message);
        while self.messages.len() > MAX_MESSAGES {
            self.messages.pop_front();
        }
    }

    /// Newest messages that fit the context budget, in chronological order.
    fn recent_messages(&self) -> Vec<ChatMessage> {
        let mut selected = Vec::new();
        let mut bytes = 0usize;
        for message in self.messages.iter().rev() {
            if selected.len() >= MAX_CONTEXT_MESSAGES {
                break;
            }
            let size = message.text.len();
            if !selected.is_empty() && bytes + size > MAX_CONTEXT_BYTES {
                break;
            }
            bytes += size;
            selected.push(message.clone());
        }
        selected.reverse();
        selected
    }

    fn view(&self, session_id: &str) -> ConversationView {
        ConversationView {
            conversation_id: self.conversation_id.clone(),
            session_id: session_id.to_string(),
            messages: self.messages.iter().cloned().collect(),
            tool_calls: self.tool_calls.iter().cloned().collect(),
            proposals: self.proposals.iter().cloned().collect(),
            updated_at: self.updated_at.clone(),
        }
    }
}

fn empty_view(session_id: &str) -> ConversationView {
    ConversationView {
        conversation_id: Uuid::new_v4().to_string(),
        session_id: session_id.to_string(),
        messages: Vec::new(),
        tool_calls: Vec::new(),
        proposals: Vec::new(),
        updated_at: now_rfc3339_millis(),
    }
}

/// Session generation check: `(sessionId, hostId) -> still connected`.
///
/// Production reads the live registry; tests inject a stub.
pub type SessionConnectedCheck = Arc<dyn Fn(&str, &str) -> bool + Send + Sync>;

/// Everything the run loop needs to turn a model tool call into an approved,
/// audited SSH execution. `None` in [`RunInput`] keeps the run text-only.
pub struct ToolRuntime {
    pub approvals: Arc<ApprovalService>,
    pub session_connected: SessionConnectedCheck,
    /// Runs one approved command. Production uses a dedicated SSH exec channel.
    pub executor: Arc<dyn CommandExecutor>,
    pub audit: AuditSink,
    pub host_id: String,
}

/// Boxed future returned by [`CommandExecutor::execute`].
pub type ExecFuture<'a> = std::pin::Pin<
    Box<
        dyn std::future::Future<Output = Result<crate::ssh::exec::ExecOutput, CommandError>>
            + Send
            + 'a,
    >,
>;

/// Executes one approved command on the target session.
///
/// A trait instead of a direct call keeps the approval → execution → audit path
/// testable without a network. Production has exactly one implementation.
pub trait CommandExecutor: Send + Sync {
    fn execute<'a>(&'a self, session_id: &'a str, command: &'a str) -> ExecFuture<'a>;
}

/// Production executor: a dedicated `exec` channel on the live SSH transport.
pub struct SshCommandExecutor {
    pub sessions: Arc<Mutex<SessionRegistry>>,
}

impl CommandExecutor for SshCommandExecutor {
    fn execute<'a>(&'a self, session_id: &'a str, command: &'a str) -> ExecFuture<'a> {
        Box::pin(async move { crate::ssh::exec::run(&self.sessions, session_id, command).await })
    }
}

/// Borrowed handles shared by every tool step in one run. Grouping them keeps
/// the approval, execution and event helpers from threading eight arguments.
struct ToolScope<'a> {
    runtime: &'a ToolRuntime,
    service: &'a AiService,
    session_id: &'a str,
    conversation_id: &'a str,
    run_id: &'a str,
}

/// One run's inputs. Built by the command layer after validation.
pub struct RunInput {
    pub service: Arc<AiService>,
    pub session_id: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub handle: AiRunHandle,
    pub cancel: Arc<CancelFlag>,
    pub context: Vec<ChatMessage>,
    pub request: LlmRequest,
    pub channel: Channel<AiEvent>,
    /// `None` disables tools; production always supplies it.
    pub tooling: Option<ToolRuntime>,
}

/// Emits the `AiEvent` sequence for one run. `seq` starts at 1 and is contiguous.
struct RunEmitter {
    channel: Channel<AiEvent>,
    run_id: String,
    seq: u32,
}

impl RunEmitter {
    fn next_seq(&mut self) -> u32 {
        self.seq += 1;
        self.seq
    }

    fn run_started(&mut self, conversation_id: &str) -> bool {
        let seq = self.next_seq();
        self.channel
            .send(AiEvent::RunStarted {
                run_id: self.run_id.clone(),
                seq,
                at: now_rfc3339_millis(),
                conversation_id: conversation_id.to_string(),
            })
            .is_ok()
    }

    fn assistant_delta(&mut self, text: String) -> bool {
        let seq = self.next_seq();
        self.channel
            .send(AiEvent::AssistantDelta {
                run_id: self.run_id.clone(),
                seq,
                at: now_rfc3339_millis(),
                text,
            })
            .is_ok()
    }

    fn assistant_message(&mut self, text: String) -> bool {
        let seq = self.next_seq();
        self.channel
            .send(AiEvent::AssistantMessage {
                run_id: self.run_id.clone(),
                seq,
                at: now_rfc3339_millis(),
                text,
            })
            .is_ok()
    }

    fn tool_started(
        &mut self,
        call_id: &str,
        tool: AgentToolName,
        title: &str,
        argument_preview: String,
    ) -> bool {
        let seq = self.next_seq();
        self.channel
            .send(AiEvent::ToolCallStarted {
                run_id: self.run_id.clone(),
                seq,
                at: now_rfc3339_millis(),
                call_id: call_id.to_string(),
                tool,
                title: title.to_string(),
                argument_preview,
            })
            .is_ok()
    }

    fn tool_finished(
        &mut self,
        call_id: &str,
        status: ToolCallFinishStatus,
        duration_ms: u32,
        result_preview: Option<String>,
        exit_code: Option<i32>,
    ) -> bool {
        let seq = self.next_seq();
        self.channel
            .send(AiEvent::ToolCallFinished {
                run_id: self.run_id.clone(),
                seq,
                at: now_rfc3339_millis(),
                call_id: call_id.to_string(),
                status,
                duration_ms,
                result_preview,
                exit_code,
            })
            .is_ok()
    }

    fn proposal_created(&mut self, proposal: CommandProposal) -> bool {
        let seq = self.next_seq();
        self.channel
            .send(AiEvent::ProposalCreated {
                run_id: self.run_id.clone(),
                seq,
                at: now_rfc3339_millis(),
                proposal,
            })
            .is_ok()
    }

    fn approval_resolved(&mut self, proposal_id: &str, result: ApprovalResult) -> bool {
        let seq = self.next_seq();
        self.channel
            .send(AiEvent::ApprovalResolved {
                run_id: self.run_id.clone(),
                seq,
                at: now_rfc3339_millis(),
                proposal_id: proposal_id.to_string(),
                result,
            })
            .is_ok()
    }

    fn run_finished(&mut self, status: RunFinishStatus, error: Option<CommandError>) -> bool {
        let seq = self.next_seq();
        self.channel
            .send(AiEvent::RunFinished {
                run_id: self.run_id.clone(),
                seq,
                at: now_rfc3339_millis(),
                status,
                error,
            })
            .is_ok()
    }
}

/// Executes one streaming run and emits the `AiEvent` sequence.
///
/// The event contract is enforced here: `runStarted` first, contiguous `seq`,
/// exactly one `runFinished`, nothing after it.
pub async fn run(input: RunInput) {
    let RunInput {
        service,
        session_id,
        host,
        port,
        username,
        handle,
        cancel,
        context,
        mut request,
        channel,
        tooling,
    } = input;
    let run_id = handle.run_id.clone();
    let conversation_id = handle.conversation_id.clone();
    let mut emitter = RunEmitter {
        channel,
        run_id: run_id.clone(),
        seq: 0,
    };

    if !emitter.run_started(&conversation_id) {
        // Nobody is listening: free the slot without pretending a message exists.
        service.finish_run(&session_id, &run_id, None);
        return;
    }

    let tools_enabled = tooling.is_some();
    let prompt = if tools_enabled {
        system_prompt_with_tools(&username, &host, port)
    } else {
        system_prompt(&username, &host, port)
    };
    let mut turns = build_turns(&prompt, &context);
    request.tools = if tools_enabled {
        tool_specs()
    } else {
        Vec::new()
    };

    // Only the last model turn (the one without tool calls) is the assistant
    // message. Text streamed before a tool call is narration for the tool card,
    // not a second answer that should be persisted or re-sent on the next run.
    let mut final_text = String::new();
    let mut total_calls = 0usize;
    let mut rounds_done = 0usize;
    let mut final_status = RunFinishStatus::Failed;
    let mut final_error = Some(CommandError::new(
        ErrorCode::Internal,
        "AI 运行未产生结果。",
    ));
    let mut assistant_text: Option<String> = None;

    'rounds: for _ in 0..MAX_TOOL_ROUNDS {
        if cancel.is_cancelled() {
            final_status = RunFinishStatus::Cancelled;
            final_error = None;
            break;
        }
        request.messages = turns.clone();

        let mut raw = String::new();
        let mut pending = String::new();
        let mut last_flush = Instant::now();
        let mut over_limit = false;
        let outcome = {
            let mut sink = |delta: &str| -> bool {
                raw.push_str(delta);
                pending.push_str(delta);
                if raw.len() > MAX_RESPONSE_BYTES {
                    over_limit = true;
                    return false;
                }
                if pending.len() < DELTA_FLUSH_BYTES && last_flush.elapsed() < DELTA_FLUSH_INTERVAL
                {
                    return true;
                }
                let text = crate::audit::redact::redact_command(&std::mem::take(&mut pending));
                last_flush = Instant::now();
                emitter.assistant_delta(text)
            };
            tokio::select! {
                result = provider::stream(&request, &mut sink) => result,
                _ = cancel.cancelled() => Err(ProviderError::Cancelled),
            }
        };

        // Flush whatever the coalescing window still held, unless the run is
        // ending abnormally (cancelled or over the response cap).
        if outcome.is_ok() && !pending.is_empty() && !over_limit {
            let text = crate::audit::redact::redact_command(&pending);
            if !emitter.assistant_delta(text) {
                final_status = RunFinishStatus::Cancelled;
                final_error = None;
                break;
            }
        }

        if over_limit {
            final_status = RunFinishStatus::Failed;
            final_error = Some(CommandError::new(
                ErrorCode::ProviderUnavailable,
                "模型回复超出长度上限，已停止读取。",
            ));
            break;
        }

        let completion = match outcome {
            Ok(completion) => completion,
            Err(ProviderError::Cancelled) => {
                final_status = RunFinishStatus::Cancelled;
                final_error = None;
                break;
            }
            Err(error) => {
                final_status = RunFinishStatus::Failed;
                final_error = Some(provider_error(error));
                break;
            }
        };
        if completion.tool_calls.is_empty() {
            final_text = completion.text;
            final_status = RunFinishStatus::Completed;
            final_error = None;
            break;
        }

        let Some(runtime) = tooling.as_ref() else {
            final_status = RunFinishStatus::Failed;
            final_error = Some(CommandError::new(
                ErrorCode::Internal,
                "模型请求了未启用的工具。",
            ));
            break;
        };

        turns.push(ChatTurn::assistant(
            completion.text.clone(),
            completion.tool_calls.clone(),
        ));

        let scope = ToolScope {
            runtime,
            service: service.as_ref(),
            session_id: &session_id,
            conversation_id: &conversation_id,
            run_id: &run_id,
        };
        for call in completion.tool_calls {
            total_calls += 1;
            if total_calls > MAX_TOOL_CALLS_PER_RUN {
                final_status = RunFinishStatus::Failed;
                final_error = Some(CommandError::new(
                    ErrorCode::Internal,
                    "工具调用次数超出单次运行上限。",
                ));
                break 'rounds;
            }
            if cancel.is_cancelled() {
                final_status = RunFinishStatus::Cancelled;
                final_error = None;
                break 'rounds;
            }
            match handle_tool_call(&scope, &mut emitter, &cancel, call.clone()).await {
                ToolOutcome::Continue(content) => {
                    turns.push(ChatTurn::tool(call.id, call.name, content));
                }
                ToolOutcome::Cancelled => {
                    final_status = RunFinishStatus::Cancelled;
                    final_error = None;
                    break 'rounds;
                }
                ToolOutcome::Fatal(error) => {
                    final_status = RunFinishStatus::Failed;
                    final_error = Some(error);
                    break 'rounds;
                }
            }
        }
        rounds_done += 1;
    }

    if rounds_done == MAX_TOOL_ROUNDS {
        // Every round asked for more tools. The model never produced a final
        // answer, so this is a bounded failure, not a silent completion.
        final_status = RunFinishStatus::Failed;
        final_error = Some(CommandError::new(
            ErrorCode::Internal,
            "工具调用轮次达到上限，已停止。",
        ));
    }

    if final_status == RunFinishStatus::Completed {
        if !final_text.trim().is_empty() {
            let text = crate::audit::redact::redact_command(&final_text);
            if emitter.assistant_message(text.clone()) {
                assistant_text = Some(text);
            } else {
                final_status = RunFinishStatus::Cancelled;
            }
        }
    } else if final_status == RunFinishStatus::Cancelled {
        if let Some(runtime) = tooling.as_ref() {
            for result in runtime.approvals.cancel_run(&run_id) {
                service.update_proposal(&session_id, &result.proposal_id, |stored| {
                    stored.status = ProposalStatus::Cancelled;
                });
                let proposal_id = result.proposal_id.clone();
                let _ = emitter.approval_resolved(&proposal_id, result);
            }
        }
    }

    service.finish_run(&session_id, &run_id, assistant_text.as_deref());
    let _ = emitter.run_finished(final_status, final_error);
}

/// Maps a provider failure to the contract error model.
pub fn provider_error(error: ProviderError) -> CommandError {
    match error {
        ProviderError::Auth => CommandError::new(
            ErrorCode::ProviderAuthFailed,
            "模型服务拒绝了认证，请重新检查 API Key。",
        ),
        ProviderError::RateLimited(retry_after_ms) => {
            let error = CommandError::new(
                ErrorCode::ProviderRateLimited,
                "模型服务正在限流，请稍后手动重试。",
            );
            match retry_after_ms {
                Some(delay) => error.with_retry_after_ms(delay),
                None => error,
            }
        }
        ProviderError::ContextTooLarge => CommandError::new(
            ErrorCode::ContextTooLarge,
            "对话上下文超过模型限制，请缩短提问或更换模型。",
        ),
        ProviderError::Refused => CommandError::new(
            ErrorCode::ModelRefused,
            "模型拒绝了这次请求，请调整问题后重试。",
        ),
        ProviderError::Unavailable => CommandError::new(
            ErrorCode::ProviderUnavailable,
            "无法完成模型请求，请检查模型地址与网络。",
        ),
        ProviderError::Cancelled => CommandError::new(ErrorCode::RunCancelled, "AI 运行已取消。"),
    }
}

enum ToolOutcome {
    /// Feed this text back to the model as the tool result.
    Continue(String),
    /// The run was cancelled while waiting or sending.
    Cancelled,
    /// A trust-critical failure: stop the run instead of letting the model retry.
    Fatal(CommandError),
}

struct PreparedTool {
    tool: AgentToolName,
    command: String,
    purpose: String,
    argument: String,
    title: &'static str,
}

async fn handle_tool_call(
    scope: &ToolScope<'_>,
    emitter: &mut RunEmitter,
    cancel: &CancelFlag,
    call: ToolCall,
) -> ToolOutcome {
    let ToolScope {
        runtime,
        service,
        session_id,
        conversation_id,
        run_id,
    } = *scope;
    let started = Instant::now();
    let prepared = match prepare_tool_call(&call) {
        Ok(prepared) => prepared,
        Err(message) => {
            // Unknown or malformed calls never reach the approval layer.
            return ToolOutcome::Continue(format!("工具调用未执行：{message}"));
        }
    };
    let argument_preview = crate::audit::redact::redact_command(&prepared.command);
    service.record_tool_call(
        session_id,
        ToolCallView {
            call_id: call.id.clone(),
            tool: prepared.tool,
            title: prepared.title.to_string(),
            status: ToolCallStatus::Running,
            argument_preview: argument_preview.clone(),
            result_preview: None,
            exit_code: None,
            duration_ms: None,
            at: now_rfc3339_millis(),
        },
    );
    if !emitter.tool_started(&call.id, prepared.tool, prepared.title, argument_preview) {
        finish_tool(
            emitter,
            scope,
            &call.id,
            ToolCallStatus::Cancelled,
            started,
            "事件通道已关闭，未执行。",
            None,
        );
        return ToolOutcome::Cancelled;
    }

    let draft = ProposalDraft {
        run_id: run_id.to_string(),
        conversation_id: conversation_id.to_string(),
        session_id: session_id.to_string(),
        host_id: runtime.host_id.clone(),
        tool: prepared.tool,
        command: prepared.command.clone(),
        purpose: prepared.purpose.clone(),
        argument: prepared.argument.clone(),
    };
    let (proposal, gate) = match runtime.approvals.create(draft) {
        Ok(created) => created,
        Err(error) => {
            finish_tool(
                emitter,
                scope,
                &call.id,
                ToolCallStatus::Error,
                started,
                "提议未创建，未执行。",
                None,
            );
            return ToolOutcome::Continue(format!("工具调用未执行：{}", error.message));
        }
    };
    service.record_proposal(session_id, proposal.clone());

    // The proposal row is fail-closed: without it, the user must not see a
    // proposal and the model must not think a command was proposed.
    if let Err(error) = runtime.audit.required(proposal_entry(&proposal)) {
        runtime.approvals.mark_blocked(&proposal.proposal_id);
        service.update_proposal(session_id, &proposal.proposal_id, |stored| {
            stored.status = ProposalStatus::Blocked;
        });
        finish_tool(
            emitter,
            scope,
            &call.id,
            ToolCallStatus::Error,
            started,
            "审计不可用，提议未提交。",
            None,
        );
        return ToolOutcome::Fatal(error);
    }

    if !emitter.proposal_created(proposal.clone()) {
        finish_tool(
            emitter,
            scope,
            &call.id,
            ToolCallStatus::Cancelled,
            started,
            "事件通道已关闭，未执行。",
            None,
        );
        return ToolOutcome::Cancelled;
    }

    let result = match gate {
        Gate::AutoApproved(result) => {
            // A scope hit is an approval too: it must have an approval row.
            if runtime.approvals.claim_audit(&proposal.proposal_id) {
                if let Err(error) = runtime.audit.required(approval_entry(&proposal, &result)) {
                    runtime.approvals.mark_blocked(&proposal.proposal_id);
                    service.update_proposal(session_id, &proposal.proposal_id, |stored| {
                        stored.status = ProposalStatus::Blocked;
                    });
                    finish_tool(
                        emitter,
                        scope,
                        &call.id,
                        ToolCallStatus::Error,
                        started,
                        "审计不可用，已阻止执行。",
                        None,
                    );
                    return ToolOutcome::Fatal(error);
                }
            }
            result
        }
        Gate::Pending(receiver) => {
            match wait_for_decision(scope, emitter, cancel, &proposal, receiver).await {
                Some(result) => result,
                None => {
                    finish_tool(
                        emitter,
                        scope,
                        &call.id,
                        ToolCallStatus::Cancelled,
                        started,
                        "AI 运行已取消，命令未执行。",
                        None,
                    );
                    return ToolOutcome::Cancelled;
                }
            }
        }
    };

    if result.status != ApprovalResultStatus::Approved {
        let (status, preview) = match result.status {
            ApprovalResultStatus::Denied => (ToolCallStatus::Denied, "提议已拒绝，未执行。"),
            ApprovalResultStatus::Expired => (ToolCallStatus::Denied, "提议已过期，未执行。"),
            ApprovalResultStatus::Approved => unreachable!("approved handled above"),
        };
        service.update_proposal(session_id, &proposal.proposal_id, |stored| {
            stored.status = match result.status {
                ApprovalResultStatus::Denied => ProposalStatus::Denied,
                ApprovalResultStatus::Expired => ProposalStatus::Expired,
                ApprovalResultStatus::Approved => ProposalStatus::Approved,
            };
        });
        finish_tool(emitter, scope, &call.id, status, started, preview, None);
        return ToolOutcome::Continue(format!("未执行：{preview}"));
    }

    // The conversation view keeps an approval snapshot for reloads. Execution
    // still goes through `recheck_execution`; this copy is display only.
    service.update_proposal(session_id, &proposal.proposal_id, |stored| {
        stored.status = ProposalStatus::Approved;
        stored.approval = Some(crate::types::approval::ProposalApproval {
            mode: match result.decision {
                Some(crate::types::approval::ApprovalDecisionKind::AllowConversationScope) => {
                    crate::types::approval::ApprovalMode::ConversationScope
                }
                _ => crate::types::approval::ApprovalMode::Once,
            },
            confirmed_by: result
                .confirmed_by
                .unwrap_or(crate::types::approval::ConfirmationSource::NativeDialog),
            decided_at: result.decided_at.clone(),
        });
    });

    if cancel.is_cancelled() {
        service.update_proposal(session_id, &proposal.proposal_id, |stored| {
            stored.status = ProposalStatus::Cancelled;
        });
        finish_tool(
            emitter,
            scope,
            &call.id,
            ToolCallStatus::Cancelled,
            started,
            "AI 运行已取消，命令未执行。",
            None,
        );
        return ToolOutcome::Cancelled;
    }

    // Execution re-check: the approval service re-evaluates policy, command
    // hash, status and the 120 second window. The session check below is the
    // generation check (a reconnect produces a new session id).
    if let Err(error) = runtime.approvals.recheck_execution(&proposal.proposal_id) {
        runtime.approvals.mark_blocked(&proposal.proposal_id);
        service.update_proposal(session_id, &proposal.proposal_id, |stored| {
            stored.status = ProposalStatus::Blocked;
        });
        finish_tool(
            emitter,
            scope,
            &call.id,
            ToolCallStatus::Error,
            started,
            "执行前复算失败，已阻止执行。",
            None,
        );
        return ToolOutcome::Fatal(error);
    }

    let session_ok = (runtime.session_connected)(session_id, &runtime.host_id);
    if !session_ok {
        runtime.approvals.mark_blocked(&proposal.proposal_id);
        service.update_proposal(session_id, &proposal.proposal_id, |stored| {
            stored.status = ProposalStatus::Blocked;
        });
        finish_tool(
            emitter,
            scope,
            &call.id,
            ToolCallStatus::Error,
            started,
            "SSH 会话已断开，命令未执行。",
            None,
        );
        return ToolOutcome::Continue("未执行：SSH 会话已断开。".to_string());
    }

    let started_at = now_rfc3339_millis();
    // Fail closed: no `started` row means no process is spawned.
    if let Err(error) = runtime.audit.required(execution_entry(
        &proposal,
        &result,
        AuditOutcome::Started,
        None,
        None,
    )) {
        runtime.approvals.mark_blocked(&proposal.proposal_id);
        service.update_proposal(session_id, &proposal.proposal_id, |stored| {
            stored.status = ProposalStatus::Blocked;
        });
        finish_tool(
            emitter,
            scope,
            &call.id,
            ToolCallStatus::Error,
            started,
            "审计不可用，已阻止执行。",
            None,
        );
        return ToolOutcome::Fatal(error);
    }

    service.update_proposal(session_id, &proposal.proposal_id, |stored| {
        stored.status = ProposalStatus::Executing;
        stored.execution = Some(ProposalExecution {
            started_at: started_at.clone(),
            finished_at: None,
            duration_ms: None,
            exit_code: None,
            outcome: ExecutionOutcome::Running,
            result_preview: None,
        });
    });

    match runtime
        .executor
        .execute(session_id, &proposal.command)
        .await
    {
        Ok(output) => {
            let success = output.exit_code == Some(0);
            let content = tool_result_content(&output);
            let preview = truncate_text(&content, MAX_PREVIEW_BYTES);
            runtime.audit.best_effort(execution_entry(
                &proposal,
                &result,
                AuditOutcome::Executed,
                output.exit_code,
                Some(output.duration_ms),
            ));
            service.update_proposal(session_id, &proposal.proposal_id, |stored| {
                stored.status = if success {
                    ProposalStatus::Succeeded
                } else {
                    ProposalStatus::Failed
                };
                stored.execution = Some(ProposalExecution {
                    started_at: started_at.clone(),
                    finished_at: Some(now_rfc3339_millis()),
                    duration_ms: Some(output.duration_ms),
                    exit_code: output.exit_code,
                    outcome: if success {
                        ExecutionOutcome::Succeeded
                    } else {
                        ExecutionOutcome::Failed
                    },
                    result_preview: Some(preview.clone()),
                });
            });
            finish_tool(
                emitter,
                scope,
                &call.id,
                if success {
                    ToolCallStatus::Ok
                } else {
                    ToolCallStatus::Error
                },
                started,
                &preview,
                output.exit_code,
            );
            ToolOutcome::Continue(content)
        }
        Err(error) => {
            let duration = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
            runtime.audit.best_effort(execution_entry(
                &proposal,
                &result,
                AuditOutcome::Failed,
                None,
                Some(duration),
            ));
            service.update_proposal(session_id, &proposal.proposal_id, |stored| {
                stored.status = ProposalStatus::Failed;
                stored.execution = Some(ProposalExecution {
                    started_at: started_at.clone(),
                    finished_at: Some(now_rfc3339_millis()),
                    duration_ms: Some(duration),
                    exit_code: None,
                    outcome: ExecutionOutcome::Failed,
                    result_preview: Some(error.message.clone()),
                });
            });
            finish_tool(
                emitter,
                scope,
                &call.id,
                ToolCallStatus::Error,
                started,
                &error.message,
                None,
            );
            ToolOutcome::Continue(format!("命令执行失败：{}", error.message))
        }
    }
}

async fn wait_for_decision(
    scope: &ToolScope<'_>,
    emitter: &mut RunEmitter,
    cancel: &CancelFlag,
    proposal: &CommandProposal,
    receiver: tokio::sync::oneshot::Receiver<ApprovalResult>,
) -> Option<ApprovalResult> {
    let ToolScope {
        runtime,
        service,
        session_id,
        run_id,
        ..
    } = *scope;
    let result = tokio::select! {
        result = receiver => match result {
            Ok(result) => result,
            // The proposal was dropped (session closed or reconnect). Treat it as
            // cancelled; the session check would reject execution anyway.
            Err(_) => return None,
        },
        _ = cancel.cancelled() => {
            for result in runtime.approvals.cancel_run(run_id) {
                service.update_proposal(session_id, &result.proposal_id, |stored| {
                    stored.status = ProposalStatus::Cancelled;
                });
                if runtime.approvals.claim_audit(&result.proposal_id) {
                    runtime.audit.best_effort(approval_entry(proposal, &result));
                }
                let proposal_id = result.proposal_id.clone();
                let _ = emitter.approval_resolved(&proposal_id, result);
            }
            return None;
        }
        _ = tokio::time::sleep(APPROVAL_TTL + Duration::from_secs(1)) => {
            match runtime.approvals.expire(&proposal.proposal_id) {
                Some(result) => result,
                // A decision landed at the deadline; the receiver will deliver it
                // on the next turn, but this run must not block forever.
                None => return None,
            }
        }
    };

    let _ = emitter.approval_resolved(&result.proposal_id, result.clone());
    // Human decisions are audited by `approval_decide`; expiry is audited here.
    if runtime.approvals.claim_audit(&proposal.proposal_id) {
        runtime.audit.best_effort(approval_entry(proposal, &result));
    }
    Some(result)
}

fn finish_tool(
    emitter: &mut RunEmitter,
    scope: &ToolScope<'_>,
    call_id: &str,
    status: ToolCallStatus,
    started: Instant,
    preview: &str,
    exit_code: Option<i32>,
) {
    let ToolScope {
        service,
        session_id,
        ..
    } = *scope;
    let duration = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
    let preview = truncate_text(preview, MAX_PREVIEW_BYTES);
    service.update_tool_call(session_id, call_id, |view| {
        view.status = status;
        view.result_preview = Some(preview.clone());
        view.exit_code = exit_code;
        view.duration_ms = Some(duration);
    });
    let finish_status = match status {
        ToolCallStatus::Ok => ToolCallFinishStatus::Ok,
        ToolCallStatus::Denied => ToolCallFinishStatus::Denied,
        ToolCallStatus::Cancelled => ToolCallFinishStatus::Cancelled,
        ToolCallStatus::Error | ToolCallStatus::Running => ToolCallFinishStatus::Error,
    };
    let _ = emitter.tool_finished(call_id, finish_status, duration, Some(preview), exit_code);
}

fn proposal_entry<'a>(proposal: &'a CommandProposal) -> NewEntry<'a> {
    NewEntry {
        kind: AuditKind::Proposal,
        actor: AuditActor::Agent,
        session_id: Some(&proposal.session_id),
        host_id: Some(&proposal.host_id),
        conversation_id: Some(&proposal.conversation_id),
        proposal_id: Some(&proposal.proposal_id),
        command: Some(&proposal.command),
        risk_level: Some(proposal.risk.level),
        capabilities: proposal.risk.capabilities.clone(),
        decision: None,
        effective_scope: None,
        confirmed_by: None,
        exit_code: None,
        duration_ms: None,
        outcome: AuditOutcome::Proposed,
    }
}

fn approval_entry<'a>(proposal: &'a CommandProposal, result: &'a ApprovalResult) -> NewEntry<'a> {
    NewEntry {
        kind: AuditKind::Approval,
        actor: AuditActor::Human,
        session_id: Some(&proposal.session_id),
        host_id: Some(&proposal.host_id),
        conversation_id: Some(&proposal.conversation_id),
        proposal_id: Some(&proposal.proposal_id),
        command: Some(&proposal.command),
        risk_level: Some(proposal.risk.level),
        capabilities: proposal.risk.capabilities.clone(),
        decision: result.decision,
        effective_scope: Some(result.effective_scope),
        confirmed_by: result.confirmed_by,
        exit_code: None,
        duration_ms: None,
        outcome: match result.status {
            ApprovalResultStatus::Approved => AuditOutcome::Approved,
            ApprovalResultStatus::Denied => AuditOutcome::Denied,
            ApprovalResultStatus::Expired => AuditOutcome::Expired,
        },
    }
}

fn execution_entry<'a>(
    proposal: &'a CommandProposal,
    result: &'a ApprovalResult,
    outcome: AuditOutcome,
    exit_code: Option<i32>,
    duration_ms: Option<u32>,
) -> NewEntry<'a> {
    NewEntry {
        kind: AuditKind::Execution,
        actor: AuditActor::Agent,
        session_id: Some(&proposal.session_id),
        host_id: Some(&proposal.host_id),
        conversation_id: Some(&proposal.conversation_id),
        proposal_id: Some(&proposal.proposal_id),
        command: Some(&proposal.command),
        risk_level: Some(proposal.risk.level),
        capabilities: proposal.risk.capabilities.clone(),
        decision: result.decision,
        effective_scope: Some(result.effective_scope),
        confirmed_by: result.confirmed_by,
        exit_code,
        duration_ms,
        outcome,
    }
}

/// Fixed system prompt for text-only runs (no tooling).
fn system_prompt(username: &str, host: &str, port: u16) -> String {
    format!(
        "你是 Signet 的 SSH 诊断助手，正在辅助一次真实的 SSH 会话。\n\
         当前运行没有启用工具：你不能执行命令，也不能读取终端输出。\n\
         不要声称已经执行、验证或观察了任何命令结果。需要用户操作时，给出命令并说明目的与风险，由用户自行决定是否执行。\n\
         目标主机：{username}@{host}:{port}\n\
         用简洁的中文回答，直接说明判断依据与下一步。"
    )
}

/// Fixed system prompt for runs where the model may propose tool calls.
fn system_prompt_with_tools(username: &str, host: &str, port: u16) -> String {
    format!(
        "你是 Signet 的 SSH 诊断助手，正在辅助一次真实的 SSH 会话。\n\
         你可以调用工具提出诊断请求，但工具只是提议：exec_command 必须由用户在系统确认框中批准后才能执行，\
         只读工具同样要经过后端审批。你不能绕过审批，也不能声称命令已经执行，除非工具结果返回了真实输出。\n\
         工具结果可能被截断，不要把截断内容当成完整事实。命令要尽量小、可逆、只读优先；执行前说明目的。\n\
         不要请求读取私钥、密码、环境变量中的秘密或与诊断无关的个人数据。\n\
         目标主机：{username}@{host}:{port}\n\
         用简洁的中文回答，直接说明判断依据与下一步。"
    )
}

fn build_turns(prompt: &str, context: &[ChatMessage]) -> Vec<ChatTurn> {
    let mut turns = Vec::with_capacity(context.len() + 1);
    turns.push(ChatTurn::system(prompt));
    for message in context {
        match message.role {
            ChatRole::User => turns.push(ChatTurn::user(message.text.clone())),
            ChatRole::Assistant => {
                turns.push(ChatTurn::assistant(message.text.clone(), Vec::new()))
            }
            // Tool messages are not persisted across runs; sending one without a
            // matching tool call would be rejected by the provider.
            ChatRole::Tool => continue,
        }
    }
    turns
}

fn tool_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: TOOL_EXEC_COMMAND,
            description: "在远端主机执行一条 shell 命令。必须说明目的；用户会看到命令并在系统确认框中决定是否批准。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "要执行的完整 shell 命令" },
                    "purpose": { "type": "string", "description": "这条命令要验证或修复什么，给用户看" }
                },
                "required": ["command", "purpose"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: TOOL_READ_FILE,
            description: "读取远端主机上的一个文件。只读工具同样需要后端审批。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "绝对路径或相对当前目录的路径" },
                    "purpose": { "type": "string", "description": "为什么需要读取这个文件" }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: TOOL_LIST_DIR,
            description: "列出远端主机上的一个目录。只读工具同样需要后端审批。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "目录路径" },
                    "purpose": { "type": "string", "description": "为什么需要查看这个目录" }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: TOOL_GET_SYSTEM_INFO,
            description: "读取远端主机的基础系统信息（内核、用户、运行时间、磁盘占用）。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "purpose": { "type": "string", "description": "为什么需要这些信息" }
                },
                "additionalProperties": false
            }),
        },
    ]
}

fn prepare_tool_call(call: &ToolCall) -> Result<PreparedTool, String> {
    let value: Value =
        serde_json::from_str(&call.arguments).map_err(|_| "工具参数不是合法 JSON。".to_string())?;
    let object = value
        .as_object()
        .ok_or_else(|| "工具参数必须是 JSON 对象。".to_string())?;

    match call.name.as_str() {
        TOOL_EXEC_COMMAND => {
            let command = required_string(object, "command", 8 * 1024)?;
            let purpose = required_string(object, "purpose", 512)?;
            Ok(PreparedTool {
                tool: AgentToolName::ExecCommand,
                command,
                purpose,
                argument: String::new(),
                title: "执行命令",
            })
        }
        TOOL_READ_FILE => {
            let path = path_argument(object, "path")?;
            let purpose = optional_purpose(object, "读取远端文件")?;
            Ok(PreparedTool {
                tool: AgentToolName::ReadFile,
                command: format!("cat -- {}", shell_quote(&path)),
                purpose,
                argument: path,
                title: "读取文件",
            })
        }
        TOOL_LIST_DIR => {
            let path = path_argument(object, "path")?;
            let purpose = optional_purpose(object, "列出远端目录")?;
            Ok(PreparedTool {
                tool: AgentToolName::ListDir,
                command: format!("ls -la -- {}", shell_quote(&path)),
                purpose,
                argument: path,
                title: "列出目录",
            })
        }
        TOOL_GET_SYSTEM_INFO => {
            let purpose = optional_purpose(object, "读取系统信息")?;
            Ok(PreparedTool {
                tool: AgentToolName::GetSystemInfo,
                command: "uname -a; id; uptime; df -h".to_string(),
                purpose,
                argument: "system-info".to_string(),
                title: "读取系统信息",
            })
        }
        _ => Err("模型请求了未知工具。".to_string()),
    }
}

fn required_string(object: &Map<String, Value>, field: &str, max: usize) -> Result<String, String> {
    let value = object
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("缺少 {field} 参数。"))?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{field} 不能为空。"));
    }
    if trimmed.len() > max {
        return Err(format!("{field} 过长。"));
    }
    if trimmed.contains('\0') {
        return Err(format!("{field} 包含非法字符。"));
    }
    Ok(trimmed.to_string())
}

fn path_argument(object: &Map<String, Value>, field: &str) -> Result<String, String> {
    let path = required_string(object, field, 4 * 1024)?;
    if path.chars().any(char::is_control) {
        return Err("路径包含控制字符。".to_string());
    }
    Ok(path)
}

fn optional_purpose(object: &Map<String, Value>, fallback: &str) -> Result<String, String> {
    match object.get("purpose").and_then(Value::as_str) {
        Some(value) => {
            let trimmed = value.trim();
            if trimmed.len() > 512 {
                return Err("purpose 过长。".to_string());
            }
            if trimmed.is_empty() {
                Ok(fallback.to_string())
            } else {
                Ok(trimmed.to_string())
            }
        }
        None => Ok(fallback.to_string()),
    }
}

/// POSIX single-quote quoting. The path is already free of control characters;
/// an embedded single quote becomes `'\''`, which the shell concatenates back
/// into the literal path.
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn tool_result_content(output: &crate::ssh::exec::ExecOutput) -> String {
    let mut content = format!(
        "exitCode: {}\n",
        output
            .exit_code
            .map(|code| code.to_string())
            .unwrap_or_else(|| "unknown".to_string())
    );
    if !output.stdout.is_empty() {
        content.push_str("stdout:\n");
        content.push_str(&crate::audit::redact::redact_command(&output.stdout));
    }
    if !output.stderr.is_empty() {
        content.push_str("\nstderr:\n");
        content.push_str(&crate::audit::redact::redact_command(&output.stderr));
    }
    if output.truncated {
        content.push_str("\n[输出已截断]");
    }
    truncate_text(&content, MAX_TOOL_RESULT_BYTES)
}

fn truncate_text(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut truncated = text[..end].to_string();
    truncated.push_str("\n[已截断]");
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::ipc::{Channel, InvokeResponseBody};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Minimal Ollama-shaped server that streams canned NDJSON frames.
    async fn serve_ollama(
        frames: Vec<String>,
        delay_ms: u64,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let read = socket.read(&mut chunk).await.unwrap_or(0);
                if read == 0 {
                    return;
                }
                buffer.extend_from_slice(&chunk[..read]);
                let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") else {
                    continue;
                };
                let headers = String::from_utf8_lossy(&buffer[..end]).to_ascii_lowercase();
                let length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if buffer.len() >= end + 4 + length {
                    break;
                }
            }
            let head = "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n";
            if socket.write_all(head.as_bytes()).await.is_err() {
                return;
            }
            for frame in frames {
                if socket
                    .write_all(format!("{frame}\n").as_bytes())
                    .await
                    .is_err()
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
            let _ = socket.shutdown().await;
        });
        (format!("http://{address}"), handle)
    }

    fn frame(content: &str) -> String {
        serde_json::json!({ "message": { "role": "assistant", "content": content }, "done": false })
            .to_string()
    }

    /// Serves one Ollama-shaped response per accepted connection, in order.
    async fn serve_ollama_turns(
        turns: Vec<Vec<String>>,
        delay_ms: u64,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let (base, handle) = serve_ollama_turns_recording(turns, delay_ms).await;
        // Callers that do not care which model each turn asked for still need the
        // server task to finish; the recorded names are simply dropped.
        let handle = tokio::spawn(async move {
            let _ = handle.await;
        });
        (base, handle)
    }

    /// Same as [`serve_ollama_turns`], but records the `model` field of every
    /// request body so a test can assert which model each turn used.
    async fn serve_ollama_turns_recording(
        turns: Vec<Vec<String>>,
        delay_ms: u64,
    ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let handle = tokio::spawn(async move {
            let mut models = Vec::new();
            for frames in turns {
                let (mut socket, _) = listener.accept().await.expect("accept");
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let read = socket.read(&mut chunk).await.unwrap_or(0);
                    if read == 0 {
                        break;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                    let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n")
                    else {
                        continue;
                    };
                    let headers = String::from_utf8_lossy(&buffer[..end]).to_ascii_lowercase();
                    let length = headers
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length:"))
                        .and_then(|value| value.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if buffer.len() >= end + 4 + length {
                        // Record the model this turn asked for.
                        if let Ok(body) = serde_json::from_slice::<serde_json::Value>(
                            &buffer[end + 4..end + 4 + length],
                        ) {
                            if let Some(model) = body.get("model").and_then(|value| value.as_str())
                            {
                                models.push(model.to_string());
                            }
                        }
                        break;
                    }
                }
                let head = "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n";
                if socket.write_all(head.as_bytes()).await.is_err() {
                    return models;
                }
                for frame in frames {
                    if socket
                        .write_all(format!("{frame}\n").as_bytes())
                        .await
                        .is_err()
                    {
                        return models;
                    }
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                }
                let _ = socket.shutdown().await;
            }
            models
        });
        (format!("http://{address}"), handle)
    }

    fn recording_channel(events: Arc<Mutex<Vec<AiEvent>>>) -> Channel<AiEvent> {
        Channel::new(move |body: InvokeResponseBody| {
            let event: AiEvent = match body {
                InvokeResponseBody::Json(text) => serde_json::from_str(&text).expect("event json"),
                InvokeResponseBody::Raw(_) => panic!("AI events must be JSON"),
            };
            events.lock().expect("events").push(event);
            Ok(())
        })
    }

    fn input(
        service: Arc<AiService>,
        session_id: &str,
        started: RunStart,
        base_url: &str,
        channel: Channel<AiEvent>,
    ) -> RunInput {
        RunInput {
            service,
            session_id: session_id.to_string(),
            host: "example.test".to_string(),
            port: 22,
            username: "tester".to_string(),
            handle: started.handle,
            cancel: started.cancel,
            context: started.context,
            request: provider::LlmRequest {
                provider: crate::types::settings::LlmProviderKind::Ollama,
                base_url: base_url.to_string(),
                model: "demo".to_string(),
                api_key: None,
                messages: Vec::new(),
                tools: Vec::new(),
            },
            channel,
            tooling: None,
        }
    }

    fn assert_contiguous(events: &[AiEvent]) {
        for (index, event) in events.iter().enumerate() {
            let seq = match event {
                AiEvent::RunStarted { seq, .. }
                | AiEvent::AssistantDelta { seq, .. }
                | AiEvent::AssistantMessage { seq, .. }
                | AiEvent::ToolCallStarted { seq, .. }
                | AiEvent::ToolCallFinished { seq, .. }
                | AiEvent::ProposalCreated { seq, .. }
                | AiEvent::ApprovalResolved { seq, .. }
                | AiEvent::RunFinished { seq, .. } => *seq,
            };
            assert_eq!(seq as usize, index + 1, "seq must be contiguous from 1");
        }
    }

    /// Records every executed command instead of touching a network.
    struct ScriptedExecutor {
        calls: Arc<Mutex<Vec<String>>>,
        result: Result<crate::ssh::exec::ExecOutput, CommandError>,
    }

    impl ScriptedExecutor {
        fn ok() -> (Arc<Self>, Arc<Mutex<Vec<String>>>) {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let executor = Arc::new(Self {
                calls: Arc::clone(&calls),
                result: Ok(crate::ssh::exec::ExecOutput {
                    stdout: "ok\n".to_string(),
                    stderr: String::new(),
                    exit_code: Some(0),
                    truncated: false,
                    duration_ms: 1,
                }),
            });
            (executor, calls)
        }
    }

    impl CommandExecutor for ScriptedExecutor {
        fn execute<'a>(&'a self, _session_id: &'a str, command: &'a str) -> ExecFuture<'a> {
            let calls = Arc::clone(&self.calls);
            let command = command.to_string();
            let result = self.result.clone();
            Box::pin(async move {
                calls.lock().expect("calls").push(command);
                result
            })
        }
    }

    /// Native confirmation stub that approves once. Never used by the app.
    struct AllowOnceConfirmer;

    impl crate::approval::native::NativeConfirmer for AllowOnceConfirmer {
        fn confirm(
            &self,
            _request: &crate::approval::native::NativeRequest,
        ) -> Result<crate::approval::native::NativeChoice, crate::approval::native::NativeError>
        {
            Ok(crate::approval::native::NativeChoice::AllowOnce)
        }
    }

    /// Native confirmation stub that must never be shown.
    struct NoDialogConfirmer;

    impl crate::approval::native::NativeConfirmer for NoDialogConfirmer {
        fn confirm(
            &self,
            _request: &crate::approval::native::NativeRequest,
        ) -> Result<crate::approval::native::NativeChoice, crate::approval::native::NativeError>
        {
            panic!("the native dialog must not be opened in this test");
        }
    }

    async fn wait_for_proposal(events: &Arc<Mutex<Vec<AiEvent>>>) -> String {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let found = events
                .lock()
                .expect("events")
                .iter()
                .find_map(|event| match event {
                    AiEvent::ProposalCreated { proposal, .. } => Some(proposal.proposal_id.clone()),
                    _ => None,
                });
            if let Some(id) = found {
                return id;
            }
            assert!(Instant::now() < deadline, "no proposal was created");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn audit_fixture(
        keys_available: bool,
    ) -> (
        AuditSink,
        Arc<Mutex<rusqlite::Connection>>,
        std::path::PathBuf,
    ) {
        let database = Arc::new(Mutex::new(
            crate::storage::open_database(std::path::Path::new(":memory:")).expect("db"),
        ));
        let directory = std::env::temp_dir().join(format!("signet-ai-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("audit dir");
        let audit = AuditSink {
            database: Arc::clone(&database),
            keys: keys_available
                .then(|| Arc::new(crate::audit::AuditKeys::derive(&[7u8; 32]).expect("keys"))),
            directory: directory.clone(),
            app: None,
        };
        (audit, database, directory)
    }

    fn tool_call_frames() -> Vec<Vec<String>> {
        let tool_call = serde_json::json!({
            "message": {
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "function": {
                        "name": "exec_command",
                        "arguments": { "command": "uptime", "purpose": "检查负载" }
                    }
                }]
            },
            "done": false
        })
        .to_string();
        let tool_done = serde_json::json!({
            "message": { "role": "assistant", "content": "" },
            "done": true
        })
        .to_string();
        vec![vec![tool_call, tool_done], vec![frame("已执行，输出 ok。")]]
    }

    fn audit_kinds(
        database: &Arc<Mutex<rusqlite::Connection>>,
    ) -> Vec<crate::types::audit::AuditKind> {
        let connection = database.lock().expect("db");
        crate::audit::store::list(&connection, &crate::types::audit::AuditQuery::default())
            .expect("audit list")
            .entries
            .iter()
            .map(|entry| entry.kind)
            .collect()
    }

    #[tokio::test]
    async fn a_run_emits_the_contract_sequence_and_persists_the_answer() {
        let (base, server) = serve_ollama(vec![frame("你好"), frame("世界"), frame("")], 5).await;
        let service = Arc::new(AiService::new());
        let started = service.begin_run("session-1", "问题").expect("run");
        let events = Arc::new(Mutex::new(Vec::new()));
        let channel = recording_channel(Arc::clone(&events));

        run(input(
            Arc::clone(&service),
            "session-1",
            started,
            &base,
            channel,
        ))
        .await;
        server.await.expect("server");

        let events = events.lock().expect("events");
        assert!(matches!(
            events.first(),
            Some(AiEvent::RunStarted { seq: 1, .. })
        ));
        assert!(matches!(
            events.last(),
            Some(AiEvent::RunFinished {
                status: RunFinishStatus::Completed,
                error: None,
                ..
            })
        ));
        assert_contiguous(&events);

        let streamed: String = events
            .iter()
            .filter_map(|event| match event {
                AiEvent::AssistantDelta { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(streamed, "你好世界");
        let full = events.iter().find_map(|event| match event {
            AiEvent::AssistantMessage { text, .. } => Some(text.clone()),
            _ => None,
        });
        assert_eq!(full.as_deref(), Some("你好世界"));

        let view = service.view("session-1");
        assert_eq!(view.messages.len(), 2);
        assert_eq!(view.messages[1].role, ChatRole::Assistant);
        assert_eq!(view.messages[1].text, "你好世界");
        assert!(!service.has_active_run("session-1"));
    }

    #[tokio::test]
    async fn cancelling_a_run_stops_it_and_leaves_no_assistant_message() {
        let frames: Vec<String> = (0..30)
            .map(|index| frame(&format!("片段{index} ")))
            .collect();
        let (base, server) = serve_ollama(frames, 40).await;
        let service = Arc::new(AiService::new());
        let started = service.begin_run("session-1", "问题").expect("run");
        let run_id = started.handle.run_id.clone();
        let events = Arc::new(Mutex::new(Vec::new()));
        let channel = recording_channel(Arc::clone(&events));
        let task = tokio::spawn(run(input(
            Arc::clone(&service),
            "session-1",
            started,
            &base,
            channel,
        )));

        // Wait until streaming actually started, then cancel.
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let seen = events.lock().expect("events").len();
            if seen >= 2 || Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            events.lock().expect("events").len() >= 2,
            "no delta arrived"
        );
        service.cancel(&run_id).expect("cancel");
        task.await.expect("task");
        server.await.expect("server");

        let events = events.lock().expect("events");
        assert!(matches!(
            events.last(),
            Some(AiEvent::RunFinished {
                status: RunFinishStatus::Cancelled,
                ..
            })
        ));
        assert!(!events
            .iter()
            .any(|event| matches!(event, AiEvent::AssistantMessage { .. })));
        assert_eq!(service.view("session-1").messages.len(), 1);
        assert!(!service.has_active_run("session-1"));
    }

    #[tokio::test]
    async fn provider_failures_end_the_run_with_a_contract_error() {
        // 401 from a plain HTTP server is enough to exercise the mapping.
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut chunk = [0u8; 4096];
            let _ = socket.read(&mut chunk).await;
            let _ = socket
                .write_all(
                    b"HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"error\":\"nope\"}",
                )
                .await;
            let _ = socket.shutdown().await;
        });

        let service = Arc::new(AiService::new());
        let started = service.begin_run("session-1", "问题").expect("run");
        let events = Arc::new(Mutex::new(Vec::new()));
        let channel = recording_channel(Arc::clone(&events));

        run(input(
            Arc::clone(&service),
            "session-1",
            started,
            &format!("http://{address}"),
            channel,
        ))
        .await;
        server.await.expect("server");

        let events = events.lock().expect("events");
        match events.last() {
            Some(AiEvent::RunFinished {
                status: RunFinishStatus::Failed,
                error: Some(error),
                ..
            }) => {
                assert_eq!(error.code, ErrorCode::ProviderAuthFailed);
            }
            other => panic!("expected a failed run, got {other:?}"),
        }
        assert_eq!(service.view("session-1").messages.len(), 1);
        assert!(!service.has_active_run("session-1"));
    }

    /// Contract v1.5: `ai_send_message.model` is pinned for the whole run, so a
    /// model turn after a tool result must not silently revert to the saved
    /// default. This exercises the multi-turn path, not just the first request.
    #[tokio::test]
    async fn a_run_keeps_its_model_override_for_every_tool_turn() {
        use crate::approval::native::{NativeChoice, NativeConfirmer, NativeError, NativeRequest};
        use crate::approval::HostContext;
        use crate::types::approval::ApprovalDecision;

        struct NeverShown;
        impl NativeConfirmer for NeverShown {
            fn confirm(&self, _request: &NativeRequest) -> Result<NativeChoice, NativeError> {
                panic!("a denial must not open the native dialog");
            }
        }

        let tool_call = serde_json::json!({
            "message": {
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "function": {
                        "name": "exec_command",
                        "arguments": { "command": "uptime", "purpose": "检查负载" }
                    }
                }]
            },
            "done": false
        })
        .to_string();
        let tool_done = serde_json::json!({
            "message": { "role": "assistant", "content": "" },
            "done": true
        })
        .to_string();
        let (base, server) = serve_ollama_turns_recording(
            vec![vec![tool_call, tool_done], vec![frame("命令未执行。")]],
            2,
        )
        .await;

        let service = Arc::new(AiService::new());
        let started = service.begin_run("session-1", "检查主机").expect("run");
        let events = Arc::new(Mutex::new(Vec::new()));
        let channel = recording_channel(Arc::clone(&events));

        let approvals = Arc::new(ApprovalService::new(Arc::new(NeverShown)));
        let database = Arc::new(Mutex::new(
            crate::storage::open_database(std::path::Path::new(":memory:")).expect("db"),
        ));
        let directory = std::env::temp_dir().join(format!("signet-ai-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("audit dir");
        let audit = AuditSink {
            database: Arc::clone(&database),
            keys: Some(Arc::new(
                crate::audit::AuditKeys::derive(&[7u8; 32]).expect("keys"),
            )),
            directory: directory.clone(),
            app: None,
        };
        let tooling = ToolRuntime {
            approvals: Arc::clone(&approvals),
            session_connected: Arc::new(|_, _| true),
            executor: ScriptedExecutor::ok().0,
            audit,
            host_id: "host-1".to_string(),
        };

        let mut input = input(Arc::clone(&service), "session-1", started, &base, channel);
        input.tooling = Some(tooling);
        // The override the command layer would pass down.
        input.request.model = "pinned-model".to_string();
        let task = tokio::spawn(run(input));

        let deadline = Instant::now() + Duration::from_secs(5);
        let proposal_id = loop {
            let found = events
                .lock()
                .expect("events")
                .iter()
                .find_map(|event| match event {
                    AiEvent::ProposalCreated { proposal, .. } => Some(proposal.proposal_id.clone()),
                    _ => None,
                });
            if let Some(id) = found {
                break id;
            }
            assert!(Instant::now() < deadline, "no proposal was created");
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        let result = approvals
            .decide(
                &proposal_id,
                ApprovalDecision::Deny,
                &HostContext {
                    label: "演示主机".to_string(),
                    host: "demo.example".to_string(),
                    port: 22,
                    username: "demo".to_string(),
                },
            )
            .await
            .expect("deny");
        assert_eq!(result.status, ApprovalResultStatus::Denied);
        approvals.commit(&proposal_id);

        task.await.expect("task");
        let models = server.await.expect("server");
        std::fs::remove_dir_all(&directory).ok();

        // Two model turns happened, and both used the per-run override.
        assert_eq!(
            models,
            vec!["pinned-model".to_string(), "pinned-model".to_string()]
        );
    }

    #[tokio::test]
    async fn a_denied_tool_call_is_audited_and_fed_back_to_the_model() {
        use crate::approval::native::{NativeChoice, NativeConfirmer, NativeError, NativeRequest};
        use crate::approval::HostContext;
        use crate::types::approval::ApprovalDecision;

        struct NeverShown;
        impl NativeConfirmer for NeverShown {
            fn confirm(&self, _request: &NativeRequest) -> Result<NativeChoice, NativeError> {
                panic!("a denial must not open the native dialog");
            }
        }

        let tool_call = serde_json::json!({
            "message": {
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "function": {
                        "name": "exec_command",
                        "arguments": { "command": "uptime", "purpose": "检查负载" }
                    }
                }]
            },
            "done": false
        })
        .to_string();
        let tool_done = serde_json::json!({
            "message": { "role": "assistant", "content": "" },
            "done": true
        })
        .to_string();
        let (base, server) = serve_ollama_turns(
            vec![vec![tool_call, tool_done], vec![frame("命令未执行。")]],
            2,
        )
        .await;

        let service = Arc::new(AiService::new());
        let started = service.begin_run("session-1", "检查主机").expect("run");
        let events = Arc::new(Mutex::new(Vec::new()));
        let channel = recording_channel(Arc::clone(&events));

        let approvals = Arc::new(ApprovalService::new(Arc::new(NeverShown)));
        let database = Arc::new(Mutex::new(
            crate::storage::open_database(std::path::Path::new(":memory:")).expect("db"),
        ));
        let directory = std::env::temp_dir().join(format!("signet-ai-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("audit dir");
        let audit = AuditSink {
            database: Arc::clone(&database),
            keys: Some(Arc::new(
                crate::audit::AuditKeys::derive(&[7u8; 32]).expect("keys"),
            )),
            directory: directory.clone(),
            app: None,
        };
        let tooling = ToolRuntime {
            approvals: Arc::clone(&approvals),
            session_connected: Arc::new(|_, _| true),
            executor: ScriptedExecutor::ok().0,
            audit,
            host_id: "host-1".to_string(),
        };

        let mut input = input(Arc::clone(&service), "session-1", started, &base, channel);
        input.tooling = Some(tooling);
        let task = tokio::spawn(run(input));

        // Wait for the proposal, then deny it as the command layer would.
        let deadline = Instant::now() + Duration::from_secs(5);
        let proposal_id = loop {
            let found = events
                .lock()
                .expect("events")
                .iter()
                .find_map(|event| match event {
                    AiEvent::ProposalCreated { proposal, .. } => Some(proposal.proposal_id.clone()),
                    _ => None,
                });
            if let Some(id) = found {
                break id;
            }
            assert!(Instant::now() < deadline, "no proposal was created");
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        let result = approvals
            .decide(
                &proposal_id,
                ApprovalDecision::Deny,
                &HostContext {
                    label: "演示主机".to_string(),
                    host: "demo.example".to_string(),
                    port: 22,
                    username: "demo".to_string(),
                },
            )
            .await
            .expect("deny");
        assert_eq!(result.status, ApprovalResultStatus::Denied);
        approvals.commit(&proposal_id);

        task.await.expect("task");
        server.await.expect("server");

        let events = events.lock().expect("events");
        assert_contiguous(&events);
        assert!(matches!(
            events.last(),
            Some(AiEvent::RunFinished {
                status: RunFinishStatus::Completed,
                ..
            })
        ));
        assert!(events.iter().any(|event| matches!(
            event,
            AiEvent::ProposalCreated { proposal, .. } if proposal.status == ProposalStatus::Pending
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            AiEvent::ToolCallFinished {
                status: ToolCallFinishStatus::Denied,
                ..
            }
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            AiEvent::AssistantMessage { text, .. } if text == "命令未执行。"
        )));

        let view = service.view("session-1");
        assert_eq!(view.proposals.len(), 1);
        assert_eq!(view.proposals[0].status, ProposalStatus::Denied);
        assert_eq!(view.tool_calls.len(), 1);
        assert_eq!(view.tool_calls[0].status, ToolCallStatus::Denied);

        // Proposal and approval rows exist; a denied command has no execution
        // row because nothing was spawned.
        let connection = database.lock().expect("db");
        let page =
            crate::audit::store::list(&connection, &crate::types::audit::AuditQuery::default())
                .expect("audit list");
        let kinds: Vec<crate::types::audit::AuditKind> =
            page.entries.iter().map(|entry| entry.kind).collect();
        assert!(kinds.contains(&crate::types::audit::AuditKind::Proposal));
        assert!(kinds.contains(&crate::types::audit::AuditKind::Approval));
        assert!(!kinds.contains(&crate::types::audit::AuditKind::Execution));

        drop(connection);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[tokio::test]
    async fn an_approved_tool_call_is_audited_executed_and_fed_back() {
        use crate::approval::HostContext;
        use crate::types::approval::ApprovalDecision;

        let (base, server) = serve_ollama_turns(tool_call_frames(), 2).await;
        let service = Arc::new(AiService::new());
        let started = service.begin_run("session-1", "检查主机").expect("run");
        let events = Arc::new(Mutex::new(Vec::new()));
        let channel = recording_channel(Arc::clone(&events));

        let approvals = Arc::new(ApprovalService::new(Arc::new(AllowOnceConfirmer)));
        let (audit, database, directory) = audit_fixture(true);
        let (executor, calls) = ScriptedExecutor::ok();
        let tooling = ToolRuntime {
            approvals: Arc::clone(&approvals),
            session_connected: Arc::new(|_, _| true),
            executor,
            audit: audit.clone(),
            host_id: "host-1".to_string(),
        };

        let mut input = input(Arc::clone(&service), "session-1", started, &base, channel);
        input.tooling = Some(tooling);
        let task = tokio::spawn(run(input));

        let proposal_id = wait_for_proposal(&events).await;
        let proposal = approvals.proposal(&proposal_id).expect("stored proposal");
        let result = approvals
            .decide(
                &proposal_id,
                ApprovalDecision::AllowOnce,
                &HostContext {
                    label: "演示主机".to_string(),
                    host: "demo.example".to_string(),
                    port: 22,
                    username: "demo".to_string(),
                },
            )
            .await
            .expect("approve");
        assert_eq!(result.status, ApprovalResultStatus::Approved);
        assert_eq!(
            result.confirmed_by,
            Some(crate::types::approval::ConfirmationSource::NativeDialog)
        );

        // Mirror the command layer: the approval row must exist before the run
        // loop is released.
        if approvals.claim_audit(&proposal_id) {
            audit
                .required(approval_entry(&proposal, &result))
                .expect("approval audit row");
        }
        approvals.commit(&proposal_id);

        task.await.expect("task");
        server.await.expect("server");

        assert_eq!(calls.lock().expect("calls").as_slice(), ["uptime"]);

        let events = events.lock().expect("events");
        assert_contiguous(&events);
        assert!(matches!(
            events.last(),
            Some(AiEvent::RunFinished {
                status: RunFinishStatus::Completed,
                ..
            })
        ));
        assert!(events.iter().any(|event| matches!(
            event,
            AiEvent::ToolCallFinished {
                status: ToolCallFinishStatus::Ok,
                exit_code: Some(0),
                ..
            }
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            AiEvent::AssistantMessage { text, .. } if text == "已执行，输出 ok。"
        )));

        let view = service.view("session-1");
        assert_eq!(view.proposals[0].status, ProposalStatus::Succeeded);
        assert_eq!(view.tool_calls[0].status, ToolCallStatus::Ok);
        assert!(view.tool_calls[0].result_preview.is_some());
        drop(events);

        let kinds = audit_kinds(&database);
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| **kind == crate::types::audit::AuditKind::Execution)
                .count(),
            2,
            "an execution must have a started and an executed row"
        );
        assert!(kinds.contains(&crate::types::audit::AuditKind::Approval));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[tokio::test]
    async fn an_approved_tool_call_executes_over_the_real_ssh_transport() {
        use crate::approval::HostContext;
        use crate::types::approval::ApprovalDecision;

        let port = crate::ssh::exec::tests::start_server().await;
        let registry = crate::ssh::exec::tests::registry_with_session(port).await;
        let (base, server) = serve_ollama_turns(tool_call_frames(), 2).await;

        let service = Arc::new(AiService::new());
        let started = service.begin_run("session-1", "检查主机").expect("run");
        let events = Arc::new(Mutex::new(Vec::new()));
        let channel = recording_channel(Arc::clone(&events));

        let approvals = Arc::new(ApprovalService::new(Arc::new(AllowOnceConfirmer)));
        let (audit, database, directory) = audit_fixture(true);
        let session_check = {
            let registry = Arc::clone(&registry);
            Arc::new(move |session_id: &str, host_id: &str| {
                registry
                    .lock()
                    .ok()
                    .and_then(|sessions| {
                        sessions.get(session_id).map(|session| {
                            session.state == crate::types::sessions::SessionState::Connected
                                && session.host_id == host_id
                        })
                    })
                    .unwrap_or(false)
            }) as SessionConnectedCheck
        };
        let tooling = ToolRuntime {
            approvals: Arc::clone(&approvals),
            session_connected: session_check,
            executor: Arc::new(SshCommandExecutor {
                sessions: Arc::clone(&registry),
            }),
            audit: audit.clone(),
            host_id: "host-1".to_string(),
        };

        let mut input = input(Arc::clone(&service), "session-1", started, &base, channel);
        input.tooling = Some(tooling);
        let task = tokio::spawn(run(input));

        let proposal_id = wait_for_proposal(&events).await;
        let proposal = approvals.proposal(&proposal_id).expect("stored proposal");
        let result = approvals
            .decide(
                &proposal_id,
                ApprovalDecision::AllowOnce,
                &HostContext {
                    label: "本地测试".to_string(),
                    host: "127.0.0.1".to_string(),
                    port,
                    username: "tester".to_string(),
                },
            )
            .await
            .expect("approve");
        assert_eq!(result.status, ApprovalResultStatus::Approved);
        if approvals.claim_audit(&proposal_id) {
            audit
                .required(approval_entry(&proposal, &result))
                .expect("approval audit row");
        }
        approvals.commit(&proposal_id);

        task.await.expect("task");
        server.await.expect("server");

        {
            let events = events.lock().expect("events");
            assert!(events.iter().any(|event| matches!(
                event,
                AiEvent::ToolCallFinished {
                    status: ToolCallFinishStatus::Ok,
                    exit_code: Some(0),
                    ..
                }
            )));
        }
        let view = service.view("session-1");
        assert_eq!(view.proposals[0].status, ProposalStatus::Succeeded);
        let preview = view.tool_calls[0]
            .result_preview
            .clone()
            .expect("tool preview");
        assert!(
            preview.contains("executed: uptime"),
            "real SSH output must reach the model: {preview}"
        );

        let kinds = audit_kinds(&database);
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| **kind == crate::types::audit::AuditKind::Execution)
                .count(),
            2,
            "the real execution must be audited on both ends"
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[tokio::test]
    async fn an_unavailable_audit_key_blocks_the_proposal_and_execution() {
        // The run fails before the first model turn ends, so only one response is
        // ever requested; a second turn would leave the fake server waiting.
        let (base, server) =
            serve_ollama_turns(tool_call_frames().into_iter().take(1).collect(), 2).await;
        let service = Arc::new(AiService::new());
        let started = service.begin_run("session-1", "检查主机").expect("run");
        let events = Arc::new(Mutex::new(Vec::new()));
        let channel = recording_channel(Arc::clone(&events));

        let (audit, database, directory) = audit_fixture(false);
        let (executor, calls) = ScriptedExecutor::ok();
        let tooling = ToolRuntime {
            approvals: Arc::new(ApprovalService::new(Arc::new(NoDialogConfirmer))),
            session_connected: Arc::new(|_, _| true),
            executor,
            audit,
            host_id: "host-1".to_string(),
        };

        let mut input = input(Arc::clone(&service), "session-1", started, &base, channel);
        input.tooling = Some(tooling);
        run(input).await;
        server.await.expect("server");

        assert!(calls.lock().expect("calls").is_empty(), "nothing may run");
        let events = events.lock().expect("events");
        match events.last() {
            Some(AiEvent::RunFinished {
                status: RunFinishStatus::Failed,
                error: Some(error),
                ..
            }) => assert_eq!(error.code, ErrorCode::AuditKeyUnavailable),
            other => panic!("expected a fail-closed run, got {other:?}"),
        }
        drop(events);

        let view = service.view("session-1");
        assert_eq!(view.proposals[0].status, ProposalStatus::Blocked);
        assert!(audit_kinds(&database).is_empty(), "no audit row may exist");
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn a_new_conversation_is_empty_and_stable() {
        let service = AiService::new();
        let first = service.view("session-1");
        let second = service.view("session-1");
        assert_eq!(first.conversation_id, second.conversation_id);
        assert!(first.messages.is_empty());
        assert!(first.proposals.is_empty());
        assert!(first.tool_calls.is_empty());
        assert_eq!(service.view("session-2").session_id, "session-2");
    }

    #[test]
    fn one_run_per_session_and_cancel_frees_the_slot() {
        let service = AiService::new();
        let run = service.begin_run("session-1", "你好").expect("run");
        assert!(service.has_active_run("session-1"));
        assert!(matches!(
            service.begin_run("session-1", "再来"),
            Err(error) if error.code == ErrorCode::RunBusy
        ));

        service.cancel(&run.handle.run_id).expect("cancel");
        assert!(run.cancel.is_cancelled());

        service.finish_run("session-1", &run.handle.run_id, None);
        assert!(!service.has_active_run("session-1"));
        assert!(service.begin_run("session-1", "第二次").is_ok());
    }

    #[test]
    fn cancelling_an_unknown_run_is_run_not_found() {
        let service = AiService::new();
        assert_eq!(
            service.cancel("missing").unwrap_err().code,
            ErrorCode::RunNotFound
        );
    }

    #[test]
    fn finishing_appends_the_assistant_message_and_drops_empty_ones() {
        let service = AiService::new();
        let run = service.begin_run("session-1", "问题").expect("run");
        service.finish_run("session-1", &run.handle.run_id, Some("   "));
        let view = service.view("session-1");
        assert_eq!(view.messages.len(), 1);
        assert_eq!(view.messages[0].role, ChatRole::User);

        let second = service.begin_run("session-1", "再问").expect("run");
        service.finish_run("session-1", &second.handle.run_id, Some("答案"));
        let view = service.view("session-1");
        assert_eq!(view.messages.len(), 3);
        assert_eq!(view.messages[2].role, ChatRole::Assistant);
        assert_eq!(view.messages[2].text, "答案");
    }

    #[test]
    fn closing_a_session_drops_history_and_cancels_the_run() {
        let service = AiService::new();
        let run = service.begin_run("session-1", "问题").expect("run");
        service.finish_run("session-1", &run.handle.run_id, Some("答案"));
        let before = service.view("session-1").conversation_id;

        let active = service.begin_run("session-1", "新问题").expect("run");
        service.drop_session("session-1");
        assert!(active.cancel.is_cancelled());

        let after = service.view("session-1");
        assert!(after.messages.is_empty());
        assert_ne!(before, after.conversation_id);
        // A late finish from the cancelled run must not resurrect the slot.
        service.finish_run("session-1", &active.handle.run_id, Some("迟到"));
        assert!(!service.has_active_run("session-1"));
        assert!(service.view("session-1").messages.is_empty());
    }

    #[test]
    fn the_conversation_is_capped_and_context_is_bounded() {
        let service = AiService::new();
        for index in 0..(MAX_MESSAGES + 20) {
            let run = service
                .begin_run("session-1", &format!("消息 {index}"))
                .expect("run");
            service.finish_run("session-1", &run.handle.run_id, Some("答"));
        }
        let view = service.view("session-1");
        assert_eq!(view.messages.len(), MAX_MESSAGES);

        let run = service.begin_run("session-1", "最后").expect("run");
        assert!(run.context.len() <= MAX_CONTEXT_MESSAGES);
        assert_eq!(run.context.last().map(|m| m.text.as_str()), Some("最后"));
    }

    #[test]
    fn prompts_state_the_execution_boundary() {
        let text_only = system_prompt("alice", "example.test", 22);
        assert!(text_only.contains("不能执行命令"));
        assert!(text_only.contains("alice@example.test:22"));

        let with_tools = system_prompt_with_tools("alice", "example.test", 22);
        assert!(with_tools.contains("必须由用户"));
        assert!(with_tools.contains("不能绕过审批"));
        assert!(with_tools.contains("alice@example.test:22"));
    }

    #[test]
    fn context_turns_skip_tool_roles() {
        let messages = vec![
            ChatMessage {
                message_id: "1".into(),
                role: ChatRole::User,
                text: "hi".into(),
                at: String::new(),
                tool_call_id: None,
            },
            ChatMessage {
                message_id: "2".into(),
                role: ChatRole::Tool,
                text: "raw output".into(),
                at: String::new(),
                tool_call_id: Some("call".into()),
            },
        ];
        let turns = build_turns("system", &messages);
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].role, "system");
        assert_eq!(turns[1].role, "user");
    }

    #[test]
    fn tool_specs_cover_exec_and_read_only_tools() {
        let names: Vec<&str> = tool_specs().iter().map(|tool| tool.name).collect();
        assert!(names.contains(&TOOL_EXEC_COMMAND));
        assert!(names.contains(&TOOL_READ_FILE));
        assert!(names.contains(&TOOL_LIST_DIR));
        assert!(names.contains(&TOOL_GET_SYSTEM_INFO));
    }

    #[test]
    fn exec_command_requires_a_purpose() {
        let call = ToolCall {
            id: "1".into(),
            name: TOOL_EXEC_COMMAND.into(),
            arguments: r#"{"command":"uptime"}"#.into(),
        };
        assert!(prepare_tool_call(&call).is_err());

        let call = ToolCall {
            id: "1".into(),
            name: TOOL_EXEC_COMMAND.into(),
            arguments: r#"{"command":"uptime","purpose":"检查负载"}"#.into(),
        };
        let prepared = prepare_tool_call(&call).expect("prepared");
        assert_eq!(prepared.command, "uptime");
        assert_eq!(prepared.tool, AgentToolName::ExecCommand);
    }

    #[test]
    fn read_tools_quote_paths_and_reject_control_characters() {
        let call = ToolCall {
            id: "1".into(),
            name: TOOL_READ_FILE.into(),
            arguments: r#"{"path":"/var/log/app log"}"#.into(),
        };
        let prepared = prepare_tool_call(&call).expect("prepared");
        assert_eq!(prepared.command, "cat -- '/var/log/app log'");
        assert_eq!(prepared.argument, "/var/log/app log");

        let call = ToolCall {
            id: "1".into(),
            name: TOOL_READ_FILE.into(),
            arguments: r#"{"path":"/tmp/a\nb"}"#.into(),
        };
        assert!(prepare_tool_call(&call).is_err());
    }

    #[test]
    fn truncation_keeps_utf8_boundaries() {
        let text = "你好世界";
        let truncated = truncate_text(text, 7);
        assert!(truncated.starts_with("你好"));
        assert!(truncated.ends_with("[已截断]"));
    }
}
