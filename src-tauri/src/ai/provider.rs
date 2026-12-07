//! Streaming LLM clients (`contract.md` §8.2, P3).
//!
//! Two wire formats share one sink:
//! - OpenAI-compatible `POST {base}/chat/completions` with SSE `data:` frames;
//! - Ollama `POST {base}/api/chat` with newline-delimited JSON.
//!
//! Security properties this module owns:
//! - the API key only ever exists in an `Authorization` header; it is not part
//!   of any error value, log line or preview;
//! - redirects are not followed, so a 30x cannot move the request (and the key)
//!   to another host;
//! - an HTTP error body is read only far enough to classify the failure and is
//!   then dropped. Nothing from the provider response reaches the UI verbatim.
//!
//! Redaction of delivered text is the caller's job: the sink receives raw model
//! output, and the run task redacts before it builds an `AiEvent`.

use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::types::settings::{LlmProviderKind, LlmTestResult};

/// One tool call returned by the model. `arguments` is the raw JSON string the
/// model produced; the run loop validates it before anything is proposed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// One provider-agnostic chat turn. Roles are fixed by the wire formats.
#[derive(Debug, Clone)]
pub struct ChatTurn {
    pub role: &'static str,
    pub content: String,
    /// Assistant turns only: tool calls the model requested.
    pub tool_calls: Vec<ToolCall>,
    /// Tool turns only: which call this result answers.
    pub tool_call_id: Option<String>,
    /// Tool turns only: the tool name, required by Ollama.
    pub tool_name: Option<String>,
}

impl ChatTurn {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system",
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user",
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
        }
    }

    pub fn assistant(content: impl Into<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self {
            role: "assistant",
            content: content.into(),
            tool_calls,
            tool_call_id: None,
            tool_name: None,
        }
    }

    pub fn tool(
        call_id: impl Into<String>,
        name: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            role: "tool",
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: Some(call_id.into()),
            tool_name: Some(name.into()),
        }
    }
}

/// One function the model may call. Descriptions are fixed by the backend; the
/// model never supplies its own tool list.
#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
}

/// Failure classes the command layer maps to contract error codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderError {
    /// 401 / 403, or an OpenAI-compatible request with no key.
    Auth,
    /// 429. `retry_after_ms` comes from the `Retry-After` header when present.
    RateLimited(Option<u64>),
    ContextTooLarge,
    /// The provider rejected the model or the request itself.
    Refused,
    /// Network failure, 5xx, redirect, malformed stream.
    Unavailable,
    /// The sink refused the delta (the receiving channel is gone).
    Cancelled,
}

/// Everything one streaming request needs. Built from settings on every run so a
/// model change takes effect without restarting the app.
pub struct LlmRequest {
    pub provider: LlmProviderKind,
    pub base_url: String,
    pub model: String,
    pub api_key: Option<Zeroizing<String>>,
    pub messages: Vec<ChatTurn>,
    pub tools: Vec<ToolSpec>,
}

/// The completed answer for one model turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
}

/// A provider must answer within this window before the first byte...
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// ...and keep producing bytes at least this often while streaming.
const READ_TIMEOUT: Duration = Duration::from_secs(120);
/// Error bodies larger than this are not worth reading to classify a failure.
const MAX_ERROR_BODY: usize = 8 * 1024;
/// Discovery is not a user-facing stream: it must answer quickly or be reported.
const MODEL_LIST_TIMEOUT: Duration = Duration::from_secs(8);

