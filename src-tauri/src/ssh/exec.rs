//! Non-interactive command execution on a live SSH session.
//!
//! This is **not** an IPC surface. Only the AI run loop calls it, and only after
//! the proposal it came from has an approval result and a fail-closed audit
//! `started` row. The frontend has no command that reaches this module.
//!
//! Failure policy:
//! - a missing or disconnected session is `notConnected`, never a silent retry;
//! - output is capped at 64 KiB and control characters are removed before the
//!   text leaves this module;
//! - the channel is closed when the deadline expires, so a hung remote command
//!   cannot pin the run forever.

use std::sync::Arc;
use std::time::{Duration, Instant};

use russh::ChannelMsg;

use crate::error::{CommandError, ErrorCode};
use crate::ssh::SessionRegistry;
use crate::types::sessions::SessionState;

/// One command may run this long before the channel is closed.
pub const EXEC_TIMEOUT: Duration = Duration::from_secs(60);
/// Combined stdout + stderr kept for one tool result (`contract.md` §10.5).
pub const MAX_OUTPUT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    /// True when stdout + stderr exceeded [`MAX_OUTPUT_BYTES`].
    pub truncated: bool,
    pub duration_ms: u32,
}

/// Runs one command on an already-approved live session.
///
/// The caller must have checked the proposal, approval result, policy hash and
/// audit key immediately before calling this. This function only re-checks that
/// the session is still connected.
pub async fn run(
    sessions: &std::sync::Mutex<SessionRegistry>,
    session_id: &str,
    command: &str,
) -> Result<ExecOutput, CommandError> {
    let handle = {
        let registry = sessions
            .lock()
            .map_err(|_| CommandError::internal("会话状态当前不可用。"))?;
        let session = registry.get(session_id).ok_or_else(|| {
            CommandError::new(ErrorCode::NotConnected, "SSH 会话已关闭，命令未执行。")
        })?;
        if session.state != SessionState::Connected {
            return Err(CommandError::new(
                ErrorCode::NotConnected,
                "SSH 会话已断开，命令未执行。",
            ));
        }
        Arc::clone(&session.handle)
    };

    let mut channel = {
        let handle = handle.lock().await;
        handle.channel_open_session().await.map_err(|_| {
            CommandError::new(ErrorCode::Unavailable, "无法打开远端执行通道，命令未执行。")
        })?
    };

    if channel
        .exec(true, command.as_bytes().to_vec())
        .await
        .is_err()
    {
        let _ = channel.close().await;
        return Err(CommandError::new(
            ErrorCode::Unavailable,
            "远端拒绝执行请求，命令未执行。",
        ));
    }

    let started = Instant::now();
    let mut stdout: Vec<u8> = Vec::new();
    let mut stderr: Vec<u8> = Vec::new();
    let mut total = 0usize;
    let mut truncated = false;
    let mut exit_code: Option<i32> = None;

    let read = async {
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Data { data }) => {
                    append_limited(&mut stdout, &data, &mut total, &mut truncated);
                }
                Some(ChannelMsg::ExtendedData { data, ext: 1 }) => {
                    append_limited(&mut stderr, &data, &mut total, &mut truncated);
                }
                Some(ChannelMsg::ExitStatus { exit_status }) => {
                    exit_code = Some(i32::try_from(exit_status).unwrap_or(i32::MAX));
                }
                Some(ChannelMsg::ExitSignal { .. }) => {
                    // The remote side reports a signal instead of a status. Keep
                    // the output; `exitCode` stays null rather than inventing one.
                }
                Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => break,
                // Open/window/request messages are irrelevant for an exec channel.
                Some(_) => {}
            }
        }
    };

    match tokio::time::timeout(EXEC_TIMEOUT, read).await {
        Ok(()) => {}
        Err(_) => {
            let _ = channel.close().await;
            return Err(CommandError::new(
                ErrorCode::Timeout,
                "远端命令执行超时，通道已关闭。",
            ));
        }
    }

    Ok(ExecOutput {
        stdout: clean(&stdout),
        stderr: clean(&stderr),
        exit_code,
        truncated,
        duration_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
    })
}

fn append_limited(target: &mut Vec<u8>, data: &[u8], total: &mut usize, truncated: &mut bool) {
    let room = MAX_OUTPUT_BYTES.saturating_sub(*total);
    if data.len() > room {
        *truncated = true;
    }
    let take = data.len().min(room);
    target.extend_from_slice(&data[..take]);
    *total += take;
}

