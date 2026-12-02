import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import type { SessionConnectResult } from "../../bindings";
import { createMockRuntime, type MockRuntime } from "../../lib/runtime/mock";
import { useRuntimeStore } from "../../stores/runtime";
import AuditPage from "./AuditPage";

function install(runtime: MockRuntime) {
  useRuntimeStore.setState({
    status: "ready",
    error: null,
    runtime: {
      mode: "mock",
      client: runtime.client,
      mockConfirmation: runtime.confirmation,
      mockControls: runtime.controls,
    },
  });
}

/** Opens one mock session, which writes a `connection` audit row. */
async function openSession(runtime: MockRuntime) {
  const [host] = await runtime.client.commands.hostsList();
  const result: SessionConnectResult = await runtime.client.commands.sessionConnect(host.hostId);
  if (result.status === "hostKeyChallenge") {
    await runtime.client.commands.sessionResolveHostKey(result.challenge.challengeId, "trustAndSave");
  }
}

/**
 * Audit page behaviour that must not regress:
 * the chain verdict is the backend's, a broken chain is still readable, and a
 * failed read surfaces an error instead of an empty-looking log.
 */
describe("AuditPage", () => {
  let runtime: MockRuntime;

  beforeEach(() => {
    useRuntimeStore.getState().dispose();
    runtime = createMockRuntime({ seed: true, development: true });
    install(runtime);
  });

  afterEach(() => {
    useRuntimeStore.getState().dispose();
  });

  it("shows an empty state before anything has been recorded", async () => {
    render(<AuditPage />);
    expect(await screen.findByRole("heading", { name: "审计日志" })).toBeInTheDocument();
    expect(await screen.findByText("暂无审计记录")).toBeInTheDocument();
  });

  it("lists a connection record and renders the redacted command as text", async () => {
    await openSession(runtime);
    render(<AuditPage />);

    expect(await screen.findByText(/连接 · 已连接/)).toBeInTheDocument();
    await userEvent.setup().click(screen.getByRole("button", { name: /连接 · 已连接/ }));
    expect(await screen.findByText("该记录没有命令内容。")).toBeInTheDocument();
  });

  it("shows the backend verification result instead of computing its own", async () => {
    await openSession(runtime);
    const user = userEvent.setup();
    render(<AuditPage />);
    await screen.findByText(/连接 · 已连接/);

    await user.click(screen.getByRole("button", { name: "校验哈希链" }));
    expect(await screen.findByText("哈希链完整")).toBeInTheDocument();
    expect(await screen.findByText(/已校验 1 条/)).toBeInTheDocument();
  });

  it("surfaces a broken chain as a warning while keeping the records visible", async () => {
    await openSession(runtime);
    runtime.controls?.setFaults({ auditBroken: true });
    const user = userEvent.setup();
    render(<AuditPage />);
    await screen.findByText(/连接 · 已连接/);

    await user.click(screen.getByRole("button", { name: "校验哈希链" }));
    expect(await screen.findByText("哈希链校验未通过")).toBeInTheDocument();
    // The row is still listed: a broken chain never hides records.
    expect(screen.getByText(/连接 · 已连接/)).toBeInTheDocument();
    // No repair affordance exists by design.
    expect(screen.queryByRole("button", { name: /重建/ })).not.toBeInTheDocument();
  });

  it("reports an audit storage failure instead of an empty log", async () => {
    runtime.controls?.setFaults({ auditUnavailable: true });
    render(<AuditPage />);

    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent("审计存储不可用");
    });
    expect(screen.queryByText("暂无审计记录")).not.toBeInTheDocument();
  });
});