/// Streams one completion, calling `sink` for every text delta.
///
/// Returns the accumulated text and any tool calls when the provider signalled
/// the end of the stream. A `false` from `sink` stops the request and returns
/// `ProviderError::Cancelled`.
pub async fn stream(
    request: &LlmRequest,
    mut sink: impl FnMut(&str) -> bool,
) -> Result<Completion, ProviderError> {
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        // No redirects: a provider base URL must answer directly, and following
        // a 30x could hand the bearer token to a different host.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| ProviderError::Unavailable)?;

    let is_openai = request.provider == LlmProviderKind::OpenaiCompatible;
    let url = if is_openai {
        join(&request.base_url, "chat/completions")
    } else {
        join(&request.base_url, "api/chat")
    };
    let messages: Vec<Value> = request
        .messages
        .iter()
        .map(|turn| message_value(turn, is_openai))
        .collect();
    let tools: Vec<Value> = request
        .tools
        .iter()
        .map(|tool| {
            json!({
                "type": "function",
                "function": {
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.parameters,
                }
            })
        })
        .collect();
    let mut body = json!({
        "model": request.model,
        "messages": messages,
        "stream": true,
    });
    if !tools.is_empty() {
        body["tools"] = Value::Array(tools);
        body["tool_choice"] = json!("auto");
    }

    let mut builder = client.post(url).json(&body);
    if is_openai {
        let key = request.api_key.as_ref().ok_or(ProviderError::Auth)?;
        builder = builder.bearer_auth(key.as_str());
    }

    let response = builder
        .send()
        .await
        .map_err(|_| ProviderError::Unavailable)?;
    let status = response.status();
    if !status.is_success() {
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok())
            .map(|seconds| seconds.saturating_mul(1000));
        let body = read_limited(response).await;
        return Err(classify_failure(status.as_u16(), retry_after, &body));
    }

    // The stream is decoded line by line. UTF-8 continuation bytes never equal
    // `\n`, so splitting the raw byte buffer is safe even when a multi-byte
    // character straddles two network chunks.
    let mut chunks = response.bytes_stream();
    let mut buffer: Vec<u8> = Vec::new();
    let mut text = String::new();
    let mut calls: Vec<ToolCall> = Vec::new();
    let mut done = false;

    let mut consume = |line: &str, done: &mut bool| -> Result<(), ProviderError> {
        match parse_line(is_openai, line)? {
            Line::Frame {
                text: delta,
                tool_calls,
                finished,
            } => {
                if !delta.is_empty() {
                    text.push_str(&delta);
                    if !sink(&delta) {
                        return Err(ProviderError::Cancelled);
                    }
                }
                for call in tool_calls {
                    apply_delta(&mut calls, call);
                }
                if finished {
                    *done = true;
                }
                Ok(())
            }
            Line::Done => {
                *done = true;
                Ok(())
            }
            Line::Ignore => Ok(()),
        }
    };

    while !done {
        let Some(chunk) = chunks.next().await else {
            break;
        };
        let bytes = chunk.map_err(|_| ProviderError::Unavailable)?;
        buffer.extend_from_slice(&bytes);
        while let Some(index) = buffer.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = buffer.drain(..=index).collect();
            let line = String::from_utf8_lossy(&line);
            consume(&line, &mut done)?;
            if done {
                break;
            }
        }
    }

    if !done && !buffer.is_empty() {
        // A provider that closes without a trailing newline still gets its last
        // frame parsed; a truncated JSON frame is treated as a malformed stream.
        let line = String::from_utf8_lossy(&buffer);
        consume(&line, &mut done)?;
    }

    let tool_calls = calls
        .into_iter()
        .filter(|call| !call.name.is_empty())
        .map(|mut call| {
            if call.arguments.trim().is_empty() {
                call.arguments = "{}".to_string();
            }
            if call.id.is_empty() {
                call.id = format!("call-{}", call.name);
            }
            call
        })
        .collect();

    Ok(Completion { text, tool_calls })
}

/// Fixed prompts for the self-test. They are owned by the backend, so a webview
/// cannot turn the probe into a channel for arbitrary text to a provider.
const PROBE_SYSTEM: &str = "你是 Signet 的模型连通性自检。收到自检请求后只回复 OK，不要调用工具。";
const PROBE_USER: &str = "连通性自检";
/// Reply bytes buffered while streaming; past this the stream is stopped instead
/// of buffering an unbounded answer.
const PROBE_CAPTURE_LIMIT: usize = 2 * 1024;
/// Public preview cap (`contract.md` §5.5).
const PROBE_PREVIEW_BYTES: usize = 200;

