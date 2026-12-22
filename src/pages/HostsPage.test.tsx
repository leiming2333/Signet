import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { HostInput, HostSummary } from "../bindings";
import { commandError } from "../lib/errors";
import { createMockRuntime, type MockRuntime } from "../lib/runtime/mock";
import { useHostsStore } from "../stores/hosts";
import { useRuntimeStore } from "../stores/runtime";
import HostsPage from "./HostsPage";

const baseInput: HostInput = {
  label: "测试主机",
  host: "test.example",
  port: 22,
  username: "tester",
  authKind: "privateKey",
  keyPath: "~/.ssh/test-fixture",
};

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

describe("HostsPage", () => {
  let runtime: MockRuntime;
  let onOpenWorkspace: ReturnType<typeof vi.fn<(host: HostSummary) => void>>;

  beforeEach(() => {
    useRuntimeStore.getState().dispose();
    useHostsStore.getState().reset();
    runtime = createMockRuntime({ seed: false, development: true });
    onOpenWorkspace = vi.fn<(host: HostSummary) => void>();
    install(runtime);
  });

  afterEach(() => {
    useRuntimeStore.getState().dispose();
    useHostsStore.getState().reset();
    vi.restoreAllMocks();
  });

  it("shows the empty state and adds a host without any credential field", async () => {
    const user = userEvent.setup();
    const view = render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    await screen.findByRole("heading", { name: "还没有主机" });

    await user.click(screen.getByRole("button", { name: "添加主机" }));
    const dialog = await screen.findByRole("dialog", { name: "添加主机" });
    expect(within(dialog).queryByLabelText(/密码/)).not.toBeInTheDocument();
    expect(view.container.querySelector('input[type="password"]')).toBeNull();

    await user.type(within(dialog).getByLabelText("名称"), "新主机");
    await user.type(within(dialog).getByLabelText("主机地址"), "new.example");
    await user.clear(within(dialog).getByLabelText("端口"));
    await user.type(within(dialog).getByLabelText("端口"), "2222");
    await user.type(within(dialog).getByLabelText("用户名"), "alice");
    await user.type(within(dialog).getByLabelText("私钥路径"), "~/.ssh/alice");

    await user.click(within(dialog).getByRole("button", { name: "添加主机" }));
    const card = await screen.findByRole("article", { name: "主机 新主机" });
    expect(within(card).getByText("alice@new.example:2222")).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  /**
   * Contract v1.6: the picker fills the path field and nothing else. The form
   * must never gain a credential input because a native dialog exists.
   */
  it("fills the key path from the native picker without adding a credential field", async () => {
    const user = userEvent.setup();
    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    await screen.findByRole("heading", { name: "还没有主机" });
    await user.click(screen.getByRole("button", { name: "添加主机" }));
    const dialog = await screen.findByRole("dialog", { name: "添加主机" });

    const keyPath = within(dialog).getByLabelText("私钥路径") as HTMLInputElement;
    expect(keyPath).toHaveValue("");
    await user.click(within(dialog).getByRole("button", { name: "选择文件…" }));
    await waitFor(() => expect(keyPath).toHaveValue("~/.ssh/signet-mock-key"));

    // The picker returns a path string only: still no secret input anywhere.
    expect(within(dialog).queryByLabelText(/密码|口令/)).not.toBeInTheDocument();
    expect(dialog.querySelector('input[type="password"]')).toBeNull();
  });

  it("keeps a cancelled picker from clearing what the user typed", async () => {
    const user = userEvent.setup();
    vi.spyOn(runtime.client.commands, "hostsPickKeyFile").mockResolvedValue(null);
    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    await screen.findByRole("heading", { name: "还没有主机" });
    await user.click(screen.getByRole("button", { name: "添加主机" }));
    const dialog = await screen.findByRole("dialog", { name: "添加主机" });

    const keyPath = within(dialog).getByLabelText("私钥路径") as HTMLInputElement;
    await user.type(keyPath, "~/.ssh/manual");
    await user.click(within(dialog).getByRole("button", { name: "选择文件…" }));
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "选择文件…" })).toBeEnabled());
    expect(keyPath).toHaveValue("~/.ssh/manual");
  });

  it("validates required metadata before calling the backend", async () => {
    const user = userEvent.setup();
    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    await screen.findByRole("heading", { name: "还没有主机" });
    await user.click(screen.getByRole("button", { name: "添加主机" }));
    const dialog = await screen.findByRole("dialog", { name: "添加主机" });
    await user.click(within(dialog).getByRole("button", { name: "添加主机" }));
    expect(within(dialog).getByText("请填写主机名称。")).toBeInTheDocument();
    expect(within(dialog).getByText("请填写主机地址。")).toBeInTheDocument();
    expect(within(dialog).getByText("请填写用户名。")).toBeInTheDocument();
    expect(screen.queryByRole("article")).not.toBeInTheDocument();
  });

  it("edits a host after reading its detail from the backend", async () => {
    const user = userEvent.setup();
    await runtime.client.commands.hostsCreate(baseInput);
    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    const card = await screen.findByRole("article", { name: "主机 测试主机" });
    await user.click(within(card).getByRole("button", { name: "编辑" }));
    const dialog = await screen.findByRole("dialog", { name: "编辑主机" });
    const label = within(dialog).getByLabelText("名称");
    expect(label).toHaveValue("测试主机");
    await user.clear(label);
    await user.type(label, "更新后的主机");
    await user.click(within(dialog).getByRole("button", { name: "保存修改" }));
    await screen.findByRole("article", { name: "主机 更新后的主机" });
    expect(screen.queryByRole("article", { name: "主机 测试主机" })).not.toBeInTheDocument();
  });

  it("confirms before deleting and reports the empty state afterwards", async () => {
    const user = userEvent.setup();
    await runtime.client.commands.hostsCreate(baseInput);
    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    const card = await screen.findByRole("article", { name: "主机 测试主机" });
    await user.click(within(card).getByRole("button", { name: "删除" }));
    const dialog = await screen.findByRole("dialog", { name: "删除主机" });
    await user.click(within(dialog).getByRole("button", { name: "删除主机" }));
    await screen.findByRole("heading", { name: "还没有主机" });
  });

  it("clears a stored credential from the host card after confirmation", async () => {
    const user = userEvent.setup();
    const host = await runtime.client.commands.hostsCreate(baseInput);
    await runtime.client.commands.hostsCredentialsSet(
      host.hostId,
      { type: "privateKeyPassphrase", passphrase: "fixture-not-a-real-passphrase" },
      true,
    );

    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    const card = await screen.findByRole("article", { name: "主机 测试主机" });
    expect(within(card).getByText("已保存到系统钥匙串")).toBeInTheDocument();

    await user.click(within(card).getByRole("button", { name: "清除凭据" }));
    const dialog = await screen.findByRole("dialog", { name: "清除已保存凭据" });
    expect(within(dialog).getByText(/系统钥匙串/)).toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: "清除凭据" }));

    await waitFor(() => expect(within(card).getByText("未配置")).toBeInTheDocument());
    expect(await runtime.client.commands.hostsCredentialsStatus(host.hostId)).toEqual({
      configured: false,
      persisted: false,
    });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("keeps the host and shows hostInUse when deletion is refused", async () => {
    const user = userEvent.setup();
    const host = await runtime.client.commands.hostsCreate(baseInput);
    const challenge = await runtime.client.commands.sessionConnect(host.hostId);
    if (challenge.status !== "hostKeyChallenge") throw new Error("Expected mock challenge");
    await runtime.client.commands.sessionResolveHostKey(challenge.challenge.challengeId, "trustAndSave");

    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    const card = await screen.findByRole("article", { name: "主机 测试主机" });
    await user.click(within(card).getByRole("button", { name: "删除" }));
    const dialog = await screen.findByRole("dialog", { name: "删除主机" });
    await user.click(within(dialog).getByRole("button", { name: "删除主机" }));
    const alert = await within(dialog).findByRole("alert");
    expect(alert).toHaveTextContent("主机仍有活动会话");
    expect(within(alert).getByText("错误码：hostInUse")).toBeInTheDocument();
    expect(screen.getByRole("article", { name: "主机 测试主机" })).toBeInTheDocument();
  });

  it("shows a disconnected state without offering automatic reconnect", async () => {
    const host = await runtime.client.commands.hostsCreate(baseInput);
    const challenge = await runtime.client.commands.sessionConnect(host.hostId);
    if (challenge.status !== "hostKeyChallenge") throw new Error("Expected mock challenge");
    const accepted = await runtime.client.commands.sessionResolveHostKey(challenge.challenge.challengeId, "trustAndSave");
    if (accepted.status !== "connected") throw new Error("Expected mock session");

    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    const connectedCard = await screen.findByRole("article", { name: "主机 测试主机" });
    expect(within(connectedCard).getByText("已连接")).toBeInTheDocument();

    runtime.controls?.disconnect(accepted.session.sessionId);
    const disconnectedCard = screen.getByRole("article", { name: "主机 测试主机" });
    await waitFor(() => expect(within(disconnectedCard).getByText("已断开")).toBeInTheDocument());
    expect(within(disconnectedCard).queryByRole("button", { name: /重连/ })).not.toBeInTheDocument();
    // Reconnect is a manual action inside the workspace, never an automatic one.
    expect(within(disconnectedCard).getByText(/凭据在工作区输入/)).toBeInTheDocument();
  });

  it("filters hosts by label, address or username without touching the backend", async () => {
    const user = userEvent.setup();
    await runtime.client.commands.hostsCreate({ ...baseInput, label: "生产", host: "prod.example", username: "deploy" });
    await runtime.client.commands.hostsCreate({ ...baseInput, label: "测试", host: "test.example", username: "tester" });
    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    await screen.findByRole("article", { name: "主机 生产" });
    expect(screen.getByRole("article", { name: "主机 测试" })).toBeInTheDocument();

    const search = screen.getByLabelText("搜索主机");
    await user.type(search, "prod");
    expect(screen.getByRole("article", { name: "主机 生产" })).toBeInTheDocument();
    expect(screen.queryByRole("article", { name: "主机 测试" })).not.toBeInTheDocument();
    expect(screen.getByText("1 / 2 台主机")).toBeInTheDocument();

    await user.clear(search);
    await user.type(search, "tester");
    expect(screen.getByRole("article", { name: "主机 测试" })).toBeInTheDocument();
    expect(screen.queryByRole("article", { name: "主机 生产" })).not.toBeInTheDocument();

    await user.clear(search);
    await user.type(search, "missing");
    expect(screen.getByRole("heading", { name: "没有匹配的主机" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "清除搜索" }));
    expect(screen.getByRole("article", { name: "主机 生产" })).toBeInTheDocument();
    expect(screen.getByRole("article", { name: "主机 测试" })).toBeInTheDocument();
  });

  it("closes a live session from the host card without deleting the host", async () => {
    const user = userEvent.setup();
    const host = await runtime.client.commands.hostsCreate(baseInput);
    const challenge = await runtime.client.commands.sessionConnect(host.hostId);
    if (challenge.status !== "hostKeyChallenge") throw new Error("Expected mock challenge");
    const accepted = await runtime.client.commands.sessionResolveHostKey(challenge.challenge.challengeId, "trustAndSave");
    if (accepted.status !== "connected") throw new Error("Expected mock session");

    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    const card = await screen.findByRole("article", { name: "主机 测试主机" });
    expect(within(card).getByText("已连接")).toBeInTheDocument();

    await user.click(within(card).getByRole("button", { name: "断开" }));
    const dialog = await screen.findByRole("dialog", { name: "关闭会话" });
    expect(within(dialog).getByText(/终端中的未保存输出会丢失/)).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "关闭会话" }));

    await waitFor(() => expect(within(card).getByText("未连接")).toBeInTheDocument());
    expect(within(card).queryByRole("button", { name: "断开" })).not.toBeInTheDocument();
    // The backend session is gone but the host metadata stays; reconnecting
    // requires a fresh session and does not reuse the old id.
    expect(await runtime.client.commands.sessionsList()).toEqual([]);
    expect(screen.getByRole("article", { name: "主机 测试主机" })).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("opens the workspace from the host card without collecting a secret", async () => {
    const host = await runtime.client.commands.hostsCreate(baseInput);
    const view = render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    const card = await screen.findByRole("article", { name: "主机 测试主机" });

    await userEvent.setup().click(within(card).getByRole("button", { name: "连接" }));

    expect(onOpenWorkspace).toHaveBeenCalledTimes(1);
    expect(onOpenWorkspace).toHaveBeenCalledWith(expect.objectContaining({ hostId: host.hostId }));
    // Navigation must not open a credential dialog on this page.
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(view.container.querySelector('input[type="password"]')).toBeNull();
  });

  it("fails closed with a runtime error and offers retry", () => {
    useRuntimeStore.setState({
      status: "error",
      runtime: null,
      error: {
        title: "所需能力暂不可用",
        recovery: "检查依赖和后端契约是否就绪；审批不会因此自动放行。",
        code: "unavailable",
        retryable: true,
        field: null,
        retryAfterMs: null,
      },
    });
    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    const alert = screen.getByRole("alert");
    expect(within(alert).getByRole("heading", { name: "所需能力暂不可用" })).toBeInTheDocument();
    expect(within(alert).getByText("错误码：unavailable")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "重试初始化" })).toBeInTheDocument();
    expect(screen.queryByRole("article")).not.toBeInTheDocument();
  });

  it("shows a loading state before the runtime is ready", () => {
    useRuntimeStore.setState({ status: "idle", runtime: null, error: null });
    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    expect(screen.getByRole("heading", { name: "加载中" })).toBeInTheDocument();
    expect(screen.getByText("正在初始化运行时。Mock 模式不会执行真实命令。")).toBeInTheDocument();
  });

  it("does not submit a second mutation while one is in flight", async () => {
    await runtime.client.commands.hostsCreate(baseInput);
    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    const card = await screen.findByRole("article", { name: "主机 测试主机" });
    await userEvent.setup().click(within(card).getByRole("button", { name: "删除" }));
    const dialog = await screen.findByRole("dialog", { name: "删除主机" });
    const confirm = within(dialog).getByRole("button", { name: "删除主机" });
    fireEvent.click(confirm);
    fireEvent.click(confirm);
    await screen.findByRole("heading", { name: "还没有主机" });
    expect(useHostsStore.getState().hosts).toHaveLength(0);
  });

  /**
   * Contract v2.1: the preview is read-only and importing still goes through
   * `hosts_create` with metadata only; the dialog never collects a credential.
   */
  it("imports a selected SSH config candidate through hostsCreate with metadata only", async () => {
    const user = userEvent.setup();
    const create = vi.spyOn(runtime.client.commands, "hostsCreate");
    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    await screen.findByRole("heading", { name: "还没有主机" });

    await user.click(screen.getByRole("button", { name: "从 SSH 配置导入" }));
    const dialog = await screen.findByRole("dialog", { name: "从 SSH 配置导入" });
    const web = await within(dialog).findByRole("checkbox", { name: "选择 mock-web" });
    expect(within(dialog).getByText("共 2 条候选，可导入 2 条，已选 0 条。")).toBeInTheDocument();
    expect(dialog.querySelector('input[type="password"]')).toBeNull();

    await user.click(web);
    await user.click(within(dialog).getByRole("button", { name: "导入所选（1）" }));

    expect(await within(dialog).findByText("已导入 1 台主机")).toBeInTheDocument();
    expect(create).toHaveBeenCalledTimes(1);
    expect(create).toHaveBeenCalledWith({
      label: "mock-web",
      host: "mock-web.example",
      port: 22,
      username: "deploy",
      authKind: "privateKey",
      keyPath: "~/.ssh/mock_web",
    });
    // No credential material is part of the create input.
    expect(Object.keys(create.mock.calls[0][0]).sort()).toEqual(
      ["authKind", "host", "keyPath", "label", "port", "username"],
    );

    await user.click(within(dialog).getByRole("button", { name: "关闭" }));
    expect(await screen.findByRole("article", { name: "主机 mock-web" })).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("blocks candidates whose host already exists and ignores them when selecting all", async () => {
    const user = userEvent.setup();
    await runtime.client.commands.hostsCreate({
      ...baseInput,
      label: "已有机",
      host: "mock-web.example",
      port: 22,
      username: "deploy",
    });
    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    await screen.findByRole("article", { name: "主机 已有机" });

    await user.click(screen.getByRole("button", { name: "从 SSH 配置导入" }));
    const dialog = await screen.findByRole("dialog", { name: "从 SSH 配置导入" });
    const existing = await within(dialog).findByRole("checkbox", { name: "选择 mock-web" });
    expect(existing).toBeDisabled();
    expect(
      within(dialog).getByText("已存在同一主机（地址、端口、用户名相同），不会重复创建。"),
    ).toBeInTheDocument();
    expect(within(dialog).getByText("共 2 条候选，可导入 1 条，已选 0 条。")).toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: "全选可导入" }));
    expect(within(dialog).getByRole("button", { name: "导入所选（1）" })).toBeEnabled();
    expect(existing).not.toBeChecked();
  });

  it("records a failed candidate without stopping the remaining imports", async () => {
    const user = userEvent.setup();
    const create = vi
      .spyOn(runtime.client.commands, "hostsCreate")
      .mockRejectedValueOnce(commandError("conflict"));
    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    await screen.findByRole("heading", { name: "还没有主机" });

    await user.click(screen.getByRole("button", { name: "从 SSH 配置导入" }));
    const dialog = await screen.findByRole("dialog", { name: "从 SSH 配置导入" });
    await within(dialog).findByRole("checkbox", { name: "选择 mock-web" });
    await user.click(within(dialog).getByRole("button", { name: "全选可导入" }));
    await user.click(within(dialog).getByRole("button", { name: "导入所选（2）" }));

    expect(await within(dialog).findByText("已导入 1 台主机")).toBeInTheDocument();
    const failure = await within(dialog).findByRole("alert");
    expect(failure).toHaveTextContent("1 条候选未导入");
    expect(failure).toHaveTextContent("mock-web");
    expect(failure).toHaveTextContent("conflict");
    expect(create).toHaveBeenCalledTimes(2);
    expect(create).toHaveBeenLastCalledWith({
      label: "mock-bastion",
      host: "bastion.example",
      port: 2222,
      username: "ops",
      authKind: "password",
      keyPath: null,
    });

    await user.click(within(dialog).getByRole("button", { name: "关闭" }));
    expect(await screen.findByRole("article", { name: "主机 mock-bastion" })).toBeInTheDocument();
  });

  it("shows the preview error and recovers on retry", async () => {
    const user = userEvent.setup();
    vi.spyOn(runtime.client.commands, "hostsImportSshConfig").mockRejectedValueOnce(
      commandError("internal"),
    );
    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    await screen.findByRole("heading", { name: "还没有主机" });

    await user.click(screen.getByRole("button", { name: "从 SSH 配置导入" }));
    const dialog = await screen.findByRole("dialog", { name: "从 SSH 配置导入" });
    const alert = await within(dialog).findByRole("alert");
    expect(alert).toHaveTextContent("错误码：internal");
    expect(within(dialog).queryByRole("checkbox")).not.toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: "重新读取" }));
    expect(await within(dialog).findByRole("checkbox", { name: "选择 mock-web" })).toBeInTheDocument();
    expect(within(dialog).queryByRole("alert")).not.toBeInTheDocument();
  });

  it("does not write to storage or the console", async () => {
    const user = userEvent.setup();
    const storage = vi.spyOn(Storage.prototype, "setItem");
    const log = vi.spyOn(console, "log");
    const error = vi.spyOn(console, "error");
    render(<HostsPage onOpenWorkspace={onOpenWorkspace} />);
    await screen.findByRole("heading", { name: "还没有主机" });
    await user.click(screen.getByRole("button", { name: "添加主机" }));
    const dialog = await screen.findByRole("dialog", { name: "添加主机" });
    await user.type(within(dialog).getByLabelText("名称"), "无写入主机");
    await user.type(within(dialog).getByLabelText("主机地址"), "quiet.example");
    await user.type(within(dialog).getByLabelText("用户名"), "quiet");
    await user.type(within(dialog).getByLabelText("私钥路径"), "~/.ssh/quiet");
    await user.click(within(dialog).getByRole("button", { name: "添加主机" }));
    await screen.findByRole("article", { name: "主机 无写入主机" });
    expect(storage).not.toHaveBeenCalled();
    expect(log).not.toHaveBeenCalled();
    expect(error).not.toHaveBeenCalled();
    storage.mockRestore();
    log.mockRestore();
    error.mockRestore();
  });
});
