import { StrictMode } from "react";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import RuntimeHarness from "./RuntimeHarness";

describe("browser-only runtime verification", () => {
  it("connects, shows a real approval card, waits for explicit confirmation, denies, disconnects and reconnects", async () => {
    const user = userEvent.setup();
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(true);
    const storage = vi.spyOn(Storage.prototype, "setItem");
    const view = render(<StrictMode><RuntimeHarness /></StrictMode>);
    expect(screen.getByRole("heading", { name: "加载中" })).toBeInTheDocument();
    await screen.findByRole("heading", { name: "尚无模拟会话" });
    await user.click(screen.getByRole("button", { name: "连接模拟主机" }));
    await screen.findByRole("heading", { name: "模拟会话就绪" });
    expect(confirm).toHaveBeenCalledTimes(1);

    await user.click(screen.getByRole("button", { name: "生成高危提议" }));
    await screen.findByRole("heading", { name: "命令审批" });
    expect(screen.getByRole("button", { name: "生成高危提议" })).toBeDisabled();
    const card = screen.getByRole("article", { name: "命令审批" });
    expect(within(card).queryByRole("button", { name: "本对话同类不再询问" })).not.toBeInTheDocument();
    expect(screen.queryByRole("dialog", { name: "模拟系统确认" })).not.toBeInTheDocument();
    expect(screen.queryByText(/执行中/)).not.toBeInTheDocument();

    await user.click(within(card).getByRole("button", { name: "仅本次" }));
    const dialog = await screen.findByRole("dialog", { name: "模拟系统确认" });
    expect(within(dialog).queryByRole("button", { name: "本对话同类不再询问" })).not.toBeInTheDocument();
    expect(screen.getByText(/等待后端确认/)).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "拒绝" }));
    await screen.findByText("模拟记录：提议 1 · 审批 1 · 执行 0");
    expect(screen.getByRole("article", { name: "命令审批" })).toHaveTextContent("系统确认被取消，等同拒绝");
    expect(screen.getByRole("button", { name: "生成高危提议" })).toBeEnabled();

    await user.click(screen.getByRole("button", { name: "模拟断线" }));
    await screen.findByRole("heading", { name: "会话断线" });
    expect(screen.queryByRole("article", { name: "命令审批" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "生成高危提议" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "手动重连" }));
    await screen.findByText("已创建新模拟会话。旧会话、旧提议和旧确认不能复用。");
    expect(screen.queryByRole("article", { name: "命令审批" })).not.toBeInTheDocument();
    expect(storage).not.toHaveBeenCalled();
    expect(confirm).toHaveBeenCalledTimes(1);
    view.unmount();
  });

  it("reports real-mode unavailability without silently switching to mock", async () => {
    vi.stubEnv("VITE_BACKEND_MODE", "real");
    const view = render(<RuntimeHarness />);
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("所需能力暂不可用"));
    expect(screen.getByText("REAL · 当前契约未就绪")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "连接模拟主机" })).toBeDisabled();
    view.unmount();
    vi.unstubAllEnvs();
  });
});