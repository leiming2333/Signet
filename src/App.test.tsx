import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import App from "./App";
import { useHostsStore } from "./stores/hosts";
import { useRuntimeStore } from "./stores/runtime";

describe("application shell", () => {
  beforeEach(() => {
    useRuntimeStore.getState().dispose();
    useHostsStore.getState().reset();
    vi.unstubAllEnvs();
  });

  afterEach(() => {
    useRuntimeStore.getState().dispose();
    useHostsStore.getState().reset();
    vi.restoreAllMocks();
    vi.unstubAllEnvs();
  });

  it("initializes mock runtime, shows hosts, and keeps unimplemented views explicit", async () => {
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
    expect(screen.getByRole("heading", { name: "审计" })).toBeInTheDocument();
    expect(screen.getByText("本阶段未实现")).toBeInTheDocument();
    expect(screen.getByText("audit_list")).toBeInTheDocument();
    expect(screen.queryByRole("article", { name: "主机 演示服务器" })).not.toBeInTheDocument();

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

  it("does not silently fall back to mock when real mode is selected", async () => {
    vi.stubEnv("VITE_BACKEND_MODE", "real");
    render(<App />);

    const alert = await screen.findByRole("alert");
    expect(within(alert).getByRole("heading", { name: "所需能力暂不可用" })).toBeInTheDocument();
    expect(within(alert).getByText("错误码：unavailable")).toBeInTheDocument();
    expect(screen.getAllByText("REAL").length).toBeGreaterThan(0);
    expect(screen.getByText("真实后端 · 契约未就绪")).toBeInTheDocument();
    expect(screen.queryByRole("article", { name: "主机 演示服务器" })).not.toBeInTheDocument();
  });
});
