//! AI conversation service (P3, `contract.md` §6.4 / §8.2).
//!
//! Scope of this phase: **text-only** runs. One conversation per SSH session,
//! held in memory and deleted when the session closes. Tool calls, command
//! proposals and approvals are not implemented here; the model is told it cannot
//! execute anything so it does not claim otherwise. That keeps the run loop
//! honest until the approval state machine (P2b remainder) can gate execution.
//!
//! Security properties:
//! - the backend never accepts terminal scrollback: context is the conversation
//!   plus host metadata, both bounded;
//! - every delta and the final message are redacted before they leave the
//!   process;
//! - one active run per session; cancel stops reading the provider stream;
//! - `session_close` / reconnect drop the conversation and cancel the run.

pub mod provider;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::ipc::Channel;
use tokio::sync::Notify;
use uuid::Uuid;

use crate::error::{CommandError, ErrorCode};
use crate::storage::now_rfc3339_millis;
use crate::types::ai::{
    AiEvent, AiRunHandle, ChatMessage, ChatRole, ConversationView, RunFinishStatus,
};

use self::provider::{ChatTurn, ProviderError};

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
            tool_calls: Vec::new(),
            proposals: Vec::new(),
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
    pub request: provider::LlmRequest,
    pub channel: Channel<AiEvent>,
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
    } = input;
    let run_id = handle.run_id.clone();
    let mut seq = 0u32;

    seq += 1;
    let started = AiEvent::RunStarted {
        run_id: run_id.clone(),
        seq,
        at: now_rfc3339_millis(),
        conversation_id: handle.conversation_id.clone(),
    };
    if channel.send(started).is_err() {
        // Nobody is listening: free the slot without pretending a message exists.
        service.finish_run(&session_id, &run_id, None);
        return;
    }

    request.messages = build_turns(&system_prompt(&username, &host, port), &context);

    let mut raw = String::new();
    let mut pending = String::new();
    let mut last_flush = Instant::now();
    let mut over_limit = false;

    let mut sink = |delta: &str| -> bool {
        raw.push_str(delta);
        pending.push_str(delta);
        if raw.len() > MAX_RESPONSE_BYTES {
            over_limit = true;
            return false;
        }
        if pending.len() < DELTA_FLUSH_BYTES && last_flush.elapsed() < DELTA_FLUSH_INTERVAL {
            return true;
        }
        seq += 1;
        let text = crate::audit::redact::redact_command(&std::mem::take(&mut pending));
        last_flush = Instant::now();
        channel
            .send(AiEvent::AssistantDelta {
                run_id: run_id.clone(),
                seq,
                at: now_rfc3339_millis(),
                text,
            })
            .is_ok()
    };

    let outcome = tokio::select! {
        result = provider::stream(request, &mut sink) => result,
        _ = cancel.cancelled() => Err(ProviderError::Cancelled),
    };
    drop(sink);

    // Flush whatever the coalescing window still held, unless the run is ending
    // abnormally (cancelled or over the response cap).
    if matches!(&outcome, Ok(())) && !pending.is_empty() && !over_limit {
        seq += 1;
        let text = crate::audit::redact::redact_command(&pending);
        if channel
            .send(AiEvent::AssistantDelta {
                run_id: run_id.clone(),
                seq,
                at: now_rfc3339_millis(),
                text,
            })
            .is_err()
        {
            service.finish_run(&session_id, &run_id, None);
            return;
        }
    }

    let finish = match outcome {
        Ok(()) if over_limit => (
            RunFinishStatus::Failed,
            Some(CommandError::new(
                ErrorCode::ProviderUnavailable,
                "模型回复超出长度上限，已停止读取。",
            )),
            None,
        ),
        Ok(()) => {
            let text = crate::audit::redact::redact_command(&raw);
            if text.trim().is_empty() {
                (RunFinishStatus::Completed, None, None)
            } else {
                seq += 1;
                let at = now_rfc3339_millis();
                let delivered = channel
                    .send(AiEvent::AssistantMessage {
                        run_id: run_id.clone(),
                        seq,
                        at,
                        text: text.clone(),
                    })
                    .is_ok();
                if delivered {
                    (RunFinishStatus::Completed, None, Some(text))
                } else {
                    (RunFinishStatus::Cancelled, None, None)
                }
            }
        }
        Err(ProviderError::Cancelled) => (RunFinishStatus::Cancelled, None, None),
        Err(error) => (RunFinishStatus::Failed, Some(provider_error(error)), None),
    };

    service.finish_run(&session_id, &run_id, finish.2.as_deref());

    seq += 1;
    let _ = channel.send(AiEvent::RunFinished {
        run_id,
        seq,
        at: now_rfc3339_millis(),
        status: finish.0,
        error: finish.1,
    });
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

/// Fixed system prompt. No terminal output, no secrets, no frontend-supplied
/// instructions: this text is what tells the model it cannot execute anything.
fn system_prompt(username: &str, host: &str, port: u16) -> String {
    format!(
        "你是 SSHAI 的 SSH 诊断助手，正在辅助一次真实的 SSH 会话。\n\
         当前版本只支持文本对话：工具调用与命令执行尚未接入，你不能执行命令，也不能读取终端输出。\n\
         不要声称已经执行、验证或观察了任何命令结果。需要用户操作时，给出命令并说明目的与风险，由用户自行决定是否执行。\n\
         目标主机：{username}@{host}:{port}\n\
         用简洁的中文回答，直接说明判断依据与下一步。"
    )
}

fn build_turns(prompt: &str, context: &[ChatMessage]) -> Vec<ChatTurn> {
    let mut turns = Vec::with_capacity(context.len() + 1);
    turns.push(ChatTurn {
        role: "system",
        content: prompt.to_string(),
    });
    for message in context {
        let role = match message.role {
            ChatRole::User => "user",
            ChatRole::Assistant => "assistant",
            // Tool messages do not exist in P3 yet; sending one without a
            // matching tool call would be rejected by the provider.
            ChatRole::Tool => continue,
        };
        turns.push(ChatTurn {
            role,
            content: message.text.clone(),
        });
    }
    turns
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
                provider: crate::types::settings::LlmProvider::Ollama,
                base_url: base_url.to_string(),
                model: "demo".to_string(),
                api_key: None,
                messages: Vec::new(),
            },
            channel,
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
    fn the_system_prompt_never_claims_execution_capability() {
        let prompt = system_prompt("alice", "example.test", 22);
        assert!(prompt.contains("不能执行命令"));
        assert!(prompt.contains("alice@example.test:22"));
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
}
