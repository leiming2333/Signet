use std::future::Future;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use russh::client::{self, Handle};
use russh::keys::{self, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate};
use serde::Deserialize;
use tokio::time::timeout;
use tracing::warn;

use crate::legacy::error::CommandError;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectRequest {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: AuthRequest,
    #[serde(default)]
    pub trust_unknown_host: bool,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AuthRequest {
    Password {
        password: String,
    },
    #[serde(rename_all = "camelCase")]
    PrivateKey {
        key_path: String,
        passphrase: Option<String>,
    },
}

#[derive(Debug, Clone)]
enum HostKeyRejection {
    Unknown(PublicKey),
    Changed(PublicKey),
}

/// russh client handler. It owns the host-key policy: known hosts pass,
/// unknown hosts are reported to the frontend for explicit confirmation,
/// and changed keys are never auto-trusted.
pub struct ClientHandler {
    host: String,
    port: u16,
    trust_unknown_host: bool,
    rejection: Arc<StdMutex<Option<HostKeyRejection>>>,
    accepted_key: Arc<StdMutex<Option<PublicKey>>>,
}

impl ClientHandler {
    fn accept(&self, key: PublicKey) {
        if let Ok(mut slot) = self.accepted_key.lock() {
            *slot = Some(key);
        }
    }

    fn reject(&self, rejection: HostKeyRejection) {
        if let Ok(mut slot) = self.rejection.lock() {
            *slot = Some(rejection);
        }
    }

    fn handle_unknown(&self, key: PublicKey) -> bool {
        if self.trust_unknown_host {
            if let Err(err) = keys::learn_known_hosts(&self.host, self.port, &key) {
                warn!(
                    host = %self.host,
                    port = self.port,
                    error = %err,
                    "could not write host key to known_hosts"
                );
            }
            self.accept(key);
            true
        } else {
            self.reject(HostKeyRejection::Unknown(key));
            false
        }
    }
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let key = server_public_key.public_key();

        match keys::check_known_hosts(&self.host, self.port, &key) {
            Ok(true) => {
                self.accept(key);
                Ok(true)
            }
            Ok(false) => Ok(self.handle_unknown(key)),
            Err(keys::Error::KeyChanged { line }) => {
                warn!(
                    host = %self.host,
                    port = self.port,
                    line,
                    "SSH host key changed; refusing connection"
                );
                self.reject(HostKeyRejection::Changed(key));
                Ok(false)
            }
            Err(err) => {
                // Missing/unreadable known_hosts should behave like TOFU,
                // not like a key mismatch.
                warn!(
                    host = %self.host,
                    port = self.port,
                    error = %err,
                    "known_hosts unavailable; treating host as unknown"
                );
                Ok(self.handle_unknown(key))
            }
        }
    }
}

pub struct Connected {
    pub session: Handle<ClientHandler>,
    pub fingerprint: String,
    pub host_key: String,
}

pub async fn connect(request: &ConnectRequest) -> Result<Connected, CommandError> {
    ensure_ssh_dir();

    let rejection = Arc::new(StdMutex::new(None));
    let accepted_key = Arc::new(StdMutex::new(None));

    let handler = ClientHandler {
        host: request.host.clone(),
        port: request.port,
        trust_unknown_host: request.trust_unknown_host,
        rejection: rejection.clone(),
        accepted_key: accepted_key.clone(),
    };

    let config = Arc::new(client::Config {
        inactivity_timeout: Some(Duration::from_secs(600)),
        ..Default::default()
    });

    let mut session = match timeout(
        CONNECT_TIMEOUT,
        client::connect(config, (request.host.as_str(), request.port), handler),
    )
    .await
    {
        Ok(Ok(session)) => session,
        Ok(Err(err)) => {
            if let Some(rejection) = rejection.lock().ok().and_then(|mut slot| slot.take()) {
                return Err(host_key_error(rejection));
            }
            return Err(CommandError::ssh(err));
        }
        Err(_) => return Err(CommandError::timeout("连接 SSH 主机超时")),
    };

    let auth = match &request.auth {
        AuthRequest::Password { password } => {
            with_timeout(
                session.authenticate_password(request.username.as_str(), password.as_str()),
            )
            .await?
        }
        AuthRequest::PrivateKey {
            key_path,
            passphrase,
        } => {
            let key = keys::load_secret_key(key_path, passphrase.as_deref())
                .map_err(|err| CommandError::new("keyError", format!("读取私钥失败: {err}")))?;
            let hash_alg = session
                .best_supported_rsa_hash()
                .await
                .map_err(|err| CommandError::ssh(err))?
                .flatten();
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg);
            with_timeout(session.authenticate_publickey(request.username.as_str(), key)).await?
        }
    };

    if !auth.success() {
        return Err(CommandError::auth_failed());
    }

    let key = accepted_key.lock().ok().and_then(|slot| slot.clone());
    let (fingerprint, host_key) = match key {
        Some(key) => (
            key.fingerprint(Default::default()).to_string(),
            key.to_openssh().unwrap_or_default(),
        ),
        None => (String::new(), String::new()),
    };

    Ok(Connected {
        session,
        fingerprint,
        host_key,
    })
}

async fn with_timeout<F, T>(future: F) -> Result<T, CommandError>
where
    F: Future<Output = Result<T, russh::Error>>,
{
    match timeout(CONNECT_TIMEOUT, future).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) => Err(CommandError::ssh(err)),
        Err(_) => Err(CommandError::timeout("SSH 操作超时")),
    }
}

fn host_key_error(rejection: HostKeyRejection) -> CommandError {
    let (code, message, key) = match rejection {
        HostKeyRejection::Unknown(key) => (
            "unknownHostKey",
            "首次连接该主机，请核对指纹后决定是否信任",
            key,
        ),
        HostKeyRejection::Changed(key) => (
            "hostKeyChanged",
            "主机密钥与 known_hosts 记录不一致，可能存在中间人攻击",
            key,
        ),
    };

    CommandError::host_key(
        code,
        message,
        key.fingerprint(Default::default()).to_string(),
        key.to_openssh().unwrap_or_default(),
    )
}

fn ensure_ssh_dir() {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    if let Some(home) = home {
        let _ = std::fs::create_dir_all(std::path::PathBuf::from(home).join(".ssh"));
    }
}
