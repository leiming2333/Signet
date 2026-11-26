import type { ConnectionState, HostSummary } from "../../bindings";
import { redactForDisplay } from "../../lib/redaction";

const connectionLabels: Record<ConnectionState, string> = {
  idle: "未连接",
  connecting: "连接中",
  connected: "已连接",
  disconnected: "已断开",
  failed: "连接失败",
};

const authLabels = { password: "密码", privateKey: "私钥" } as const;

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
};

/** Presentational host card. It has no connect action in this phase. */
export default function HostCard({ host, busy, loadingDetail, onEdit, onDelete }: Props) {
  const label = text(host.label);
  return (
    <article className="host-card" aria-label={`主机 ${label}`}>
      <header className="host-card-header">
        <div className="host-identity">
          <h3>{label}</h3>
          <p className="host-address">
            {text(host.username)}@{text(host.host)}:{host.port}
          </p>
        </div>
        <span className={`connection-badge connection-${host.connection.state}`}>
          {connectionLabels[host.connection.state]}
        </span>
      </header>

      <dl className="host-facts">
        <div>
          <dt>认证</dt>
          <dd>{authLabels[host.authKind]}</dd>
        </div>
        <div>
          <dt>凭据</dt>
          <dd>{credentialLabel(host)}</dd>
        </div>
        <div>
          <dt>主机指纹</dt>
          <dd title={host.knownHostFingerprint ?? undefined}>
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
        <button type="button" className="ghost-button small" disabled={busy || loadingDetail} onClick={onEdit}>
          {loadingDetail ? "读取中…" : "编辑"}
        </button>
        <button type="button" className="ghost-button danger small" disabled={busy} onClick={onDelete}>
          删除
        </button>
        <span className="host-actions-note">连接流程未接入本页</span>
      </footer>
    </article>
  );
}
