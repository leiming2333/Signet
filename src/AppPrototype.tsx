import { useCallback, useState } from "react";

import ConnectPanel, {
  emptyConnectForm,
  type ConnectForm,
} from "./components/ConnectPanel";
import TerminalView from "./components/TerminalView";
import {
  errorMessage,
  isCommandError,
  sshConnect,
  sshDisconnect,
  type CommandError,
} from "./lib/api";

type Connection = {
  sessionId: string;
  host: string;
  username: string;
  fingerprint: string;
};

/**
 * Legacy SSH prototype, preserved for reference only. It is not mounted by
 * `App.tsx` and still uses the removed `ssh_*` commands; do not route to it.
 */
export default function AppPrototype() {
  const [form, setForm] = useState<ConnectForm>(emptyConnectForm);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [hostKey, setHostKey] = useState<CommandError | null>(null);
  const [connection, setConnection] = useState<Connection | null>(null);

  const updateForm = (patch: Partial<ConnectForm>) => {
    setForm((current) => ({ ...current, ...patch }));
    if (hostKey) setHostKey(null);
    if (error) setError(null);
  };

  const connect = async (trustUnknownHost: boolean) => {
    if (!form.host.trim() || !form.username.trim()) {
      setError("请填写主机和用户名");
      return;
    }
    const port = Number(form.port);
    if (!Number.isInteger(port) || port < 1 || port > 65535) {
      setError("端口必须是 1–65535 之间的整数");
      return;
    }
    if (form.authType === "privateKey" && !form.keyPath.trim()) {
      setError("请填写私钥路径");
      return;
    }

    setBusy(true);
    setError(null);
    setHostKey(null);

    try {
      const response = await sshConnect({
        host: form.host.trim(),
        port,
        username: form.username.trim(),
        auth:
          form.authType === "password"
            ? { type: "password", password: form.password }
            : {
                type: "privateKey",
                keyPath: form.keyPath.trim(),
                passphrase: form.passphrase || null,
              },
        trustUnknownHost,
      });

      setConnection({
        sessionId: response.sessionId,
        host: form.host.trim(),
        username: form.username.trim(),
        fingerprint: response.fingerprint,
      });
    } catch (err) {
      if (
        isCommandError(err) &&
        (err.code === "unknownHostKey" || err.code === "hostKeyChanged")
      ) {
        setHostKey(err);
      } else {
        setError(errorMessage(err));
      }
    } finally {
      setBusy(false);
    }
  };

  const handleClosed = useCallback(() => {
    setConnection(null);
  }, []);

  const disconnect = async () => {
    const current = connection;
    if (!current) return;
    setConnection(null);
    try {
      await sshDisconnect(current.sessionId);
    } catch {
      // The backend may already have removed the session.
    }
  };

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <header className="brand">
          <div className="brand-mark">&gt;_</div>
          <div>
            <div className="brand-name">SSHAI</div>
            <div className="brand-sub">SSH + AI workspace</div>
          </div>
        </header>

        {connection ? (
          <section className="session-card">
            <div className="section-label">当前会话</div>
            <div className="session-host">
              <span className="status-dot" />
              {connection.username}@{connection.host}
            </div>
            <dl className="session-meta">
              <div>
                <dt>指纹</dt>
                <dd title={connection.fingerprint}>{shortFingerprint(connection.fingerprint)}</dd>
              </div>
              <div>
                <dt>会话</dt>
                <dd>{connection.sessionId.slice(0, 8)}</dd>
              </div>
            </dl>
            <button type="button" className="ghost-button danger" onClick={() => void disconnect()}>
              断开连接
            </button>
          </section>
        ) : (
          <>
            <ConnectPanel
              form={form}
              busy={busy}
              hostKeyPrompt={hostKey}
              onChange={updateForm}
              onSubmit={() => void connect(false)}
              onTrustHostKey={() => void connect(true)}
              onDismissHostKey={() => setHostKey(null)}
            />
            {error && (
              <div className="alert error" role="alert">
                {error}
              </div>
            )}
          </>
        )}

        <footer className="sidebar-footer">
          <span>russh 0.65</span>
          <span>·</span>
          <span>本地 PTY</span>
        </footer>
      </aside>

      <main className="workspace">
        {connection ? (
          <>
            <div className="tabbar">
              <div className="tab active">
                <span className="tab-dot" />
                {connection.username}@{connection.host}
              </div>
              <div className="tabbar-spacer" />
              <button type="button" className="icon-button" onClick={() => void disconnect()}>
                断开
              </button>
            </div>
            <TerminalView sessionId={connection.sessionId} onClosed={handleClosed} />
          </>
        ) : (
          <div className="empty-state">
            <div className="empty-prompt">&gt;_</div>
            <h1>把终端和 AI 放在同一个工作区</h1>
            <p>
              左侧填写 SSH 连接信息。首次连接需要确认主机指纹，之后会写入
              <code>~/.ssh/known_hosts</code>。
            </p>
            <div className="empty-hints">
              <span>密码 / 私钥认证</span>
              <span>自动 PTY 尺寸同步</span>
              <span>known_hosts 校验</span>
            </div>
          </div>
        )}
      </main>
    </div>
  );
}

function shortFingerprint(fingerprint: string): string {
  if (!fingerprint) return "未记录";
  return fingerprint.length > 28 ? `${fingerprint.slice(0, 28)}…` : fingerprint;
}
