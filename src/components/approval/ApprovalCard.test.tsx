import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { CommandProposal, HostSummary, RiskAssessment } from "../../bindings";
import ApprovalCard from "./ApprovalCard";

const host: HostSummary = {
  hostId: "opaque-host",
  label: "演示主机",
  host: "demo.example",
  port: 22,
  username: "demo",
  authKind: "privateKey",
  credential: { configured: true, persisted: false },
  knownHostFingerprint: "SHA256:fixture",
  connection: { state: "connected", sessionId: "opaque-session", errorCode: null, errorMessage: null },
  lastConnectedAt: "2026-11-25T08:30:00.000Z",
  updatedAt: "2026-11-25T08:30:00.000Z",
};

function risk(overrides: Partial<RiskAssessment> = {}): RiskAssessment {
  return {
    level: "critical",
    capabilities: ["privilege", "deleteFile"],
    summary: "永久删除演示数据",
    impact: "整个演示目录",
    rollback: null,
    reasons: ["固定测试场景"],
    requiresApproval: true,
    allowedDecisions: ["allowOnce", "deny"],
    policyVersion: "fixture-policy",
    ...overrides,
  };
}

function proposal(overrides: Partial<CommandProposal> = {}): CommandProposal {
  return {
    proposalId: "opaque-proposal",
    runId: "opaque-run",
    conversationId: "opaque-conversation",
    sessionId: "opaque-session",
    hostId: host.hostId,
    tool: "execCommand",
    command: "sudo rm -rf /var/lib/signet-demo",
    purpose: "演示不可逆数据删除",
    risk: risk(),
    status: "pending",
    createdAt: "2026-11-25T08:30:00.000Z",
    expiresAt: "2026-11-25T08:32:00.000Z",
    approval: null,
    execution: null,
    ...overrides,
  };
}

const now = Date.parse("2026-11-25T08:30:30.000Z");

function renderCard(overrides: {
  proposal?: Partial<CommandProposal>;
  nowMs?: number;
  busy?: boolean;
  result?: Parameters<typeof ApprovalCard>[0]["result"];
  error?: Parameters<typeof ApprovalCard>[0]["error"];
  activeSessionId?: string | null;
} = {}) {
  const onDecision = vi.fn();
  render(
    <ApprovalCard
      proposal={proposal(overrides.proposal)}
      host={host}
      activeSessionId={overrides.activeSessionId === undefined ? "opaque-session" : overrides.activeSessionId}
      nowMs={overrides.nowMs ?? now}
      busy={overrides.busy ?? false}
      result={overrides.result ?? null}
      error={overrides.error ?? null}
      onDecision={onDecision}
    />,
  );
  return { onDecision };
}

