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
use serde_json::Value;
use zeroize::Zeroizing;

use crate::types::settings::LlmProvider;

/// One provider-agnostic chat turn. Roles are fixed by the wire formats.
pub struct ChatTurn {
    pub role: &'static str,
    pub content: String,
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
    pub provider: LlmProvider,
    pub base_url: String,
    pub model: String,
    pub api_key: Option<Zeroizing<String>>,
    pub messages: Vec<ChatTurn>,
}

/// A provider must answer within this window before the first byte...
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// ...and keep producing bytes at least this often while streaming.
const READ_TIMEOUT: Duration = Duration::from_secs(120);
/// Error bodies larger than this are not worth reading to classify a failure.
const MAX_ERROR_BODY: usize = 8 * 1024;

/// Streams one completion, calling `sink` for every text delta.
///
/// Returns `Ok(())` when the provider signalled the end of the stream. A `false`
/// from `sink` stops the request and returns `ProviderError::Cancelled`.
pub async fn stream(
    request: LlmRequest,
    mut sink: impl FnMut(&str) -> bool,
) -> Result<(), ProviderError> {
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        // No redirects: a provider base URL must answer directly, and following
        // a 30x could hand the bearer token to a different host.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| ProviderError::Unavailable)?;

    let is_openai = request.provider == LlmProvider::OpenaiCompatible;
    let url = if is_openai {
        join(&request.base_url, "chat/completions")
    } else {
        join(&request.base_url, "api/chat")
    };
    let messages: Vec<Value> = request
        .messages
        .iter()
        .map(|turn| serde_json::json!({ "role": turn.role, "content": turn.content }))
        .collect();
    let body = serde_json::json!({
        "model": request.model,
        "messages": messages,
        "stream": true,
    });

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
    let mut done = false;
    while !done {
        let Some(chunk) = chunks.next().await else {
            break;
        };
        let bytes = chunk.map_err(|_| ProviderError::Unavailable)?;
        buffer.extend_from_slice(&bytes);
        while let Some(index) = buffer.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = buffer.drain(..=index).collect();
            let line = String::from_utf8_lossy(&line);
            match parse_line(is_openai, &line)? {
                Line::Delta(text) => {
                    if !text.is_empty() && !sink(&text) {
                        return Err(ProviderError::Cancelled);
                    }
                }
                Line::Done => {
                    done = true;
                    break;
                }
                Line::Ignore => {}
            }
        }
    }

    if !done && !buffer.is_empty() {
        // A provider that closes without a trailing newline still gets its last
        // frame parsed; a truncated JSON frame is treated as a malformed stream.
        let line = String::from_utf8_lossy(&buffer);
        if let Line::Delta(text) = parse_line(is_openai, &line)? {
            if !text.is_empty() && !sink(&text) {
                return Err(ProviderError::Cancelled);
            }
        }
    }

    Ok(())
}

enum Line {
    Delta(String),
    Done,
    Ignore,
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
        let content = choice["delta"]["content"].as_str().unwrap_or_default();
        return Ok(Line::Delta(content.to_string()));
    }

    let frame: Value = serde_json::from_str(line).map_err(|_| ProviderError::Unavailable)?;
    if frame.get("done").and_then(Value::as_bool) == Some(true) {
        return Ok(Line::Done);
    }
    if let Some(error) = frame.get("error") {
        return Err(classify_message(&error_text(error)));
    }
    let content = frame["message"]["content"].as_str().unwrap_or_default();
    Ok(Line::Delta(content.to_string()))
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

    fn request(base_url: &str, provider: LlmProvider) -> LlmRequest {
        LlmRequest {
            provider,
            base_url: base_url.to_string(),
            model: "test-model".to_string(),
            api_key: Some(Zeroizing::new("test-key".to_string())),
            messages: vec![ChatTurn {
                role: "user",
                content: "hi".to_string(),
            }],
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
        let outcome = stream(request(&base, LlmProvider::OpenaiCompatible), |delta| {
            text.push_str(delta);
            true
        })
        .await;
        server.await.expect("server");
        assert_eq!(outcome, Ok(()));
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
        let outcome = stream(request(&base, LlmProvider::Ollama), |delta| {
            text.push_str(delta);
            true
        })
        .await;
        server.await.expect("server");
        assert_eq!(outcome, Ok(()));
        assert_eq!(text, "第一段");
    }

    #[tokio::test]
    async fn authentication_failures_are_classified_without_echoing_the_body() {
        let (base, server) = serve(http_status(
            "401 Unauthorized",
            None,
            "{\"error\":{\"message\":\"invalid api key sk-secret\"}}",
        ))
        .await;
        let outcome = stream(request(&base, LlmProvider::OpenaiCompatible), |_| true).await;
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
        let outcome = stream(request(&base, LlmProvider::OpenaiCompatible), |_| true).await;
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
        let outcome = stream(request(&base, LlmProvider::OpenaiCompatible), |_| true).await;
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
        let outcome = stream(request(&base, LlmProvider::OpenaiCompatible), |_| {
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
}
