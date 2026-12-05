import { fireEvent, render, screen, waitFor } from "@testing-library/react";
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
async function openSessionFor(runtime: MockRuntime, hostId: string) {
  const result: SessionConnectResult = await runtime.client.commands.sessionConnect(hostId);
  if (result.status === "hostKeyChallenge") {
    await runtime.client.commands.sessionResolveHostKey(result.challenge.challengeId, "trustAndSave");
  }
}

async function openSession(runtime: MockRuntime) {
  const [host] = await runtime.client.commands.hostsList();
  await openSessionFor(runtime, host.hostId);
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

  it("filters audit rows by host, session and time", async () => {
    const [firstHost] = await runtime.client.commands.hostsList();
    const secondHost = await runtime.client.commands.hostsCreate({
      label: "第二台",
      host: "second.example",
      port: 22,
      username: "second",
      authKind: "privateKey",
      keyPath: "~/.ssh/second",
    });
    await openSessionFor(runtime, firstHost.hostId);
    await openSessionFor(runtime, secondHost.hostId);

    const user = userEvent.setup();
    render(<AuditPage />);
    await waitFor(() => expect(screen.getAllByText(/连接 · 已连接/)).toHaveLength(2));

    // Host filter: only the selected host's record remains.
    await user.selectOptions(screen.getByLabelText("按主机筛选"), secondHost.hostId);
    await waitFor(() => expect(screen.getAllByText(/连接 · 已连接/)).toHaveLength(1));

    // A future start time excludes everything without deleting the records.
    fireEvent.change(screen.getByLabelText("起始时间"), { target: { value: "2099-01-01T00:00" } });
    await waitFor(() => expect(screen.getByText("没有匹配的审计记录")).toBeInTheDocument());

    await user.click(screen.getByRole("button", { name: "重置筛选" }));
    await waitFor(() => expect(screen.getAllByText(/连接 · 已连接/)).toHaveLength(2));

    // Session filter is exact and debounced; typing must not issue one query per key.
    const [session] = await runtime.client.commands.sessionsList();
    await user.type(screen.getByLabelText("按会话筛选"), session.sessionId);
    await waitFor(() => expect(screen.getAllByText(/连接 · 已连接/)).toHaveLength(1));

    // Outcome filter (PRD §5.7 决策): both records are connection/connected,
    // so "已拒绝" matches nothing without deleting any record.
    await user.selectOptions(screen.getByLabelText("按决策筛选"), "connected");
    await waitFor(() => expect(screen.getAllByText(/连接 · 已连接/)).toHaveLength(1));
    await user.selectOptions(screen.getByLabelText("按决策筛选"), "denied");
    await waitFor(() => expect(screen.getByText("没有匹配的审计记录")).toBeInTheDocument());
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