/// Sends one minimal request to verify the provider answers (`contract.md` §6.6).
///
/// Nothing is persisted and no tools are offered. The preview is redacted and
/// capped; the prompt, endpoint and API key never appear in the result.
pub async fn probe(
    provider: LlmProviderKind,
    base_url: &str,
    model: &str,
    api_key: Option<Zeroizing<String>>,
) -> Result<LlmTestResult, ProviderError> {
    let request = LlmRequest {
        provider,
        base_url: base_url.to_string(),
        model: model.to_string(),
        api_key,
        messages: vec![ChatTurn::system(PROBE_SYSTEM), ChatTurn::user(PROBE_USER)],
        tools: Vec::new(),
    };

    let started = std::time::Instant::now();
    let mut captured = String::new();
    let mut stopped_early = false;
    let outcome = stream(&request, |delta| {
        if captured.len() >= PROBE_CAPTURE_LIMIT {
            stopped_early = true;
            return false;
        }
        captured.push_str(delta);
        true
    })
    .await;
    let latency_ms = started.elapsed().as_millis() as u64;

    match outcome {
        Ok(_) => {}
        // Only the sink cancels a probe, and it does so after capturing a reply.
        Err(ProviderError::Cancelled) if stopped_early => {}
        Err(error) => return Err(error),
    }

    let redacted = crate::audit::redact::redact_command(&captured);
    Ok(LlmTestResult {
        latency_ms,
        reply_preview: preview(&redacted),
    })
}

/// Keeps the leading bytes of a redacted reply without splitting a UTF-8
/// character. The ellipsis counts toward the cap.
fn preview(text: &str) -> String {
    if text.len() <= PROBE_PREVIEW_BYTES {
        return text.to_string();
    }
    const ELLIPSIS: &str = "…";
    let mut end = PROBE_PREVIEW_BYTES - ELLIPSIS.len();
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{ELLIPSIS}", &text[..end])
}

/// Bound on the body read for one model-list response.
const MAX_MODEL_LIST_BODY: usize = 256 * 1024;

/// Asks the provider which models it advertises (`contract.md` §6.6, v1.5).
///
/// This is a read-only discovery call: it sends no conversation, offers no tools
/// and writes nothing. `Ok(None)` means the endpoint answered but the shape was
/// not understood, which the caller reports as `unavailable` rather than as an
/// empty catalogue. Only model identifiers leave this function.
pub async fn list_models(
    provider: LlmProviderKind,
    base_url: &str,
    api_key: Option<Zeroizing<String>>,
) -> Result<Option<Vec<String>>, ProviderError> {
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(MODEL_LIST_TIMEOUT)
        // Same rule as streaming: a redirect could hand the bearer token to
        // another host.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| ProviderError::Unavailable)?;

    let is_openai = provider == LlmProviderKind::OpenaiCompatible;
    let url = if is_openai {
        join(base_url, "models")
    } else {
        join(base_url, "api/tags")
    };

    let mut builder = client.get(url);
    if is_openai {
        let key = api_key.as_ref().ok_or(ProviderError::Auth)?;
        builder = builder.bearer_auth(key.as_str());
    }

    let response = builder
        .send()
        .await
        .map_err(|_| ProviderError::Unavailable)?;
    let status = response.status();
    if !status.is_success() {
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok())
            .map(|seconds| seconds.saturating_mul(1000));
        let body = read_limited(response).await;
        return Err(classify_failure(status.as_u16(), retry_after, &body));
    }

    let body = read_body_capped(response, MAX_MODEL_LIST_BODY).await;
    Ok(parse_model_list(is_openai, &body))
}

/// Reads a bounded body, giving up (and returning what arrived) past `limit`.
async fn read_body_capped(response: reqwest::Response, limit: usize) -> Vec<u8> {
    let mut collected: Vec<u8> = Vec::new();
    let mut chunks = response.bytes_stream();
    while let Some(Ok(chunk)) = chunks.next().await {
        let room = limit.saturating_sub(collected.len());
        if room == 0 {
            break;
        }
        collected.extend_from_slice(&chunk[..chunk.len().min(room)]);
    }
    collected
}

/// Extracts model identifiers from a discovery response.
///
/// Shapes: OpenAI compatible `{"data":[{"id":"..."}]}`, Ollama
/// `{"models":[{"name":"..."}]}`. Anything else yields `None` so the caller can
/// say "unavailable" instead of claiming the provider lists no models.
fn parse_model_list(is_openai: bool, body: &[u8]) -> Option<Vec<String>> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let array = value
        .get(if is_openai { "data" } else { "models" })?
        .as_array()?;
    let key = if is_openai { "id" } else { "name" };
    let names: Vec<String> = array
        .iter()
        .filter_map(|entry| entry.get(key).and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    // An empty array is a real answer ("nothing pulled yet"); a payload without
    // the expected field on any entry is not.
    if names.is_empty() && !array.is_empty() {
        return None;
    }
    Some(names)
}

