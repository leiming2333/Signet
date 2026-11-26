import type { ApprovalDecisionKind } from "../../bindings";
import { decisionLabels } from "./approval-copy";

type Props = {
  allowedDecisions: ApprovalDecisionKind[];
  disabled: boolean;
  busy: boolean;
  onDecision: (decision: ApprovalDecisionKind) => void;
};

/**
 * Renders exactly the backend-provided decisions, in the provided order.
 *
 * There is deliberately no local risk test here: hiding a dangerous decision is
 * the backend's job. The frontend must not infer scope eligibility from text.
 */
export default function ApprovalActions({ allowedDecisions, disabled, busy, onDecision }: Props) {
  if (allowedDecisions.length === 0) {
    return (
      <p className="approval-no-actions" role="note">
        后端没有提供可执行的审批决策。本卡片不会发送任何批准请求。
      </p>
    );
  }

  return (
    <div className="approval-actions" aria-busy={busy}>
      {allowedDecisions.map((decision) => (
        <button
          key={decision}
          type="button"
          className={decision === "deny" ? "ghost-button danger" : decision === "allowOnce" ? "primary-button" : "ghost-button"}
          disabled={disabled}
          onClick={() => onDecision(decision)}
        >
          {decisionLabels[decision]}
        </button>
      ))}
    </div>
  );
}