import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import App from "./App";
import { useHostsStore } from "./stores/hosts";
import { useRuntimeStore } from "./stores/runtime";
import { useWorkspacesStore } from "./stores/workspaces";

describe("application shell", () => {
  beforeEach(() => {
    useRuntimeStore.getState().dispose();
    useHostsStore.getState().reset();
    useWorkspacesStore.getState().reset();
    vi.unstubAllEnvs();
  });

  afterEach(() => {
    useRuntimeStore.getState().dispose();
    useHostsStore.getState().reset();
    useWorkspacesStore.getState().reset();
    vi.restoreAllMocks();
    vi.unstubAllEnvs();
  });

  it("initializes mock runtime and shows hosts plus the audit log", async () => {
    const user = userEvent.setup();
    const storage = vi.spyOn(Storage.prototype, "setItem");
    render(<App />);

    expect(screen.getByRole("heading", { name: "加载中" })).toBeInTheDocument();
    await screen.findByRole("heading", { name: "主机" });
    await screen.findByRole("article", { name: "主机 演示服务器" });
    expect(screen.getAllByText("MOCK").length).toBeGreaterThan(0);
    expect(screen.getByText("内存模拟 · 不执行真实命令")).toBeInTheDocument();

    // Workspace without a selected host must not fabricate a session.
    await user.click(screen.getByRole("button", { name: /^工作区/ }));
    expect(screen.getByRole("heading", { name: "主机" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /^审计/ }));
    expect(await screen.findByRole("heading", { name: "审计日志" })).toBeInTheDocument();
    expect(await screen.findByText("暂无审计记录")).toBeInTheDocument();
    expect(screen.queryByRole("article", { name: "主机 演示服务器" })).not.toBeInTheDocument();
    expect(storage).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: /^主机/ }));
    await screen.findByRole("article", { name: "主机 演示服务器" });
    expect(storage).not.toHaveBeenCalled();
    storage.mockRestore();
  });

  it("opens the workspace from a host and returns to the host list", async () => {
    const user = userEvent.setup();
    render(<App />);

    const card = await screen.findByRole("article", { name: "主机 演示服务器" });
    await user.click(within(card).getByRole("button", { name: "连接" }));

    // Connecting goes through the host-key challenge for an untrusted host.
    await screen.findByRole("heading", { name: "确认主机指纹" });
    expect(screen.getByText(/不会自动信任/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "返回主机" }));
    await screen.findByRole("article", { name: "主机 演示服务器" });
  });

  it("keeps an open workspace mounted while visiting the audit page", async () => {
    const user = userEvent.setup();
    render(<App />);

    const card = await screen.findByRole("article", { name: "主机 演示服务器" });
    await user.click(within(card).getByRole("button", { name: "连接" }));
    await screen.findByRole("heading", { name: "确认主机指纹" });

    await user.click(screen.getByRole("button", { name: /^审计/ }));
    await screen.findByRole("heading", { name: "审计日志" });
    const layer = document.querySelector(".workspace-view");
    expect(layer).not.toBeNull();
    expect(layer).toHaveAttribute("aria-hidden", "true");

    await user.click(screen.getByRole("button", { name: /^工作区/ }));
    expect(await screen.findByRole("heading", { name: "确认主机指纹" })).toBeInTheDocument();
  });

  it("does not silently fall back to mock when real mode is selected", async () => {
    vi.stubEnv("VITE_BACKEND_MODE", "real");
    render(<App />);

    const alert = await screen.findByRole("alert");
    expect(within(alert).getByRole("heading", { name: "所需能力暂不可用" })).toBeInTheDocument();
    expect(within(alert).getByText("错误码：unavailable")).toBeInTheDocument();
    expect(screen.getAllByText("REAL").length).toBeGreaterThan(0);
    expect(screen.getByText("真实后端 · 逐项审批")).toBeInTheDocument();
    expect(screen.queryByRole("article", { name: "主机 演示服务器" })).not.toBeInTheDocument();
  });
});