describe("ApprovalCard", () => {
  it("renders only the backend allowed decisions for a critical proposal", () => {
    const { onDecision } = renderCard();
    expect(screen.queryByRole("button", { name: "本对话同类不再询问" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "仅本次" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "拒绝" })).toBeEnabled();
    expect(screen.getByText("无自动回滚")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "拒绝" }));
    expect(onDecision).toHaveBeenCalledTimes(1);
    expect(onDecision).toHaveBeenCalledWith("deny");
  });

  it("renders all three backend-provided decisions for a medium proposal", () => {
    renderCard({
      proposal: {
        risk: risk({ level: "medium", capabilities: ["serviceControl"], summary: "服务短暂中断", rollback: "手动重启演示服务", allowedDecisions: ["allowOnce", "allowConversationScope", "deny"] }),
      },
    });
    expect(screen.getByRole("button", { name: "仅本次" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "本对话同类不再询问" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "拒绝" })).toBeEnabled();
    expect(screen.getByText(/中风险/)).toBeInTheDocument();
  });

  it("disables every action at expiry without calling the backend", () => {
    const { onDecision } = renderCard({ nowMs: Date.parse("2026-11-25T08:32:00.000Z") });
    expect(screen.getByText(/提议已过期/)).toBeInTheDocument();
    for (const button of screen.getAllByRole("button")) {
      expect(button).toBeDisabled();
    }
    expect(onDecision).not.toHaveBeenCalled();
  });

  it("treats a malformed expiry as expired rather than leaving approval enabled", () => {
    renderCard({ proposal: { expiresAt: "not-a-date" } });
    expect(screen.getByText(/有效期无法识别/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "仅本次" })).toBeDisabled();
  });

  it("shows submitted state without claiming execution and blocks duplicate actions", () => {
    const { onDecision } = renderCard({ busy: true });
    expect(screen.getByText(/等待后端确认/)).toBeInTheDocument();
    expect(screen.queryByText(/执行中/)).not.toBeInTheDocument();
    for (const button of screen.getAllByRole("button")) {
      expect(button).toBeDisabled();
    }
    expect(onDecision).not.toHaveBeenCalled();
  });

  it("disables stale proposals from another session", () => {
    renderCard({ activeSessionId: null });
    expect(screen.getByRole("alert")).toHaveTextContent("不属于当前活动会话");
    expect(screen.getByRole("button", { name: "仅本次" })).toBeDisabled();
  });

  it("shows the backend decision as read-only and never an execution state", () => {
    renderCard({
      result: {
        proposalId: "opaque-proposal",
        status: "approved",
        decision: "allowOnce",
        effectiveScope: "once",
        confirmedBy: "nativeDialog",
        nativeConfirmation: "confirmed",
        decidedAt: "2026-11-25T08:30:40.000Z",
      },
    });
    expect(screen.getByRole("status")).toHaveTextContent("后端已批准");
    expect(screen.getByRole("status")).toHaveTextContent("此卡片不会执行命令");
    expect(screen.queryByText(/执行中/)).not.toBeInTheDocument();
    for (const button of screen.getAllByRole("button")) {
      expect(button).toBeDisabled();
    }
  });

  it("ignores a result belonging to another proposal", () => {
    renderCard({
      result: {
        proposalId: "another-proposal",
        status: "approved",
        decision: "allowOnce",
        effectiveScope: "once",
        confirmedBy: "nativeDialog",
        nativeConfirmation: "confirmed",
        decidedAt: "2026-11-25T08:30:40.000Z",
      },
    });
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "仅本次" })).toBeEnabled();
  });

  it("shows cancelled native confirmation as a denial", () => {
    renderCard({
      result: {
        proposalId: "opaque-proposal",
        status: "denied",
        decision: "deny",
        effectiveScope: "none",
        confirmedBy: "nativeDialog",
        nativeConfirmation: "denied",
        decidedAt: "2026-11-25T08:30:40.000Z",
      },
    });
    expect(screen.getByRole("status")).toHaveTextContent("系统确认被取消，等同拒绝");
    expect(screen.getByRole("status")).toHaveTextContent("没有执行");
  });

  it("renders missing fields explicitly and never interprets command text as HTML", () => {
    const command = "<img src=https://example.test/track onerror=alert(1)>";
    const { container } = render(
      <ApprovalCard
        proposal={proposal({ command, purpose: "  ", risk: risk({ summary: "", impact: " ", rollback: null, reasons: [] }) })}
        host={host}
        activeSessionId="opaque-session"
        nowMs={now}
        busy={false}
        result={null}
        error={null}
        onDecision={vi.fn()}
      />,
    );
    expect(container.querySelector("img")).toBeNull();
    expect(within(container).getAllByText("未提供").length).toBeGreaterThanOrEqual(2);
    expect(within(container).getByText(command)).toBeInTheDocument();
    expect(screen.getByText("无自动回滚")).toBeInTheDocument();
  });

  it("freezes actions after an error and exposes only a safe error code", () => {
    renderCard({
      error: {
        title: "所需能力暂不可用",
        recovery: "检查依赖和后端契约是否就绪；审批不会因此自动放行。",
        code: "unavailable",
        retryable: true,
        field: null,
        retryAfterMs: null,
      },
    });
    expect(screen.getByRole("alert")).toHaveTextContent("所需能力暂不可用");
    expect(screen.getByText("错误码：unavailable")).toBeInTheDocument();
    for (const button of screen.getAllByRole("button")) {
      expect(button).toBeDisabled();
    }
  });
});