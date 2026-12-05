import type { HostSummary } from "../../bindings";
import Icon from "../common/Icon";
import { authLabels, connectionLabels } from "../../lib/host-copy";
import { redactForDisplay } from "../../lib/redaction";

function text(value: string | null | undefined, fallback = "未提供"): string {
  const trimmed = value?.trim();
  return trimmed ? redactForDisplay(trimmed) : fallback;
}

function formatDate(value: string | null): string {
  if (!value) return "从未连接";
  const parsed = new Date(value);
  return Number.isFinite(parsed.getTime()) ? parsed.toLocaleString("zh-CN", { hour12: false }) : "时间未知";
}

function credentialLabel(host: HostSummary): string {
  if (!host.credential.configured) return "未配置";
  return host.credential.persisted ? "已保存到系统钥匙串" : "仅本次进程内";
}

function shortFingerprint(fingerprint: string): string {
  return fingerprint.length > 34 ? `${fingerprint.slice(0, 34)}…` : fingerprint;
}

type Props = {
  host: HostSummary;
  busy: boolean;
  loadingDetail: boolean;
  onEdit: () => void;
  onDelete: () => void;
  /** Removes the stored credential from memory and the OS keychain. */
  onClearCredential: () => void;
  /** Closes the backend session; the host and its credentials are kept. */
  onCloseSession: () => void;
  /** Opens the workspace for this host. Credentials are still entered there. */
  onConnect: () => void;
};

/**
 * Presentational host card.
 *
 * "连接" only navigates to the workspace; it does not authenticate and holds no
 * secret. The workspace owns the connect handshake and the host-key challenge.
 */
export default function HostCard({ host, busy, loadingDetail, onEdit, onDelete, onClearCredential, onCloseSession, onConnect }: Props) {
  const label = text(host.label);
  const connected = host.connection.state === "connected";
  const hasSession =
    (connected || host.connection.state === "disconnected") && Boolean(host.connection.sessionId);

  return (
    <article className={`host-card host-card-${host.connection.state}`} aria-label={`主机 ${label}`}>
      <header className="host-card-header">
        <div className="host-identity">
          <h3>{label}</h3>
          <p className="host-address">
            {text(host.username)}@{text(host.host)}:{host.port}
          </p>
        </div>
        <span className={`connection-badge connection-${host.connection.state}`}>
          <span className="connection-dot" aria-hidden="true" />
          {connectionLabels[host.connection.state]}
        </span>
      </header>

      <dl className="host-facts">
        <div>
          <dt>认证</dt>
          <dd>
            <Icon name={host.authKind === "privateKey" ? "key" : "shield"} size={13} />
            {authLabels[host.authKind]}
          </dd>
        </div>
        <div>
          <dt>凭据</dt>
          <dd className={host.credential.configured ? "host-fact-ok" : undefined}>{credentialLabel(host)}</dd>
        </div>
        <div>
          <dt>主机指纹</dt>
          <dd className="mono" title={host.knownHostFingerprint ?? undefined}>
            {host.knownHostFingerprint ? shortFingerprint(host.knownHostFingerprint) : "首次连接时确认"}
          </dd>
        </div>
        <div>
          <dt>最近连接</dt>
          <dd>{formatDate(host.lastConnectedAt)}</dd>
        </div>
      </dl>

      {host.connection.state === "failed" && host.connection.errorCode && (
        <p className="host-connection-error" role="status">
          上次连接失败，错误码：{host.connection.errorCode}。本卡片不会自动重试。
        </p>
      )}

      <footer className="host-actions">
        <button type="button" className="primary-button small" disabled={busy} onClick={onConnect}>
          <Icon name={connected ? "chevronRight" : "link"} size={13} />
          {connected ? "进入工作区" : "连接"}
        </button>

        <div className="host-actions-secondary">
          {hasSession && (
            <button type="button" className="quiet-button small" disabled={busy} onClick={onCloseSession}>
              <Icon name="unlink" size={13} />
              {connected ? "断开" : "关闭会话"}
            </button>
          )}
          <button type="button" className="quiet-button small" disabled={busy || loadingDetail} onClick={onEdit}>
            <Icon name="pencil" size={13} />
            {loadingDetail ? "读取中…" : "编辑"}
          </button>
          {host.credential.configured && (
            <button type="button" className="quiet-button small" disabled={busy} onClick={onClearCredential}>
              <Icon name="key" size={13} />
              清除凭据
            </button>
          )}
          <button type="button" className="quiet-button danger small" disabled={busy} onClick={onDelete}>
            <Icon name="trash" size={13} />
            删除
          </button>
        </div>
      </footer>

      <p className="host-actions-note">凭据在工作区输入；清除不会删除主机</p>
    </article>
  );
}
