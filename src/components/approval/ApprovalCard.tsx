import type {
  ApprovalDecisionKind,
  ApprovalResult,
  CommandProposal,
  HostSummary,
  ProposalStatus,
} from "../../bindings";
import type { ErrorView } from "../../lib/errors";
import { redactForDisplay } from "../../lib/redaction";
import ApprovalActions from "./ApprovalActions";
import {
  capabilityLabels,
  confirmedByLabels,
  decisionLabels,
  resultLabels,
  riskLabels,
  scopeLabels,
} from "./approval-copy";

const proposalStatusLabels: Record<ProposalStatus, string> = {
  pending: "待审批",
  pendingConfirmation: "等待系统确认",
  approved: "后端已批准",
  denied: "已拒绝",
  expired: "已过期",
  executing: "后端报告执行中",
  succeeded: "后端报告已完成",
  failed: "后端报告失败",
  cancelled: "已取消",
  blocked: "已被阻止",
};

const activeStatuses: ReadonlySet<ProposalStatus> = new Set(["pending", "pendingConfirmation"]);
const decidedStatuses: ReadonlySet<ProposalStatus> = new Set([
  "approved",
  "denied",
  "expired",
  "executing",
  "succeeded",
  "failed",
  "cancelled",
  "blocked",
]);

type Props = {
  proposal: CommandProposal;
  host: HostSummary;
  activeSessionId: string | null;
  nowMs: number;
  busy: boolean;
  result: ApprovalResult | null;
  error: ErrorView | null;
  onDecision: (decision: ApprovalDecisionKind) => void;
};

function textOrMissing(value: string | null | undefined): string {
  const trimmed = value?.trim();
  return trimmed ? redactForDisplay(trimmed) : "未提供";
}

function formatDateTime(value: string): string {
  const parsed = new Date(value);
  return Number.isFinite(parsed.getTime()) ? parsed.toLocaleString("zh-CN", { hour12: false }) : "未提供";
}

function formatRemaining(seconds: number): string {
  const total = Math.max(0, Math.ceil(seconds));
  const minutes = Math.floor(total / 60).toString().padStart(2, "0");
  const rest = (total % 60).toString().padStart(2, "0");
  return `${minutes}:${rest}`;
}

/**
 * Presentational approval card only. It never fetches, executes, writes storage,
 * signs, or caches an approval. Its buttons are a request for the backend to
 * decide; a successful decision is displayed but is not an execution capability.
 */
