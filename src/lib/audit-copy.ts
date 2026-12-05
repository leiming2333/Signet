import type { AuditEntry, AuditKind, AuditOutcome } from "../bindings";

/**
 * Display labels for audit enums.
 *
 * Shared so the audit page and the workspace's audit strip cannot drift apart:
 * both render the same backend values with the same wording.
 */
export const KIND_LABEL: Record<AuditKind, string> = {
  proposal: "提议",
  approval: "审批",
  execution: "执行",
  toolCall: "工具",
  connection: "连接",
  policy: "策略",
  fileTransfer: "文件传输",
};

export const OUTCOME_LABEL: Record<AuditEntry["outcome"], string> = {
  proposed: "已提议",
  approved: "已批准",
  denied: "已拒绝",
  expired: "已过期",
  started: "开始执行",
  executed: "已执行",
  failed: "失败",
  blocked: "已阻断",
  cancelled: "已取消",
  connected: "已连接",
  disconnected: "已断开",
  evaluated: "已评估",
  transferred: "已传输",
};

export const ACTOR_LABEL: Record<AuditEntry["actor"], string> = {
  human: "人工",
  agent: "AI",
  system: "系统",
};

export const DECISION_LABEL: Record<NonNullable<AuditEntry["decision"]>, string> = {
  allowOnce: "仅本次",
  allowConversationScope: "本对话同类",
  deny: "拒绝",
};

/** `kind · outcome` in the wording used everywhere in the UI. */
export function auditTitle(entry: Pick<AuditEntry, "kind" | "outcome">): string {
  return `${KIND_LABEL[entry.kind]} · ${OUTCOME_LABEL[entry.outcome]}`;
}

/** Narrow `AuditOutcome` is only used by the page's filter; kept here for symmetry. */
export type AuditOutcomeFilter = AuditOutcome | "";
