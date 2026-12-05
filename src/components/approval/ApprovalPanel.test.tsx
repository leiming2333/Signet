import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { connected, mockRuntime, proposal } from "../../test/runtime-helpers";
import type { MockRuntime } from "../../lib/runtime/mock";
import ApprovalPanel from "./ApprovalPanel";
import MockConfirmationHost from "../runtime/MockConfirmationHost";

describe("ApprovalPanel integration with the mock backend", () => {
  let runtime: MockRuntime;
  beforeEach(() => { vi.useFakeTimers(); runtime = mockRuntime(); });
  afterEach(() => { runtime.client.dispose(); vi.useRealTimers(); });

  async function flush() {
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
  }

  it("submits denial, shows a read-only denied result, and creates no execution", async () => {
    const { host, session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId, "critical");
    const onResolved = vi.fn();
    render(
      <ApprovalPanel
        client={runtime.client}
        proposal={created.proposal}
        host={host}
        activeSessionId={session.sessionId}
        onResolved={onResolved}
      />,
    );
    expect(screen.queryByRole("button", { name: "本对话同类不再询问" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "拒绝" }));
    await flush();
    expect(onResolved).toHaveBeenCalledWith(expect.objectContaining({ status: "denied", nativeConfirmation: "notRequired" }));
    expect(screen.getByRole("status")).toHaveTextContent("拒绝已生效，没有执行");
    expect((await runtime.client.commands.auditList({ kind: "execution" })).entries).toHaveLength(0);
  });

  it("requires the explicit simulated system confirmation before an allowOnce result", async () => {
    const { host, session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId, "critical");
    const onResolved = vi.fn();
    render(
      <>
        <ApprovalPanel client={runtime.client} proposal={created.proposal} host={host} activeSessionId={session.sessionId} onResolved={onResolved} />
        <MockConfirmationHost confirmation={runtime.confirmation} />
      </>,
    );
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "仅本次" }));
    await flush();
    const dialog = screen.getByRole("dialog", { name: "模拟系统确认" });
    expect(within(dialog).queryByRole("button", { name: "本对话同类不再询问" })).not.toBeInTheDocument();
    expect(onResolved).not.toHaveBeenCalled();
    expect(screen.getByText(/等待后端确认/)).toBeInTheDocument();
    expect(screen.queryByText(/执行中/)).not.toBeInTheDocument();

    fireEvent.click(within(dialog).getByRole("button", { name: "仅本次" }));
    await flush();
    expect(onResolved).toHaveBeenCalledWith(expect.objectContaining({ status: "approved", confirmedBy: "nativeDialog", nativeConfirmation: "confirmed" }));
    expect(screen.getByRole("status")).toHaveTextContent("后端已批准");
    expect(screen.getByRole("status")).toHaveTextContent("此卡片不会执行命令");
    expect(screen.queryByText(/执行中/)).not.toBeInTheDocument();
  });

  it("turns a cancelled simulated confirmation into a denial without execution", async () => {
    const { host, session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId, "medium");
    const onResolved = vi.fn();
    render(
      <>
        <ApprovalPanel client={runtime.client} proposal={created.proposal} host={host} activeSessionId={session.sessionId} onResolved={onResolved} />
        <MockConfirmationHost confirmation={runtime.confirmation} />
      </>,
    );
    fireEvent.click(screen.getByRole("button", { name: "本对话同类不再询问" }));
    await flush();
    const dialog = screen.getByRole("dialog", { name: "模拟系统确认" });
    fireEvent.click(within(dialog).getByRole("button", { name: "拒绝" }));
    await flush();
    expect(onResolved).toHaveBeenCalledWith(expect.objectContaining({ status: "denied", nativeConfirmation: "denied" }));
    expect(screen.getByRole("status")).toHaveTextContent("系统确认被取消，等同拒绝");
    expect((await runtime.client.commands.auditList({ kind: "execution" })).entries).toHaveLength(0);
  });

  it("reports unavailable confirmation and never auto-retries approval", async () => {
    runtime.controls!.setFaults({ confirmationUnavailable: true });
    const { host, session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId, "medium");
    const onError = vi.fn();
    render(
      <ApprovalPanel client={runtime.client} proposal={created.proposal} host={host} activeSessionId={session.sessionId} onError={onError} />,
    );
    fireEvent.click(screen.getByRole("button", { name: "仅本次" }));
    await flush();
    expect(onError).toHaveBeenCalledWith(expect.objectContaining({ code: "unavailable" }));
    expect(screen.getByRole("alert")).toHaveTextContent("所需能力暂不可用");
    for (const button of screen.getAllByRole("button")) expect(button).toBeDisabled();
    expect((await runtime.client.commands.auditList({ kind: "execution" })).entries).toHaveLength(0);
  });

  it("refuses to submit a proposal from another session", async () => {
    const { host, session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId, "critical");
    const spy = vi.spyOn(runtime.client.commands, "approvalDecide");
    render(<ApprovalPanel client={runtime.client} proposal={created.proposal} host={host} activeSessionId="different-session" />);
    expect(screen.getByRole("alert")).toHaveTextContent("不属于当前活动会话");
    for (const button of screen.getAllByRole("button")) expect(button).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "仅本次" }));
    expect(spy).not.toHaveBeenCalled();
  });

  it("disables approval locally once the displayed expiry has passed", async () => {
    const { host, session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId, "critical");
    const spy = vi.spyOn(runtime.client.commands, "approvalDecide");
    render(<ApprovalPanel client={runtime.client} proposal={created.proposal} host={host} activeSessionId={session.sessionId} />);
    await act(async () => { await vi.advanceTimersByTimeAsync(120_000); });
    expect(screen.getByRole("button", { name: "仅本次" })).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "仅本次" }));
    expect(spy).not.toHaveBeenCalled();
  });
});