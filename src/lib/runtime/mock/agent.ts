import type {
  AiEvent, AiRunHandle, ApprovalDecision, ApprovalDecisionKind, ApprovalResult,
  CommandProposal, ConversationView, RiskAssessment, ToolCallView,
} from "../../../bindings";
import { commandError } from "../../errors";
import { redactForDisplay } from "../../redaction";
import type { ChannelController } from "../channels";
import type { RuntimeChannel } from "../types";
import type { MockAudit } from "./audit";
import type { MockConfirmation } from "./confirmation";
import type { MockFaults } from "./faults";
import type { MockHosts } from "./hosts";
import type { MockSessions } from "./sessions";
import type { MockSettings } from "./settings";
import { APPROVAL_TTL_MS, assertKnownFields, clone, id, timestamp, type Scheduler } from "./support";

/**
 * Mirrors `ai::MAX_USER_TEXT_BYTES` (`commands.rs`): the backend measures the
 * trimmed text in UTF-8 **bytes**, not characters, so a long CJK prompt is
 * rejected here exactly as it would be there.
 */
const MAX_USER_TEXT_BYTES = 16 * 1024;
const textEncoder = new TextEncoder();

type Payload<Event> = Event extends AiEvent ? Omit<Event, "runId" | "seq" | "at"> : never;
type Run = {
  handle: AiRunHandle;
  sessionId: string;
  channel: ChannelController<AiEvent>;
  seq: number;
  finished: boolean;
  cancelling: boolean;
  cancellations: Array<() => void>;
  stopClose: () => void;
};
type ProposalRecord = {
  proposal: CommandProposal;
  call: ToolCallView;
  run: Run;
  cancelExpiry: () => void;
};

/** Fixed policy fixtures. No command parsing, inference, shell or LLM lives here. */
function fixture(kind: MockFaults["proposal"]): { command: string; purpose: string; risk: RiskAssessment } {
  const base = {
    requiresApproval: true, policyVersion: "mock-policy-v1", reasons: ["固定演示场景，不是真实策略评估"],
  };
  if (kind === "low") return {
    command: "cat /etc/os-release", purpose: "读取演示主机的系统版本",
    risk: { ...base, level: "low", capabilities: ["readFile"], summary: "读取系统版本文件", impact: "只读取 /etc/os-release", rollback: "只读操作，无需回滚", allowedDecisions: ["allowOnce", "allowConversationScope", "deny"] },
  };
  if (kind === "medium") return {
    command: "systemctl restart signet-demo.service", purpose: "演示服务重启提议",
    risk: { ...base, level: "medium", capabilities: ["serviceControl"], summary: "服务将短暂中断", impact: "仅 signet-demo.service 演示服务", rollback: "恢复原服务配置并手动启动服务", allowedDecisions: ["allowOnce", "allowConversationScope", "deny"] },
  };
  if (kind === "high") return {
    command: "sudo systemctl stop signet-demo.service", purpose: "演示高危服务停止提议",
    risk: { ...base, level: "high", capabilities: ["privilege", "serviceControl"], summary: "提权并停止服务", impact: "演示服务将停止提供请求", rollback: "手动重新启动服务", allowedDecisions: ["allowOnce", "deny"] },
  };
  if (kind === "critical") return {
    command: "sudo rm -rf /var/lib/signet-demo", purpose: "演示不可逆数据删除提议",
    risk: { ...base, level: "critical", capabilities: ["privilege", "deleteFile"], summary: "永久删除演示数据", impact: "整个 /var/lib/signet-demo 目录", rollback: null, allowedDecisions: ["allowOnce", "deny"] },
  };
  return {
    command: "signet_unknown_demo_action", purpose: "演示无法识别的工具提议",
    risk: { ...base, level: "high", capabilities: ["unknown"], summary: "行为无法识别", impact: "影响未知，必须逐次核对", rollback: null, allowedDecisions: ["allowOnce", "deny"] },
  };
}

