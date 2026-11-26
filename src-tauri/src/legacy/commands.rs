use std::collections::HashMap;

use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::legacy::error::CommandError;
use crate::legacy::ssh::{self, ConnectRequest};

pub struct AppState {
    sessions: Mutex<HashMap<String, SessionEntry>>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
        }
    }
}

struct SessionEntry {
    session: russh::client::Handle<ssh::ClientHandler>,
    shell: Option<russh::ChannelWriteHalf<russh::client::Msg>>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectResponse {
    session_id: String,
    fingerprint: String,
    host_key: String,
}

#[tauri::command]
pub async fn ssh_connect(
    state: State<'_, AppState>,
    request: ConnectRequest,
) -> Result<ConnectResponse, CommandError> {
    let connected = ssh::connect(&request).await?;
    let session_id = Uuid::new_v4().to_string();

    state.sessions.lock().await.insert(
        session_id.clone(),
        SessionEntry {
            session: connected.session,
            shell: None,
        },
    );

    Ok(ConnectResponse {
        session_id,
        fingerprint: connected.fingerprint,
        host_key: connected.host_key,
    })
}

#[tauri::command]
pub async fn ssh_open_shell(
    state: State<'_, AppState>,
    app: AppHandle,
    session_id: String,
    cols: u16,
    rows: u16,
    output: Channel<InvokeResponseBody>,
) -> Result<(), CommandError> {
    let mut sessions = state.sessions.lock().await;
    let entry = sessions
        .get_mut(&session_id)
        .ok_or_else(CommandError::not_connected)?;

    if entry.shell.is_some() {
        return Err(CommandError::new("shellAlreadyOpen", "终端已经打开"));
    }

    let channel = entry
        .session
        .channel_open_session()
        .await
        .map_err(|err| CommandError::ssh(err))?;

    let cols = cols.max(20) as u32;
    let rows = rows.max(5) as u32;

    channel
        .request_pty(true, "xterm-256color", cols, rows, 0, 0, &[])
        .await
        .map_err(|err| CommandError::ssh(err))?;

    channel
        .request_shell(true)
        .await
        .map_err(|err| CommandError::ssh(err))?;

    let (mut read, write) = channel.split();
    entry.shell = Some(write);
    drop(sessions);

    let sid = session_id.clone();
    tokio::spawn(async move {
        while let Some(msg) = read.wait().await {
            let chunk = match msg {
                russh::ChannelMsg::Data { data } => data.to_vec(),
                russh::ChannelMsg::ExtendedData { data, .. } => data.to_vec(),
                russh::ChannelMsg::Eof | russh::ChannelMsg::Close => break,
                _ => continue,
            };

            if output.send(InvokeResponseBody::Raw(chunk)).is_err() {
                break;
            }
        }

        let _ = app.emit("ssh-shell-closed", sid);
    });

    Ok(())
}

#[tauri::command]
pub async fn ssh_write(
    state: State<'_, AppState>,
    session_id: String,
    data: String,
) -> Result<(), CommandError> {
    let mut sessions = state.sessions.lock().await;
    let entry = sessions
        .get_mut(&session_id)
        .ok_or_else(CommandError::not_connected)?;
    let shell = entry
        .shell
        .as_ref()
        .ok_or_else(|| CommandError::new("shellNotOpen", "终端尚未打开"))?;

    shell
        .data_bytes(data.into_bytes())
        .await
        .map_err(|err| CommandError::ssh(err))
}

#[tauri::command]
pub async fn ssh_resize(
    state: State<'_, AppState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), CommandError> {
    let mut sessions = state.sessions.lock().await;
    let entry = sessions
        .get_mut(&session_id)
        .ok_or_else(CommandError::not_connected)?;
    let shell = entry
        .shell
        .as_ref()
        .ok_or_else(|| CommandError::new("shellNotOpen", "终端尚未打开"))?;

    shell
        .window_change(cols.max(20) as u32, rows.max(5) as u32, 0, 0)
        .await
        .map_err(|err| CommandError::ssh(err))
}

#[tauri::command]
pub async fn ssh_disconnect(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<(), CommandError> {
    let mut sessions = state.sessions.lock().await;
    if let Some(mut entry) = sessions.remove(&session_id) {
        if let Some(shell) = entry.shell.take() {
            let _ = shell.close().await;
        }
        let _ = entry
            .session
            .disconnect(russh::Disconnect::ByApplication, "", "zh-CN")
            .await;
    }
    Ok(())
}
