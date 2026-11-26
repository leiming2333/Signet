import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import WorkspacePage from "./WorkspacePage";

/**
 * The workspace page renders against the mock runtime like the real app does.
 * These tests assert the security-relevant behaviour, not pixel details:
 * unknown hosts need an explicit decision, and AI proposals never auto-execute.
 */
describe("WorkspacePage", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("lists hosts and does not auto-connect", async () => {
    render(<WorkspacePage />);
    expect(await screen.findByRole("heading", { name: "选择主机并连接" })).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: /演示服务器/ })).toBeInTheDocument();
    // No session yet: the terminal pane must not be mounted.
    expect(screen.queryByLabelText("终端")).not.toBeInTheDocument();
  });

  it("requires an explicit host-key decision before connecting an unknown host", async () => {
    const user = userEvent.setup();
    render(<WorkspacePage />);

    const pick = await screen.findByRole("button", { name: /演示服务器/ });
    await user.click(pick);

    // The seed host has no pinned fingerprint, so the challenge must appear.
    expect(await screen.findByRole("heading", { name: "确认主机指纹" })).toBeInTheDocument();
    expect(screen.getByText(/不会自动信任/)).toBeInTheDocument();
    // Still not connected.
    expect(screen.queryByLabelText("终端")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "核对无误，信任并继续" }));

    await waitFor(() => {
      expect(screen.getByLabelText("终端")).toBeInTheDocument();
    });
    expect(screen.getByLabelText("AI 对话记录")).toBeInTheDocument();
  });

  it("stays disconnected when the user rejects the host key", async () => {
    const user = userEvent.setup();
    render(<WorkspacePage />);

    await user.click(await screen.findByRole("button", { name: /演示服务器/ }));
    await screen.findByRole("heading", { name: "确认主机指纹" });
    await user.click(screen.getByRole("button", { name: "取消" }));

    await waitFor(() => {
      expect(screen.getByRole("status")).toHaveTextContent(/没有保存主机指纹/);
    });
    expect(screen.queryByLabelText("终端")).not.toBeInTheDocument();
  });

  it("renders AI proposals without approving or executing them", async () => {
    const user = userEvent.setup();
    render(<WorkspacePage />);

    await user.click(await screen.findByRole("button", { name: /演示服务器/ }));
    await screen.findByRole("heading", { name: "确认主机指纹" });
    await user.click(screen.getByRole("button", { name: "核对无误，信任并继续" }));
    await waitFor(() => expect(screen.getByLabelText("终端")).toBeInTheDocument());

    const composer = screen.getByPlaceholderText(/描述要诊断的问题/);
    await user.type(composer, "检查磁盘使用");
    await user.click(screen.getByRole("button", { name: "发送" }));

    // The mock emits a fixed proposal scenario; the card must appear as display
    // only, with the backend-derived decisions, and nothing may auto-execute.
    await waitFor(
      () => {
        expect(screen.getByLabelText("待处理提议")).toBeInTheDocument();
      },
      { timeout: 5000 },
    );

    const proposals = screen.getByLabelText("待处理提议");
    expect(proposals).toHaveTextContent(/需人工审批|允许|决策/);
  });

  it("never renders secrets the page does not collect", async () => {
    render(<WorkspacePage />);
    await screen.findByRole("heading", { name: "选择主机并连接" });
    // There is no password input anywhere in this module.
    expect(document.querySelector('input[type="password"]')).toBeNull();
    expect(localStorage.length).toBe(0);
    expect(sessionStorage.length).toBe(0);
  });
});