fn message_value(turn: &ChatTurn, is_openai: bool) -> Value {
    if turn.role == "tool" {
        if is_openai {
            return json!({
                "role": "tool",
                "tool_call_id": turn.tool_call_id.clone().unwrap_or_default(),
                "content": turn.content,
            });
        }
        let mut value = json!({
            "role": "tool",
            "content": turn.content,
        });
        if let Some(name) = &turn.tool_name {
            value["tool_name"] = json!(name);
        }
        return value;
    }

    if turn.role == "assistant" && !turn.tool_calls.is_empty() {
        if is_openai {
            let calls: Vec<Value> = turn
                .tool_calls
                .iter()
                .map(|call| {
                    json!({
                        "id": call.id,
                        "type": "function",
                        "function": {
                            "name": call.name,
                            "arguments": call.arguments,
                        }
                    })
                })
                .collect();
            return json!({
                "role": "assistant",
                "content": if turn.content.is_empty() {
                    Value::Null
                } else {
                    json!(turn.content)
                },
                "tool_calls": calls,
            });
        }
        let calls: Vec<Value> = turn
            .tool_calls
            .iter()
            .map(|call| {
                json!({
                    "function": {
                        "name": call.name,
                        "arguments": parse_arguments(&call.arguments),
                    }
                })
            })
            .collect();
        return json!({
            "role": "assistant",
            "content": turn.content,
            "tool_calls": calls,
        });
    }

    json!({ "role": turn.role, "content": turn.content })
}

/// Ollama expects tool arguments as an object, while OpenAI returns them as a
/// JSON string. A model that produced malformed JSON is sent an empty object;
/// the run loop rejects the call before proposing anything.
fn parse_arguments(arguments: &str) -> Value {
    serde_json::from_str(arguments).unwrap_or_else(|_| json!({}))
}

enum Line {
    Frame {
        text: String,
        tool_calls: Vec<ToolDelta>,
        finished: bool,
    },
    Done,
    Ignore,
}

struct ToolDelta {
    index: usize,
    id: Option<String>,
    name: Option<String>,
    arguments: Option<String>,
}

fn parse_line(is_openai: bool, line: &str) -> Result<Line, ProviderError> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.trim().is_empty() {
        return Ok(Line::Ignore);
    }
    if is_openai {
        if line.starts_with(':') {
            // SSE comment / keep-alive.
            return Ok(Line::Ignore);
        }
        let Some(data) = line.strip_prefix("data:") else {
            // `event:` and `id:` frames carry no text.
            return Ok(Line::Ignore);
        };
        let data = data.trim();
        if data.is_empty() {
            return Ok(Line::Ignore);
        }
        if data == "[DONE]" {
            return Ok(Line::Done);
        }
        let frame: Value = serde_json::from_str(data).map_err(|_| ProviderError::Unavailable)?;
        if let Some(error) = frame.get("error") {
            return Err(classify_message(&error_text(error)));
        }
        let choice = &frame["choices"][0];
        if choice["finish_reason"].as_str() == Some("content_filter") {
            return Err(ProviderError::Refused);
        }
        let delta = &choice["delta"];
        let text = delta["content"].as_str().unwrap_or_default().to_string();
        let mut tool_calls = Vec::new();
        if let Some(array) = delta["tool_calls"].as_array() {
            for (fallback, item) in array.iter().enumerate() {
                let index = item["index"]
                    .as_u64()
                    .map(|value| value as usize)
                    .unwrap_or(fallback);
                tool_calls.push(ToolDelta {
                    index,
                    id: item["id"].as_str().map(str::to_string),
                    name: item["function"]["name"].as_str().map(str::to_string),
                    arguments: item["function"]["arguments"].as_str().map(str::to_string),
                });
            }
        }
        let finished = choice["finish_reason"].as_str() == Some("tool_calls");
        return Ok(Line::Frame {
            text,
            tool_calls,
            finished,
        });
    }

    let frame: Value = serde_json::from_str(line).map_err(|_| ProviderError::Unavailable)?;
    if let Some(error) = frame.get("error") {
        return Err(classify_message(&error_text(error)));
    }
    let message = &frame["message"];
    let text = message["content"].as_str().unwrap_or_default().to_string();
    let mut tool_calls = Vec::new();
    if let Some(array) = message["tool_calls"].as_array() {
        for (index, item) in array.iter().enumerate() {
            let name = item["function"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let arguments = match &item["function"]["arguments"] {
                Value::String(value) => value.clone(),
                value => serde_json::to_string(value).unwrap_or_else(|_| "{}".to_string()),
            };
            tool_calls.push(ToolDelta {
                index,
                id: item["id"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| Some(format!("call-{index}"))),
                name: Some(name),
                arguments: Some(arguments),
            });
        }
    }
    let finished = frame.get("done").and_then(Value::as_bool) == Some(true);
    if finished && tool_calls.is_empty() && text.is_empty() {
        return Ok(Line::Done);
    }
    Ok(Line::Frame {
        text,
        tool_calls,
        finished,
    })
}