export function createAgent(options: {
  sessions: MockSessions;
  hosts: MockHosts;
  audit: MockAudit;
  settings: MockSettings;
  faults: () => MockFaults;
  scheduler: Scheduler;
  confirmation: MockConfirmation;
  channel: (handle: RuntimeChannel<AiEvent>) => ChannelController<AiEvent>;
}) {
  const conversations = new Map<string, ConversationView>();
  const runs = new Map<string, Run>();
  const proposals = new Map<string, ProposalRecord>();
  const resolved = new Map<string, { requested: ApprovalDecisionKind | null; result: ApprovalResult }>();
  const deciding = new Map<string, { kind: ApprovalDecisionKind; promise: Promise<ApprovalResult> }>();

  function conversation(sessionId: string) {
    if (!options.sessions.exists(sessionId)) throw commandError("notFound");
    let view = conversations.get(sessionId);
    if (!view) {
      view = { conversationId: id(), sessionId, messages: [], toolCalls: [], proposals: [], updatedAt: timestamp() };
      conversations.set(sessionId, view);
    }
    return view;
  }

  function emit(run: Run, payload: Payload<AiEvent>): boolean {
    if (run.finished) return false;
    const sent = run.channel.send(clone({ ...payload, runId: run.handle.runId, seq: ++run.seq, at: timestamp() } as AiEvent));
    if (!sent) cancelRun(run, false);
    return sent;
  }

  function finish(run: Run, status: "completed" | "cancelled" | "failed", notify = true) {
    if (run.finished) return;
    if (notify) {
      if (run.seq === 0) emit(run, { type: "runStarted", conversationId: run.handle.conversationId });
      if (!run.finished) emit(run, { type: "runFinished", status, error: null });
    }
    run.finished = true;
    for (const cancel of run.cancellations) cancel();
    run.cancellations.length = 0;
    run.stopClose();
    run.channel.handle.dispose();
    runs.delete(run.handle.runId);
  }

  function auditProposal(record: ProposalRecord, kind: "proposal" | "approval" | "execution" | "policy", outcome: import("../../../bindings").AuditOutcome, result?: ApprovalResult) {
    const proposal = record.proposal;
    options.audit.append({
      kind, actor: kind === "approval" ? "human" : "agent", outcome,
      sessionId: proposal.sessionId, hostId: proposal.hostId, conversationId: proposal.conversationId,
      proposalId: proposal.proposalId, command: proposal.command, commandHash: "a".repeat(64),
      riskLevel: proposal.risk.level, capabilities: proposal.risk.capabilities,
      decision: result?.decision, effectiveScope: result?.effectiveScope, confirmedBy: result?.confirmedBy,
      exitCode: null, durationMs: null,
    });
  }

  function settle(record: ProposalRecord, requested: ApprovalDecisionKind | null, result: ApprovalResult, notify = true) {
    record.cancelExpiry();
    const proposal = record.proposal;
    proposal.status = result.status;
    resolved.set(proposal.proposalId, { requested, result: clone(result) });
    if (result.status === "approved") {
      proposal.approval = { mode: result.effectiveScope === "conversation" ? "conversationScope" : "once", confirmedBy: "nativeDialog", decidedAt: result.decidedAt };
    }
    auditProposal(record, "approval", result.status, result);
    if (notify) emit(record.run, { type: "approvalResolved", proposalId: proposal.proposalId, result });

    if (result.status === "approved") {
      // An approved fixture advances through fixed records only. There is NO
      // generic execution callback, subprocess, terminal injection or evaluator.
      // Event consumers can synchronously cancel/close the session. Revalidate
      // after notification rather than treating the displayed approval as an
      // execution capability, even for fixed mock records.
      if (record.run.finished || record.run.cancelling || record.run.channel.handle.closed) {
        proposal.status = "cancelled";
        record.call.status = "cancelled";
        record.call.resultPreview = "模拟流程已取消，未执行。";
        return;
      }
      try {
        options.sessions.requireConnected(proposal.sessionId);
        options.audit.requireApprovalStorage();
      } catch {
        proposal.status = "blocked";
        record.call.status = "error";
        record.call.resultPreview = "会话或审计依赖不可用，未执行。";
        finish(record.run, "failed");
        return;
      }
      // The mock runs nothing. Recording `execution/executed` with exit code 0
      // made the audit view show a successful execution next to a result that
      // says "nothing was executed", which is exactly the kind of evidence the
      // audit trail exists to make trustworthy. The approvals still happen, so
      // the proposal/approval rows are real; the execution row is `blocked`
      // and carries no exit code, matching "approved but never ran".
      proposal.execution = { startedAt: timestamp(), finishedAt: timestamp(), durationMs: 0, exitCode: null, outcome: "blocked", resultPreview: "模拟流程：未执行任何真实命令。" };
      proposal.status = "approved";
      record.call.status = "ok";
      record.call.resultPreview = proposal.execution.resultPreview;
      record.call.durationMs = 0;
      record.call.exitCode = null;
      auditProposal(record, "execution", "blocked", result);
    } else {
      record.call.status = "denied";
      record.call.resultPreview = result.status === "expired" ? "提议已过期，未执行。" : "提议已拒绝，未执行。";
      record.call.durationMs = 0;
    }
    if (notify) {
      emit(record.run, { type: "toolCallFinished", callId: record.call.callId, status: record.call.status === "ok" ? "ok" : "denied", durationMs: record.call.durationMs ?? 0, resultPreview: record.call.resultPreview, exitCode: record.call.exitCode });
    }
    const view = conversations.get(proposal.sessionId);
    if (view) view.updatedAt = timestamp();
  }

  function denial(proposalId: string, nativeConfirmation: ApprovalResult["nativeConfirmation"] = "notRequired"): ApprovalResult {
    return { proposalId, status: "denied", decision: "deny", effectiveScope: "none", confirmedBy: nativeConfirmation === "denied" ? "nativeDialog" : null, nativeConfirmation, decidedAt: timestamp() };
  }

  function cancelRun(run: Run, notify = true) {
    if (run.finished || run.cancelling) return;
    run.cancelling = true;
    if (notify && run.seq === 0) emit(run, { type: "runStarted", conversationId: run.handle.conversationId });
    // A failed channel must not recursively try to send on that same channel.
    for (const record of proposals.values()) {
      if (record.run !== run || !["pending", "pendingConfirmation"].includes(record.proposal.status)) continue;
      options.confirmation.invalidate(record.proposal.proposalId, commandError("approvalNotFound"));
      settle(record, "deny", denial(record.proposal.proposalId), notify && !run.channel.handle.closed);
    }
    finish(run, "cancelled", notify && !run.channel.handle.closed);
    run.cancelling = false;
  }

  function createProposal(run: Run, scenario: MockFaults["proposal"]) {
    if (run.finished) return;
    const view = conversation(run.sessionId);
    const session = options.sessions.requireConnected(run.sessionId);
    const data = fixture(scenario);
    const call: ToolCallView = { callId: id(), tool: "execCommand", title: "模拟命令提议", status: "running", argumentPreview: data.command, resultPreview: null, exitCode: null, durationMs: null, at: timestamp() };
    const proposal: CommandProposal = {
      ...data, proposalId: id(), runId: run.handle.runId, conversationId: view.conversationId,
      sessionId: run.sessionId, hostId: session.hostId, tool: "execCommand", status: "pending",
      createdAt: timestamp(), expiresAt: new Date(Date.now() + APPROVAL_TTL_MS).toISOString(), approval: null, execution: null,
    };
    const record: ProposalRecord = { proposal, call, run, cancelExpiry: () => {} };
    proposals.set(proposal.proposalId, record);
    view.toolCalls.push(call);
    view.proposals.push(proposal);
    record.cancelExpiry = options.scheduler.schedule(APPROVAL_TTL_MS, () => {
      if (!["pending", "pendingConfirmation"].includes(proposal.status)) return;
      options.confirmation.invalidate(proposal.proposalId, commandError("approvalExpired", true));
      settle(record, null, { proposalId: proposal.proposalId, status: "expired", decision: null, effectiveScope: "none", confirmedBy: null, nativeConfirmation: "notRequired", decidedAt: timestamp() });
      finish(run, "completed");
    });
    auditProposal(record, "proposal", "proposed");
    if (emit(run, { type: "toolCallStarted", callId: call.callId, tool: call.tool, title: call.title, argumentPreview: call.argumentPreview })) {
      emit(run, { type: "proposalCreated", proposal: clone(proposal) });
    }
  }

  function ensureDecision(record: ProposalRecord, kind: ApprovalDecisionKind) {
    try { options.sessions.requireConnected(record.proposal.sessionId); } catch { throw commandError("approvalNotFound"); }
    if (record.proposal.status === "expired" || Date.now() >= Date.parse(record.proposal.expiresAt)) throw commandError("approvalExpired", true);
    if (!record.proposal.risk.allowedDecisions.includes(kind)) throw commandError("decisionNotAllowed");
    if (kind !== "deny" && options.faults().commandChanged) {
      record.proposal.status = "blocked";
      auditProposal(record, "policy", "blocked");
      finish(record.run, "failed");
      throw commandError("commandChanged");
    }
  }

  return {
    invalidate(sessionId: string, reason: "disconnected" | "replaced" | "closed") {
      for (const run of runs.values()) if (run.sessionId === sessionId) cancelRun(run);
      if (reason === "disconnected") return;
      conversations.delete(sessionId);
      for (const [proposalId, record] of proposals) {
        if (record.proposal.sessionId !== sessionId) continue;
        record.cancelExpiry();
        proposals.delete(proposalId);
        resolved.delete(proposalId);
      }
      for (const [runId, run] of runs) if (run.sessionId === sessionId) runs.delete(runId);
    },
    commands: {
      aiConversationGet: async (sessionId: string) => {
        const view = conversation(sessionId);
        return clone({ ...view, messages: view.messages.slice(-200), toolCalls: view.toolCalls.slice(-100), proposals: view.proposals.slice(-100) });
      },
      aiSendMessage: async (sessionId: string, text: string, onEvent: RuntimeChannel<AiEvent>, providerId: string | null, model: string | null): Promise<AiRunHandle> => {
        options.sessions.requireConnected(sessionId);
        // Validation order mirrors the backend: the text is checked before the
        // model configuration, so a bad prompt reports the field the user can
        // actually fix instead of "provider not configured".
        if (typeof text !== "string" || !text.trim()) throw commandError("invalidArgument", false, { field: "text" });
        const trimmed = text.trim();
        if (textEncoder.encode(trimmed).length > MAX_USER_TEXT_BYTES) throw commandError("invalidArgument", false, { field: "text" });
        // Per-run selection (contract v2.0): a saved provider + model pair,
        // validated here but never written back to settings.
        options.settings.resolveTarget(providerId, model);
        if ([...runs.values()].some((run) => run.sessionId === sessionId && !run.finished)) throw commandError("runBusy", true);
        const channel = options.channel(onEvent);
        if (onEvent.closed) throw commandError("unavailable", true);
        const view = conversation(sessionId);
        view.messages.push({ messageId: id(), role: "user", text: redactForDisplay(trimmed), at: timestamp(), toolCallId: null });
        const handle = { runId: id(), conversationId: view.conversationId, startedAt: timestamp() };
        const run: Run = { handle, sessionId, channel, seq: 0, finished: false, cancelling: false, cancellations: [], stopClose: () => {} };
        runs.set(handle.runId, run);
        run.stopClose = channel.onClose(() => cancelRun(run, false));
        const scenario = options.faults().proposal;
        const assistant = "这是固定模拟诊断。请核对命令提议；模拟模式不执行真实命令。";
        run.cancellations.push(options.scheduler.schedule(0, () => {
          if (run.finished || !emit(run, { type: "runStarted", conversationId: view.conversationId })) return;
          emit(run, { type: "assistantDelta", text: assistant.slice(0, 10) });
        }));
        run.cancellations.push(options.scheduler.schedule(30, () => {
          if (run.finished) return;
          emit(run, { type: "assistantDelta", text: assistant.slice(10) });
          if (run.finished) return;
          view.messages.push({ messageId: id(), role: "assistant", text: assistant, at: timestamp(), toolCallId: null });
          view.updatedAt = timestamp();
          if (emit(run, { type: "assistantMessage", text: assistant })) createProposal(run, scenario);
        }));
        return clone(handle);
      },
      aiCancelRun: async (runId: string) => {
        const run = runs.get(runId);
        if (!run || run.finished) throw commandError("runNotFound");
        cancelRun(run);
        return null;
      },
      approvalDecide: (proposalId: string, decision: ApprovalDecision): Promise<ApprovalResult> => {
        try { assertKnownFields(decision, ["kind"]); } catch (error) { return Promise.reject(error); }
        const record = proposals.get(proposalId);
        if (!record) return Promise.reject(commandError("approvalNotFound"));
        const kind = decision?.kind;
        if (!["allowOnce", "allowConversationScope", "deny"].includes(kind)) return Promise.reject(commandError("decisionNotAllowed"));
        try {
          try { options.sessions.requireConnected(record.proposal.sessionId); } catch { throw commandError("approvalNotFound"); }
          const existing = resolved.get(proposalId);
          if (existing?.result.status === "expired") throw commandError("approvalExpired", true);
          if (existing) {
            if (existing.requested !== kind) throw commandError("approvalAlreadyDecided");
            return Promise.resolve(clone(existing.result));
          }
          const inFlight = deciding.get(proposalId);
          if (inFlight) {
            if (inFlight.kind !== kind) throw commandError("approvalAlreadyDecided");
            return inFlight.promise;
          }
          ensureDecision(record, kind);
          if (kind === "deny") {
            const result = denial(proposalId);
            settle(record, kind, result);
            finish(record.run, "completed");
            return Promise.resolve(clone(result));
          }
          options.audit.requireApprovalStorage();
          if (options.faults().confirmationUnavailable) throw commandError("unavailable", true);
        } catch (error) {
          return Promise.reject(error);
        }

        const promise = (async () => {
          record.proposal.status = "pendingConfirmation";
          try {
            const choice = await options.confirmation.request(record.proposal, options.hosts.summary(options.hosts.get(record.proposal.hostId)), kind);
            ensureDecision(record, choice);
            if (!["pending", "pendingConfirmation"].includes(record.proposal.status)) throw commandError("approvalAlreadyDecided");
            if (choice !== "deny") options.audit.requireApprovalStorage();
            const result: ApprovalResult = choice === "deny" ? denial(proposalId, "denied") : {
              proposalId, status: "approved", decision: choice, effectiveScope: choice === "allowConversationScope" ? "conversation" : "once",
              confirmedBy: "nativeDialog", nativeConfirmation: "confirmed", decidedAt: timestamp(),
            };
            settle(record, kind, result);
            finish(record.run, "completed");
            return clone(result);
          } finally {
            if (record.proposal.status === "pendingConfirmation") record.proposal.status = "pending";
            deciding.delete(proposalId);
          }
        })();
        deciding.set(proposalId, { kind, promise });
        return promise;
      },
    },
    dispose() {
      for (const run of runs.values()) cancelRun(run, false);
      for (const record of proposals.values()) record.cancelExpiry();
      conversations.clear();
      runs.clear();
      proposals.clear();
      resolved.clear();
    },
  };
}

export type MockAgent = ReturnType<typeof createAgent>;