export default function ApprovalCard({
  proposal,
  host,
  activeSessionId,
  nowMs,
  busy,
  result,
  error,
  onDecision,
}: Props) {
  const expiry = Date.parse(proposal.expiresAt);
  const expiryValid = Number.isFinite(expiry);
  const nowValid = Number.isFinite(nowMs);
  const remainingMs = expiryValid && nowValid ? Math.max(0, expiry - nowMs) : 0;
  const expired = !expiryValid || !nowValid || remainingMs === 0;
  const sessionMatches = activeSessionId !== null && activeSessionId === proposal.sessionId;
  // Never display a result for a different proposal, even if a caller mixes props.
  const safeResult = result?.proposalId === proposal.proposalId ? result : null;
  const active = activeStatuses.has(proposal.status) && !decidedStatuses.has(proposal.status) && !safeResult;
  const waitingForBackend = busy || proposal.status === "pendingConfirmation";
  const actionsDisabled = !active || expired || waitingForBackend || !sessionMatches || Boolean(error);
  const capabilities = proposal.risk.capabilities;
  const decisions = [...new Set(proposal.risk.allowedDecisions)];
  const heightenedRisk = proposal.risk.level === "high" || proposal.risk.level === "critical";

  return (
    <article className={`approval-card approval-risk-${proposal.risk.level}`} aria-labelledby={`approval-title-${proposal.proposalId}`}>
      <header className="approval-header">
        <div className="approval-header-main">
          <p className="approval-eyebrow">AI 命令提议 · 需要人工决策</p>
          <h2 id={`approval-title-${proposal.proposalId}`}>命令审批</h2>
        </div>
        <span className={`approval-risk-badge approval-risk-${proposal.risk.level}`}>{riskLabels[proposal.risk.level]}</span>
      </header>

      {heightenedRisk && (
        <p className="approval-heightened" role="note">
          风险等级由后端判定。请逐项核对命令、影响范围和回滚方式；不得把批准状态复用于其他命令。
        </p>
      )}

      {/*
        The command is the thing being approved, so it comes first and gets the
        strongest visual weight. It is rendered as text only.
      */}
      <section className="approval-command-block" aria-label="待审批命令">
        <h3>命令</h3>
        <pre className="approval-command">{textOrMissing(proposal.command)}</pre>
      </section>

      {/*
        Which facts come first is an approval-safety decision, not a style one:
        the host, the intent, what the command touches and how to undo it must be
        readable before any scrolling in a narrow pane. Everything else is still
        rendered below, in the same card.
      */}
      <dl className="approval-facts">
        <div>
          <dt>主机</dt>
          <dd>
            {textOrMissing(host.label)} · {textOrMissing(host.username)}@{textOrMissing(host.host)}:{host.port}
          </dd>
        </div>
        <div>
          <dt>目的</dt>
          <dd>{textOrMissing(proposal.purpose)}</dd>
        </div>
        <div>
          <dt>影响范围</dt>
          <dd>{textOrMissing(proposal.risk.impact)}</dd>
        </div>
        <div>
          <dt>回滚方式</dt>
          <dd>{proposal.risk.rollback?.trim() ? redactForDisplay(proposal.risk.rollback) : "无自动回滚"}</dd>
        </div>
      </dl>

      <dl className="approval-facts approval-facts-extra">
        <div>
          <dt>能力</dt>
          <dd>{capabilities.length ? capabilities.map((capability) => capabilityLabels[capability]).join("、") : "未提供"}</dd>
        </div>
        <div>
          <dt>风险摘要</dt>
          <dd>{textOrMissing(proposal.risk.summary)}</dd>
        </div>
        <div>
          <dt>有效期</dt>
          <dd className={expired ? "approval-expired" : undefined}>
            {expiryValid ? `${formatDateTime(proposal.expiresAt)}（剩余 ${formatRemaining(remainingMs / 1000)}）` : "有效期无法识别，操作已禁用"}
          </dd>
        </div>
        <div>
          <dt>提议状态</dt>
          <dd>{proposalStatusLabels[proposal.status]}</dd>
        </div>
      </dl>

      {proposal.risk.reasons.length > 0 && (
        <section className="approval-reasons" aria-label="风险原因">
          <h3>风险原因</h3>
          <ul>
            {proposal.risk.reasons.map((reason, index) => (
              <li key={`${index}-${reason}`}>{textOrMissing(reason)}</li>
            ))}
          </ul>
        </section>
      )}

      {safeResult ? (
        <section className="approval-result" role="status" aria-live="polite">
          <strong>{resultLabels[safeResult.status]}</strong>
          {safeResult.nativeConfirmation === "denied" && <p>系统确认被取消，等同拒绝；没有执行。</p>}
          {safeResult.status === "approved" && (
            <p>批准由后端记录。此卡片不会执行命令，也不会缓存授权供后续使用；执行结果以对话和审计中的后端状态为准。</p>
          )}
          {safeResult.status === "denied" && <p>拒绝已生效，没有执行。</p>}
          {safeResult.status === "expired" && <p>提议已过期，没有执行。</p>}
          <p>
            最终决策：{safeResult.decision ? decisionLabels[safeResult.decision] : "无"} · 授权范围：{scopeLabels[safeResult.effectiveScope]}
            {safeResult.confirmedBy ? ` · 确认来源：${confirmedByLabels[safeResult.confirmedBy]}` : ""}
          </p>
        </section>
      ) : proposal.status === "approved" ? (
        <p className="approval-readonly-note" role="status">
          后端已记录批准。前端不会据此执行命令，也不能把该状态复用于其他提议。
        </p>
      ) : proposal.status === "expired" || expired ? (
        <p className="approval-expired-note" role="status">
          提议已过期。批准和拒绝均不可用；请让 AI 重新生成提议。
        </p>
      ) : !sessionMatches ? (
        <p className="approval-offline-note" role="alert">
          提议不属于当前活动会话，已失效。重连后必须重新生成提议，不能复用此卡片。
        </p>
      ) : waitingForBackend ? (
        <p className="approval-waiting-note" role="status">
          已提交选择，等待后端确认。此时没有执行；前端不会自动重试批准。
        </p>
      ) : null}

      {error && (
        <div className="alert error approval-error" role="alert">
          <strong>{error.title}</strong>
          <p>{error.recovery}</p>
          <p className="approval-error-code">错误码：{error.code}</p>
        </div>
      )}

      <footer className="approval-footer">
        <p className="approval-safety-note">
          前端按钮不代表已批准。后端会重新校验提议状态、有效期、策略和命令哈希；
          “仅本次”仍需后端发起原生确认。不存在“全部自动批准”开关。
        </p>
        <ApprovalActions
          allowedDecisions={decisions}
          disabled={actionsDisabled}
          busy={waitingForBackend}
          onDecision={onDecision}
        />
      </footer>
    </article>
  );
}