fn apply_delta(calls: &mut Vec<ToolCall>, delta: ToolDelta) {
    while calls.len() <= delta.index {
        calls.push(ToolCall {
            id: String::new(),
            name: String::new(),
            arguments: String::new(),
        });
    }
    let call = &mut calls[delta.index];
    if let Some(id) = delta.id.filter(|value| !value.is_empty()) {
        call.id = id;
    }
    if let Some(name) = delta.name {
        call.name.push_str(&name);
    }
    if let Some(arguments) = delta.arguments {
        call.arguments.push_str(&arguments);
    }
}

fn error_text(error: &Value) -> String {
    error
        .as_str()
        .map(str::to_string)
        .or_else(|| {
            error
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default()
}

/// Maps an HTTP failure to a contract error class.
///
/// The body is only inspected for well-known phrases; its text never leaves this
/// function.
fn classify_failure(status: u16, retry_after_ms: Option<u64>, body: &str) -> ProviderError {
    match status {
        401 | 403 => ProviderError::Auth,
        429 => ProviderError::RateLimited(retry_after_ms),
        408 | 500..=599 => ProviderError::Unavailable,
        400 | 404 | 413 | 422 => classify_message(body),
        // 3xx: redirects are disabled on purpose.
        _ => ProviderError::Unavailable,
    }
}

fn classify_message(message: &str) -> ProviderError {
    let lowered = message.to_ascii_lowercase();
    const CONTEXT_HINTS: [&str; 6] = [
        "context length",
        "context_length",
        "too many tokens",
        "maximum context",
        "prompt is too long",
        "context window",
    ];
    if CONTEXT_HINTS.iter().any(|hint| lowered.contains(hint)) {
        return ProviderError::ContextTooLarge;
    }
    if lowered.contains("rate limit") || lowered.contains("too many requests") {
        return ProviderError::RateLimited(None);
    }
    ProviderError::Refused
}

async fn read_limited(response: reqwest::Response) -> String {
    let mut collected: Vec<u8> = Vec::new();
    let mut chunks = response.bytes_stream();
    while let Some(Ok(chunk)) = chunks.next().await {
        let room = MAX_ERROR_BODY.saturating_sub(collected.len());
        if room == 0 {
            break;
        }
        collected.extend_from_slice(&chunk[..chunk.len().min(room)]);
    }
    String::from_utf8_lossy(&collected).into_owned()
}

fn join(base: &str, path: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Reads a complete request (headers plus `Content-Length` body).
    ///
    /// The body must be consumed before responding: closing the socket while the
    /// client is still writing turns the test into a connection reset instead of
    /// a streaming response.
    async fn read_request(socket: &mut tokio::net::TcpStream) {
        let mut buffer: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let read = socket.read(&mut chunk).await.unwrap_or(0);
            if read == 0 {
                return;
            }
            buffer.extend_from_slice(&chunk[..read]);
            let Some(head_end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") else {
                continue;
            };
            let headers = String::from_utf8_lossy(&buffer[..head_end]).to_ascii_lowercase();
            let content_length = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if buffer.len() >= head_end + 4 + content_length {
                return;
            }
        }
    }

    /// Serves exactly one HTTP/1.1 response with `Connection: close`.
    ///
    /// A canned server keeps the parser and the error mapping testable without
    /// network access or a real provider.
    async fn serve(response: Vec<u8>) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            read_request(&mut socket).await;
            let _ = socket.write_all(&response).await;
            let _ = socket.shutdown().await;
        });
        (format!("http://{address}"), handle)
    }

    fn http_ok(content_type: &str, body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n{body}"
        )
        .into_bytes()
    }

    fn http_status(status: &str, retry_after: Option<&str>, body: &str) -> Vec<u8> {
        let retry = retry_after
            .map(|value| format!("Retry-After: {value}\r\n"))
            .unwrap_or_default();
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{retry}Connection: close\r\n\r\n{body}"
        )
        .into_bytes()
    }

    fn request(base_url: &str, provider: LlmProviderKind) -> LlmRequest {
        LlmRequest {
            provider,
            base_url: base_url.to_string(),
            model: "test-model".to_string(),
            api_key: Some(Zeroizing::new("test-key".to_string())),
            messages: vec![ChatTurn::user("hi")],
            tools: Vec::new(),
        }
    }

    #[tokio::test]
    async fn openai_sse_deltas_are_streamed_in_order() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"你\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"好\"}}]}\n\n",
            "data: [DONE]\n\n",
        );
        let (base, server) = serve(http_ok("text/event-stream", body)).await;
        let mut text = String::new();
        let outcome = stream(
            &request(&base, LlmProviderKind::OpenaiCompatible),
            |delta| {
                text.push_str(delta);
                true
            },
        )
        .await;
        server.await.expect("server");
        assert_eq!(outcome.expect("completion").text, "你好");
        assert_eq!(text, "你好");
    }

    #[tokio::test]
    async fn ollama_ndjson_deltas_are_streamed_in_order() {
        let body = concat!(
            "{\"message\":{\"role\":\"assistant\",\"content\":\"第一\"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"段\"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true}\n",
        );
        let (base, server) = serve(http_ok("application/x-ndjson", body)).await;
        let mut text = String::new();
        let outcome = stream(&request(&base, LlmProviderKind::Ollama), |delta| {
            text.push_str(delta);
            true
        })
        .await;
        server.await.expect("server");
        assert_eq!(outcome.expect("completion").text, "第一段");
        assert_eq!(text, "第一段");
    }

    #[tokio::test]
    async fn openai_tool_call_deltas_are_accumulated() {
        let first = json!({
            "choices": [{
                "delta": {
                    "tool_calls": [{
                        "index": 0,
                        "id": "call_1",
                        "function": { "name": "exec_command", "arguments": "{\"command\":" }
                    }]
                }
            }]
        });
        let second = json!({
            "choices": [{
                "delta": {
                    "tool_calls": [{
                        "index": 0,
                        "function": { "arguments": "\"uptime\"}" }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        });
        let body = format!("data: {first}\n\ndata: {second}\n\ndata: [DONE]\n\n");
        let (base, server) = serve(http_ok("text/event-stream", &body)).await;
        let outcome = stream(&request(&base, LlmProviderKind::OpenaiCompatible), |_| true).await;
        server.await.expect("server");
        let completion = outcome.expect("completion");
        assert_eq!(completion.tool_calls.len(), 1);
        assert_eq!(completion.tool_calls[0].id, "call_1");
        assert_eq!(completion.tool_calls[0].name, "exec_command");
        assert_eq!(
            completion.tool_calls[0].arguments,
            "{\"command\":\"uptime\"}"
        );
    }

    #[tokio::test]
    async fn ollama_tool_calls_are_returned_as_json_arguments() {
        let body = concat!(
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"tool_calls\":[{\"function\":{\"name\":\"exec_command\",\"arguments\":{\"command\":\"uptime\"}}}]},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true}\n",
        );
        let (base, server) = serve(http_ok("application/x-ndjson", body)).await;
        let outcome = stream(&request(&base, LlmProviderKind::Ollama), |_| true).await;
        server.await.expect("server");
        let completion = outcome.expect("completion");
        assert_eq!(completion.tool_calls.len(), 1);
        assert_eq!(completion.tool_calls[0].name, "exec_command");
        assert_eq!(
            completion.tool_calls[0].arguments,
            "{\"command\":\"uptime\"}"
        );
    }

    #[tokio::test]
    async fn authentication_failures_are_classified_without_echoing_the_body() {
        let (base, server) = serve(http_status(
            "401 Unauthorized",
            None,
            "{\"error\":{\"message\":\"invalid api key sk-secret\"}}",
        ))
        .await;
        let outcome = stream(&request(&base, LlmProviderKind::OpenaiCompatible), |_| true).await;
        server.await.expect("server");
        assert_eq!(outcome, Err(ProviderError::Auth));
        // The error type carries no body text at all.
        assert_eq!(format!("{:?}", outcome.unwrap_err()), "Auth");
    }

    #[tokio::test]
    async fn rate_limits_keep_the_retry_after_hint() {
        let (base, server) = serve(http_status(
            "429 Too Many Requests",
            Some("7"),
            "{\"error\":\"slow down\"}",
        ))
        .await;
        let outcome = stream(&request(&base, LlmProviderKind::OpenaiCompatible), |_| true).await;
        server.await.expect("server");
        assert_eq!(outcome, Err(ProviderError::RateLimited(Some(7000))));
    }

    #[tokio::test]
    async fn context_overflow_is_recognised_from_the_error_body() {
        let (base, server) = serve(http_status(
            "400 Bad Request",
            None,
            "{\"error\":{\"message\":\"This model's maximum context length is 8192 tokens\"}}",
        ))
        .await;
        let outcome = stream(&request(&base, LlmProviderKind::OpenaiCompatible), |_| true).await;
        server.await.expect("server");
        assert_eq!(outcome, Err(ProviderError::ContextTooLarge));
    }

    #[tokio::test]
    async fn a_rejecting_sink_stops_the_stream_as_cancelled() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"b\"}}]}\n\n",
            "data: [DONE]\n\n",
        );
        let (base, server) = serve(http_ok("text/event-stream", body)).await;
        let mut seen = 0;
        let outcome = stream(&request(&base, LlmProviderKind::OpenaiCompatible), |_| {
            seen += 1;
            false
        })
        .await;
        server.await.expect("server");
        assert_eq!(outcome, Err(ProviderError::Cancelled));
        assert_eq!(seen, 1);
    }

    #[test]
    fn base_urls_are_joined_without_double_slashes() {
        assert_eq!(
            join("https://x.test/v1", "chat/completions"),
            "https://x.test/v1/chat/completions"
        );
        assert_eq!(
            join("http://127.0.0.1:11434/", "api/chat"),
            "http://127.0.0.1:11434/api/chat"
        );
    }

    #[test]
    fn malformed_frames_are_provider_failures_not_panics() {
        assert_eq!(
            parse_line(true, "data: not-json").err(),
            Some(ProviderError::Unavailable)
        );
        assert_eq!(
            parse_line(false, "{\"done\":true").err(),
            Some(ProviderError::Unavailable)
        );
    }

    #[test]
    fn tool_turns_use_the_wire_format_each_provider_expects() {
        let turn = ChatTurn::tool("call_1", "exec_command", "ok");
        let openai = message_value(&turn, true);
        assert_eq!(openai["role"], "tool");
        assert_eq!(openai["tool_call_id"], "call_1");

        let ollama = message_value(&turn, false);
        assert_eq!(ollama["role"], "tool");
        assert_eq!(ollama["tool_name"], "exec_command");
    }

    #[tokio::test]
    async fn probe_reports_latency_and_redacts_the_reply() {
        let body = concat!(
            "{\"message\":{\"role\":\"assistant\",\"content\":\"OK password=hunter2\"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true}\n",
        );
        let (base, server) = serve(http_ok("application/x-ndjson", body)).await;
        let result = probe(
            LlmProviderKind::Ollama,
            &base,
            "test-model",
            Some(Zeroizing::new("test-key".to_string())),
        )
        .await
        .expect("probe");
        server.await.expect("server");

        assert!(result.reply_preview.contains("OK"));
        // The self-test result is display text: credentials must not survive.
        assert!(!result.reply_preview.contains("hunter2"));
        assert!(result.reply_preview.contains("<redacted>"));
        // Latency is measured, but its exact value is not asserted.
        let _ = result.latency_ms;
    }

    #[tokio::test]
    async fn probe_preview_is_capped_and_stops_a_long_reply() {
        // CJK text survives redaction (it is not an alnum run), so the cap is
        // exercised on the preview itself. The third frame must never be needed.
        let chunk = "长".repeat(1000);
        let body = format!(
            "{{\"message\":{{\"role\":\"assistant\",\"content\":\"{chunk}\"}},\"done\":false}}\n\
             {{\"message\":{{\"role\":\"assistant\",\"content\":\"{chunk}\"}},\"done\":false}}\n\
             {{\"message\":{{\"role\":\"assistant\",\"content\":\"tail\"}},\"done\":true}}\n"
        );
        let (base, server) = serve(http_ok("application/x-ndjson", &body)).await;
        let result = probe(LlmProviderKind::Ollama, &base, "test-model", None)
            .await
            .expect("probe");
        let _ = server.await;

        assert!(result.reply_preview.ends_with('…'));
        assert!(result.reply_preview.len() <= PROBE_PREVIEW_BYTES);
        assert!(!result.reply_preview.contains("tail"));
    }

    #[tokio::test]
    async fn probe_maps_provider_auth_failure() {
        let (base, server) = serve(http_status("401 Unauthorized", None, "{}")).await;
        let outcome = probe(
            LlmProviderKind::OpenaiCompatible,
            &base,
            "test-model",
            Some(Zeroizing::new("test-key".to_string())),
        )
        .await;
        server.await.expect("server");
        assert_eq!(outcome.err(), Some(ProviderError::Auth));
    }

    // --- v1.5: model discovery ----------------------------------------------

    #[tokio::test]
    async fn openai_model_ids_are_read_from_data() {
        let body = r#"{"data":[{"id":"gpt-4o-mini","object":"model"},{"id":"gpt-4o"}]}"#;
        let (base, server) = serve(http_ok("application/json", body)).await;
        let models = list_models(
            LlmProviderKind::OpenaiCompatible,
            &base,
            Some(Zeroizing::new("test-key".to_string())),
        )
        .await
        .expect("list")
        .expect("shape");
        server.await.expect("server");
        assert_eq!(
            models,
            vec!["gpt-4o-mini".to_string(), "gpt-4o".to_string()]
        );
    }

    #[tokio::test]
    async fn ollama_model_names_are_read_from_models() {
        let body = r#"{"models":[{"name":"qwen2.5-coder:7b"}]}"#;
        let (base, server) = serve(http_ok("application/json", body)).await;
        let models = list_models(LlmProviderKind::Ollama, &base, None)
            .await
            .expect("list")
            .expect("shape");
        server.await.expect("server");
        assert_eq!(models, vec!["qwen2.5-coder:7b".to_string()]);
    }

    #[tokio::test]
    async fn an_empty_list_is_a_real_answer_but_a_bad_shape_is_not() {
        let (base, server) = serve(http_ok("application/json", r#"{"models":[]}"#)).await;
        let models = list_models(LlmProviderKind::Ollama, &base, None)
            .await
            .expect("list");
        server.await.expect("server");
        assert_eq!(models.as_deref(), Some(&[][..]));

        // Entries present but no usable identifier: not an empty catalogue.
        let (base, server) = serve(http_ok("application/json", r#"{"models":[{"x":1}]}"#)).await;
        let models = list_models(LlmProviderKind::Ollama, &base, None)
            .await
            .expect("list");
        server.await.expect("server");
        assert_eq!(models, None);
    }

    #[tokio::test]
    async fn model_discovery_maps_auth_failure_without_a_key() {
        // The OpenAI-compatible branch refuses to call at all without a key. The
        // request never reaches a socket, so no server is started here: awaiting a
        // canned listener would block forever, which is exactly what a past
        // version of this test did.
        let outcome = list_models(
            LlmProviderKind::OpenaiCompatible,
            "http://127.0.0.1:1",
            None,
        )
        .await;
        assert_eq!(outcome.err(), Some(ProviderError::Auth));
    }

    #[tokio::test]
    async fn model_discovery_classifies_http_errors() {
        let (base, server) = serve(http_status("401 Unauthorized", None, "{}")).await;
        let outcome = list_models(
            LlmProviderKind::OpenaiCompatible,
            &base,
            Some(Zeroizing::new("test-key".to_string())),
        )
        .await;
        server.await.expect("server");
        assert_eq!(outcome.err(), Some(ProviderError::Auth));
    }
}