fn clean(bytes: &[u8]) -> String {
    crate::audit::redact::strip_control_characters(&String::from_utf8_lossy(bytes))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::types::hosts::AuthKind;
    use crate::types::sessions::{SessionInfo, SessionState};

    #[test]
    fn output_is_capped_and_marked_truncated() {
        let mut target = Vec::new();
        let mut total = 0;
        let mut truncated = false;
        append_limited(
            &mut target,
            &[b'a'; MAX_OUTPUT_BYTES + 10],
            &mut total,
            &mut truncated,
        );
        assert_eq!(target.len(), MAX_OUTPUT_BYTES);
        assert!(truncated);
    }

    #[test]
    fn control_characters_are_removed_but_newlines_and_tabs_survive() {
        let cleaned = clean(b"a\0b\x1b[31mc\n\tz");
        assert_eq!(cleaned, "ab[31mc\n\tz");
    }

    #[tokio::test]
    async fn a_missing_session_is_not_connected() {
        let registry = std::sync::Mutex::new(SessionRegistry::new());
        let error = run(&registry, "missing", "uptime")
            .await
            .expect_err("missing session");
        assert_eq!(error.code, ErrorCode::NotConnected);
    }

    // --- real transport -----------------------------------------------------

    use russh::keys::{Algorithm, PrivateKey};
    use russh::server::Msg;
    use russh::server::Server as _;
    use russh::server::Session as ServerSession;

    /// Minimal in-process SSH server: accepts any password and answers `exec`.
    struct ExecServer;

    impl russh::server::Handler for ExecServer {
        type Error = russh::Error;

        async fn auth_password(
            &mut self,
            _user: &str,
            _password: &str,
        ) -> Result<russh::server::Auth, Self::Error> {
            Ok(russh::server::Auth::Accept)
        }

        async fn channel_open_session(
            &mut self,
            _channel: russh::Channel<Msg>,
            reply: russh::server::ChannelOpenHandle,
            _session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            reply.accept().await;
            Ok(())
        }

        async fn exec_request(
            &mut self,
            channel: russh::ChannelId,
            data: &[u8],
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            let command = String::from_utf8_lossy(data).to_string();
            let _ = session.channel_success(channel);
            let _ = session.data(channel, format!("executed: {command}\n").into_bytes());
            if command.contains("warn") {
                let _ = session.extended_data(channel, 1, b"warn-line\n".to_vec());
            }
            // A non-zero status proves the exit code survives the channel; only
            // commands that ask for it fail, so success-path tests stay green.
            let status = if command.contains("fail") { 7 } else { 0 };
            let _ = session.exit_status_request(channel, status);
            let _ = session.eof(channel);
            let _ = session.close(channel);
            Ok(())
        }
    }

    struct TestServer;

    impl russh::server::Server for TestServer {
        type Handler = ExecServer;
        fn new_client(&mut self, _peer: Option<std::net::SocketAddr>) -> ExecServer {
            ExecServer
        }
    }

    pub(crate) async fn start_server() -> u16 {
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).expect("host key");
        let config = Arc::new(russh::server::Config {
            keys: vec![key],
            auth_rejection_time: Duration::from_millis(10),
            ..Default::default()
        });
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind");
        let port = listener.local_addr().expect("address").port();
        tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    return;
                };
                let config = Arc::clone(&config);
                tokio::spawn(async move {
                    if let Err(error) =
                        russh::server::run_stream(config, socket, TestServer.new_client(None)).await
                    {
                        eprintln!("test ssh server stream failed: {error:?}");
                    }
                });
            }
        });
        port
    }

    /// Connects a real client to the in-process server and registers the session.
    pub(crate) async fn registry_with_session(port: u16) -> Arc<std::sync::Mutex<SessionRegistry>> {
        // The real flow always pins a fingerprint: `connect_authenticated` with
        // `pinned: None` is only for hosts whose key was just observed, and the
        // handler rejects an unpinned handshake by design.
        let observed = crate::ssh::probe("127.0.0.1", port).await;
        let crate::ssh::ProbeResult::KeyObserved(key) = observed else {
            panic!("probe did not observe a host key");
        };
        let (handle, fingerprint) = crate::ssh::connect_authenticated(
            "127.0.0.1",
            port,
            "tester",
            AuthKind::Password,
            None,
            Some("secret"),
            Some(&key.fingerprint_sha256),
        )
        .await
        .expect("connect");

        let mut registry = SessionRegistry::new();
        registry.insert_session(crate::ssh::Session {
            info: SessionInfo {
                session_id: "session-1".to_string(),
                host_id: "host-1".to_string(),
                host: "127.0.0.1".to_string(),
                port,
                username: "tester".to_string(),
                fingerprint_sha256: Some(fingerprint),
                connected_at: crate::storage::now_rfc3339_millis(),
            },
            handle: Arc::new(tokio::sync::Mutex::new(handle)),
            state: SessionState::Connected,
            host_id: "host-1".to_string(),
            host: "127.0.0.1".to_string(),
            port,
            username: "tester".to_string(),
            auth_kind: AuthKind::Password,
            key_path: None,
        });
        std::sync::Mutex::new(registry).into()
    }

    #[tokio::test]
    async fn exec_runs_on_a_live_session_and_captures_both_streams() {
        let port = start_server().await;
        let registry = registry_with_session(port).await;

        let output = run(&registry, "session-1", "echo hi && warn && fail")
            .await
            .expect("exec");
        assert_eq!(output.exit_code, Some(7), "exit code must survive");
        assert!(output.stdout.contains("executed: echo hi && warn && fail"));
        assert!(output.stderr.contains("warn-line"));
        assert!(!output.truncated);
    }
}
