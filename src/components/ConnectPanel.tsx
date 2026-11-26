import type { FormEvent } from "react";
import type { CommandError } from "../lib/api";

export type ConnectForm = {
  host: string;
  port: string;
  username: string;
  authType: "password" | "privateKey";
  password: string;
  keyPath: string;
  passphrase: string;
};

export const emptyConnectForm: ConnectForm = {
  host: "localhost",
  port: "22",
  username: "",
  authType: "password",
  password: "",
  keyPath: "",
  passphrase: "",
};

type Props = {
  form: ConnectForm;
  busy: boolean;
  hostKeyPrompt: CommandError | null;
  onChange: (patch: Partial<ConnectForm>) => void;
  onSubmit: () => void;
  onTrustHostKey: () => void;
  onDismissHostKey: () => void;
};

export default function ConnectPanel({
  form,
  busy,
  hostKeyPrompt,
  onChange,
  onSubmit,
  onTrustHostKey,
  onDismissHostKey,
}: Props) {
  const submit = (event: FormEvent) => {
    event.preventDefault();
    onSubmit();
  };

  return (
    <form className="connect-panel" onSubmit={submit}>
      <div className="section-label">新建连接</div>

      <div className="field-row">
        <label className="field field-grow">
          <span>主机</span>
          <input
            value={form.host}
            onChange={(e) => onChange({ host: e.target.value })}
            placeholder="10.0.0.10 或 example.com"
            autoComplete="off"
            spellCheck={false}
          />
        </label>
        <label className="field field-port">
          <span>端口</span>
          <input
            value={form.port}
            onChange={(e) => onChange({ port: e.target.value.replace(/[^\d]/g, "") })}
            inputMode="numeric"
            placeholder="22"
          />
        </label>
      </div>

      <label className="field">
        <span>用户名</span>
        <input
          value={form.username}
          onChange={(e) => onChange({ username: e.target.value })}
          placeholder="root"
          autoComplete="username"
          spellCheck={false}
        />
      </label>

      <div className="auth-tabs" role="tablist" aria-label="认证方式">
        <button
          type="button"
          role="tab"
          aria-selected={form.authType === "password"}
          className={form.authType === "password" ? "active" : ""}
          onClick={() => onChange({ authType: "password" })}
        >
          密码
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={form.authType === "privateKey"}
          className={form.authType === "privateKey" ? "active" : ""}
          onClick={() => onChange({ authType: "privateKey" })}
        >
          私钥
        </button>
      </div>

      {form.authType === "password" ? (
        <label className="field">
          <span>密码</span>
          <input
            type="password"
            value={form.password}
            onChange={(e) => onChange({ password: e.target.value })}
            placeholder="不会保存到磁盘"
            autoComplete="current-password"
          />
        </label>
      ) : (
        <>
          <label className="field">
            <span>私钥路径</span>
            <input
              value={form.keyPath}
              onChange={(e) => onChange({ keyPath: e.target.value })}
              placeholder="C:\Users\you\.ssh\id_ed25519"
              spellCheck={false}
            />
          </label>
          <label className="field">
            <span>私钥口令（可选）</span>
            <input
              type="password"
              value={form.passphrase}
              onChange={(e) => onChange({ passphrase: e.target.value })}
              placeholder="没有口令就留空"
              autoComplete="off"
            />
          </label>
        </>
      )}

      <button className="primary-button" type="submit" disabled={busy}>
        {busy ? "连接中…" : "连接"}
      </button>

      {hostKeyPrompt && (
        <div className="hostkey-card" role="alert">
          <div className="hostkey-title">
            {hostKeyPrompt.code === "hostKeyChanged" ? "主机密钥已变化" : "未知主机密钥"}
          </div>
          <p>{hostKeyPrompt.message}</p>
          <div className="fingerprint">{hostKeyPrompt.fingerprint ?? "无指纹"}</div>
          {hostKeyPrompt.hostKey && (
            <details>
              <summary>查看完整公钥</summary>
              <pre>{hostKeyPrompt.hostKey}</pre>
            </details>
          )}
          <div className="hostkey-actions">
            {hostKeyPrompt.code === "unknownHostKey" && (
              <button type="button" className="primary-button small" onClick={onTrustHostKey}>
                信任并写入 known_hosts
              </button>
            )}
            <button type="button" className="ghost-button small" onClick={onDismissHostKey}>
              取消
            </button>
          </div>
        </div>
      )}
    </form>
  );
}
