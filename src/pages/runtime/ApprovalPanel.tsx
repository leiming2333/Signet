import { useCallback, useEffect, useRef, useState } from "react";

import type {
  ApprovalDecisionKind,
  ApprovalResult,
  CommandProposal,
  HostSummary,
} from "../../bindings";
import { toErrorView, type ErrorView } from "../../lib/errors";
import type { BackendClient } from "../../lib/runtime/types";
import ApprovalCard from "../../components/approval/ApprovalCard";

type Props = {
  client: BackendClient;
  proposal: CommandProposal;
  host: HostSummary;
  activeSessionId: string | null;
  onResolved?: (result: ApprovalResult) => void;
  onError?: (error: ErrorView) => void;
};

/**
 * Approval container. It submits one enum decision and displays the backend's
 * result; it never executes, persists, or reuses an approval.
 */
export default function ApprovalPanel({
  client,
  proposal,
  host,
  activeSessionId,
  onResolved,
  onError,
}: Props) {
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<ApprovalResult | null>(null);
  const [error, setError] = useState<ErrorView | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const activeProposal = useRef(proposal.proposalId);
  const inFlight = useRef<string | null>(null);
  const mounted = useRef(false);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    activeProposal.current = proposal.proposalId;
    if (inFlight.current !== proposal.proposalId) inFlight.current = null;
    setBusy(false);
    setResult(null);
    setError(null);
    setNowMs(Date.now());
  }, [proposal.proposalId]);

  useEffect(() => {
    const timer = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [proposal.proposalId]);

  const decide = useCallback(async (decision: ApprovalDecisionKind) => {
    if (inFlight.current || busy || result) return;
    if (!activeSessionId || activeSessionId !== proposal.sessionId) return;
    if (!proposal.risk.allowedDecisions.includes(decision)) return;
    const expires = Date.parse(proposal.expiresAt);
    if (!Number.isFinite(expires) || Date.now() >= expires) return;
    if (!["pending", "pendingConfirmation"].includes(proposal.status)) return;

    const proposalId = proposal.proposalId;
    const isCurrent = () => mounted.current && activeProposal.current === proposalId;
    inFlight.current = proposalId;
    setBusy(true);
    setError(null);

    try {
      const next = await client.commands.approvalDecide(proposalId, { kind: decision });
      if (!isCurrent()) return;
      // This is a display result, not an authorization token. Nothing is
      // cached for future execution, and no command is run from this module.
      setResult(next);
      try {
        onResolved?.(next);
      } catch {
        // A presentation callback must not turn a valid backend result into error.
      }
    } catch (reason) {
      if (!isCurrent()) return;
      const view = toErrorView(reason);
      setError(view);
      try {
        onError?.(view);
      } catch {
        // Consumer errors never expose backend details or retry approval.
      }
    } finally {
      if (inFlight.current === proposalId) inFlight.current = null;
      if (isCurrent()) setBusy(false);
    }
  }, [activeSessionId, busy, client, onError, onResolved, proposal, result]);

  return (
    <ApprovalCard
      proposal={proposal}
      host={host}
      activeSessionId={activeSessionId}
      nowMs={nowMs}
      busy={busy}
      result={result}
      error={error}
      onDecision={(decision) => void decide(decision)}
    />
  );
}