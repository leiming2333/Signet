import { StrictMode } from "react";
import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { MockConfirmationRequest } from "../../lib/runtime/mock/confirmation";
import { connected, mockRuntime, proposal } from "../../test/runtime-helpers";
import MockConfirmationHost from "../../pages/runtime/MockConfirmationHost";
import MockConfirmationDialog from "./MockConfirmationDialog";

describe("explicit mock system confirmation", () => {
  const runtimes: ReturnType<typeof mockRuntime>[] = [];
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => { runtimes.splice(0).forEach((runtime) => runtime.client.dispose()); vi.useRealTimers(); });

  async function request(risk: "critical" | "medium" = "critical"): Promise<MockConfirmationRequest> {
    const runtime = mockRuntime();
    runtimes.push(runtime);
    const { session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId, risk);
    const host = (await runtime.client.commands.hostsList())[0];
    return { requestId: "mock-nonce", proposal: created.proposal, host, requestedDecision: "allowOnce" };
  }

  it("renders only backend allowed decisions and defaults focus to denial", async () => {
    const value = await request();
    const decide = vi.fn();
    render(<MockConfirmationDialog request={value} onDecision={decide} onUnavailable={vi.fn()} />);
    expect(screen.getByRole("dialog", { name: "模拟系统确认" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "本对话同类不再询问" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "拒绝" })).toHaveFocus();
    fireEvent.click(screen.getByRole("button", { name: "仅本次" }));
    fireEvent.click(screen.getByRole("button", { name: "仅本次" }));
    expect(decide).toHaveBeenCalledTimes(1);
    expect(decide).toHaveBeenCalledWith(value.requestId, "allowOnce");
  });

  it("renders the three decisions for the medium fixture without HTML interpretation", async () => {
    const value = await request("medium");
    value.proposal.command = "<img src=https://example.test/track onerror=alert(1)>";
    const { container } = render(<MockConfirmationDialog request={value} onDecision={vi.fn()} onUnavailable={vi.fn()} />);
    expect(screen.getByRole("button", { name: "本对话同类不再询问" })).toBeInTheDocument();
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("pre")?.textContent).toBe(value.proposal.command);
  });

  it("traps keyboard focus, Escape denies, and restores the trigger focus", async () => {
    const value = await request();
    const trigger = document.createElement("button");
    document.body.append(trigger);
    trigger.focus();
    const decide = vi.fn();
    const view = render(<MockConfirmationDialog request={value} onDecision={decide} onUnavailable={vi.fn()} />);
    const dialog = screen.getByRole("dialog");
    fireEvent.keyDown(dialog, { key: "Tab" });
    expect(screen.getByRole("button", { name: "仅本次" })).toHaveFocus();
    fireEvent.keyDown(dialog, { key: "Tab", shiftKey: true });
    expect(screen.getByRole("button", { name: "拒绝" })).toHaveFocus();
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(decide).toHaveBeenCalledWith(value.requestId, "deny");
    view.unmount();
    expect(trigger).toHaveFocus();
    trigger.remove();
  });

  it("keeps the host alive under StrictMode and resolves only after user action", async () => {
    const runtime = mockRuntime();
    runtimes.push(runtime);
    const { session } = await connected(runtime);
    render(<StrictMode><MockConfirmationHost confirmation={runtime.confirmation} /></StrictMode>);
    const created = await proposal(runtime, session.sessionId);
    let result: Promise<import("../../bindings").ApprovalResult>;
    await act(async () => { result = runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "allowOnce" }); });
    expect(screen.getByRole("dialog", { name: "模拟系统确认" })).toBeInTheDocument();
    expect((await runtime.client.commands.auditList({ kind: "execution" })).entries).toHaveLength(0);
    vi.useRealTimers();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "拒绝" }));
    expect(await result!).toMatchObject({ status: "denied", nativeConfirmation: "denied" });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });
});
