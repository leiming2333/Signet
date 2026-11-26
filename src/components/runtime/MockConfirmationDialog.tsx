import { useEffect, useId, useRef, type KeyboardEvent, type SyntheticEvent } from "react";

import type { ApprovalDecisionKind, RiskLevel } from "../../bindings";
import { redactForDisplay } from "../../lib/redaction";
import type { MockConfirmationRequest } from "../../lib/runtime/mock/confirmation";

const labels: Record<ApprovalDecisionKind, string> = {
  allowOnce: "仅本次",
  allowConversationScope: "本对话同类不再询问",
  deny: "拒绝",
};
const risks: Record<RiskLevel, string> = { low: "低风险", medium: "中风险", high: "高风险", critical: "严重风险" };

type Props = {
  request: MockConfirmationRequest;
  onDecision: (requestId: string, decision: ApprovalDecisionKind) => void;
  onUnavailable: (requestId: string) => void;
};

/** Presentation only. Never renders a production/native confirmation. */
export default function MockConfirmationDialog({ request, onDecision, onUnavailable }: Props) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const rejectRef = useRef<HTMLButtonElement>(null);
  const submitted = useRef(false);
  const latest = useRef({ onDecision, onUnavailable });
  latest.current = { onDecision, onUnavailable };
  const titleId = useId();
  const descriptionId = useId();
  const proposal = request.proposal;
  const allowed = [...new Set(proposal.risk.allowedDecisions)];
  const display = (value: string | null | undefined) => redactForDisplay(value?.trim() ? value : "未提供");

  useEffect(() => {
    const dialog = dialogRef.current;
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (!dialog) return;
    try {
      dialog.showModal();
      (rejectRef.current ?? dialog.querySelector<HTMLButtonElement>("button"))?.focus();
    } catch {
      latest.current.onUnavailable(request.requestId);
    }
    return () => {
      if (dialog.open) dialog.close();
      if (previous?.isConnected) previous.focus();
    };
  }, [request.requestId]);

  const decide = (decision: ApprovalDecisionKind) => {
    if (submitted.current || !allowed.includes(decision)) return;
    submitted.current = true;
    latest.current.onDecision(request.requestId, decision);
  };
  const reject = (event: SyntheticEvent) => {
    event.preventDefault();
    if (allowed.includes("deny")) decide("deny");
    else latest.current.onUnavailable(request.requestId);
  };
  const onKeyDown = (event: KeyboardEvent<HTMLDialogElement>) => {
    if (event.key === "Escape") {
      reject(event);
      return;
    }
    if (event.key !== "Tab") return;
    const buttons = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")];
    const first = buttons[0];
    const last = buttons.at(-1);
    if (!first || !last) { event.preventDefault(); return; }
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  };

  return (
    <dialog ref={dialogRef} className="mock-confirmation" aria-modal="true" aria-labelledby={titleId} aria-describedby={descriptionId} onCancel={reject} onKeyDown={onKeyDown}>
      <header>
        <span className="runtime-badge">MOCK · 不是真实系统确认</span>
        <h2 id={titleId}>模拟系统确认</h2>
        <p id={descriptionId}>只有在此明确确认后，模拟流程才会继续。不会执行真实命令；此对话框不构成安全边界。</p>
      </header>
      <dl className="runtime-details">
        <div><dt>主机</dt><dd>{display(request.host.label)} · {display(request.host.username)}@{display(request.host.host)}</dd></div>
        <div><dt>请求选择</dt><dd>{labels[request.requestedDecision]}</dd></div>
        <div><dt>目的</dt><dd>{display(proposal.purpose)}</dd></div>
        <div><dt>风险</dt><dd className={`runtime-risk-${proposal.risk.level}`}>{risks[proposal.risk.level]} · {display(proposal.risk.summary)}</dd></div>
        <div><dt>能力</dt><dd>{proposal.risk.capabilities.join("、") || "未提供"}</dd></div>
        <div><dt>影响范围</dt><dd>{display(proposal.risk.impact)}</dd></div>
        <div><dt>回滚方式</dt><dd>{proposal.risk.rollback ? display(proposal.risk.rollback) : "无自动回滚"}</dd></div>
        <div><dt>有效期</dt><dd>{display(proposal.expiresAt)}</dd></div>
      </dl>
      <pre className="runtime-command">{display(proposal.command)}</pre>
      <footer className="runtime-actions">
        {allowed.map((decision) => (
          <button key={decision} ref={decision === "deny" ? rejectRef : undefined} type="button" className={decision === "deny" ? "ghost-button danger small" : "primary-button small"} onClick={() => decide(decision)}>
            {labels[decision]}
          </button>
        ))}
      </footer>
    </dialog>
  );
}
