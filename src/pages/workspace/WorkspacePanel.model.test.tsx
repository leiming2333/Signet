import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import { commandError } from "../../lib/errors";
import { mockRuntime } from "../../test/runtime-helpers";
import WorkspacePanel from "./WorkspacePanel";

/**
 * The model selector has two distinct operations and these tests lock the
 * difference, because conflating them is the bug that matters:
 *
 * - choosing a model applies it to **this session only** and must not touch the
 *   saved setting (contract v1.5 `ai_send_message.model`);
 * - "设为默认" is the only path that writes `settings_update_llm`.
 */
describe("WorkspacePanel model picker", () => {
  let runtime: ReturnType<typeof mockRuntime> | null = null;

  afterEach(() => {
    runtime?.client.dispose();
    runtime = null;
    vi.restoreAllMocks();
  });

  /** A private-key host connects in the mock without a credential prompt. */
  async function connectedPanel() {
    runtime = mockRuntime();
    const host = await runtime.client.commands.hostsCreate({
      label: "模型选择测试",
      host: "model.example",
      port: 22,
      username: "tester",
      authKind: "privateKey",
      keyPath: "~/.ssh/model-fixture",
    });
    render(
      <WorkspacePanel
        client={runtime.client}
        host={host}
        onExit={vi.fn()}
      />,
    );
    await userEvent.setup().click(
      await screen.findByRole("button", { name: "核对无误，信任并继续" }),
    );
    await waitFor(() => expect(screen.getByLabelText("终端")).toBeInTheDocument());
  }

  it("applies a model to this session without rewriting the saved default", async () => {
    const user = userEvent.setup();
    await connectedPanel();

    // Discovery succeeded in the mock, so this is a select.
    const picker = (await screen.findByLabelText("对话模型")) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe("signet-mock"));

    await user.selectOptions(picker, "qwen2.5-coder:7b");

    await waitFor(() => expect(picker.value).toBe("qwen2.5-coder:7b"));
    // The override is visible as such, and offers the explicit promotion path.
    expect(screen.getByText("仅本会话")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "设为默认" })).toBeInTheDocument();

    // The saved default is untouched: that is the whole point of v1.5.
    const stored = await runtime!.client.commands.settingsGet();
    expect(stored.llm.model).toBe("signet-mock");
  });

  it("sends the session model with the run and leaves the default alone", async () => {
    const user = userEvent.setup();
    await connectedPanel();

    const picker = (await screen.findByLabelText("对话模型")) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe("signet-mock"));
    await user.selectOptions(picker, "qwen2.5-coder:7b");

    const send = vi.spyOn(runtime!.client.commands, "aiSendMessage");
    await user.type(screen.getByPlaceholderText(/描述要诊断的问题/), "检查磁盘使用");
    await user.click(screen.getByRole("button", { name: "发送" }));

    // The override travels as the run's `model` argument, not as a settings write.
    await waitFor(() => expect(send).toHaveBeenCalled());
    expect(send.mock.calls[0]![3]).toBe("qwen2.5-coder:7b");
    const stored = await runtime!.client.commands.settingsGet();
    expect(stored.llm.model).toBe("signet-mock");
  });

  it("writes the saved default only when explicitly promoted", async () => {
    const user = userEvent.setup();
    await connectedPanel();

    const picker = (await screen.findByLabelText("对话模型")) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe("signet-mock"));
    await user.selectOptions(picker, "qwen2.5-coder:7b");
    await user.click(screen.getByRole("button", { name: "设为默认" }));

    await waitFor(async () => {
      const stored = await runtime!.client.commands.settingsGet();
      expect(stored.llm.model).toBe("qwen2.5-coder:7b");
    });
    // Provider and base URL are never changed by a model promotion.
    const stored = await runtime!.client.commands.settingsGet();
    expect(stored.llm.provider).toBe("ollama");
    expect(stored.llm.baseUrl).toBe("http://127.0.0.1:11434");
    // With the default now equal to the choice, no override remains.
    await waitFor(() => expect(screen.queryByText("仅本会话")).not.toBeInTheDocument());
    expect(await screen.findByText(/已将 qwen2\.5-coder:7b 保存为默认模型/)).toBeInTheDocument();
  });

  it("keeps the selector disabled while a run is streaming", async () => {
    const user = userEvent.setup();
    await connectedPanel();

    const picker = (await screen.findByLabelText("对话模型")) as HTMLSelectElement;
    await waitFor(() => expect(picker.disabled).toBe(false));

    await user.type(screen.getByPlaceholderText(/描述要诊断的问题/), "检查磁盘使用");
    await user.click(screen.getByRole("button", { name: "发送" }));

    // The backend pins the model when the run starts, so switching mid-run would
    // misreport which model is answering.
    await waitFor(() => expect(picker.disabled).toBe(true));
  });

  it("falls back to free-text entry when discovery is unavailable", async () => {
    const user = userEvent.setup();
    await connectedPanel();

    // Force the provider query to report "unavailable": the picker must then be a
    // text input, because a select over an empty list would silently forbid every
    // valid model name.
    runtime!.controls!.setFaults({ model: "providerUnavailable" });
    await user.click(screen.getByRole("button", { name: "刷新列表" }));

    const input = (await screen.findByLabelText("对话模型")) as HTMLInputElement;
    expect(input.tagName).toBe("INPUT");
    expect(screen.getByText("列表不可用，可直接输入")).toBeInTheDocument();

    // A typed name is accepted as the session model once committed. Free text is
    // committed on blur/Enter so the field stays editable while typing.
    await user.clear(input);
    await user.type(input, "my-private-model:latest");
    await user.tab();
    await waitFor(() => expect(input.value).toBe("my-private-model:latest"));
    expect(screen.getByText("仅本会话")).toBeInTheDocument();
  });

  it("reports a rejected promotion inline and keeps the saved default", async () => {
    const user = userEvent.setup();
    await connectedPanel();

    const picker = (await screen.findByLabelText("对话模型")) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe("signet-mock"));

    // Only the promotion path writes settings, so that is what is made to fail.
    vi.spyOn(runtime!.client.commands, "settingsUpdateLlm").mockRejectedValue(
      commandError("invalidArgument", false, { field: "model" }),
    );

    await user.selectOptions(picker, "llama3.1:8b");
    await user.click(screen.getByRole("button", { name: "设为默认" }));

    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent(/输入不符合要求/));
    // The session choice survives; the saved default does not move.
    await waitFor(() => expect(picker.value).toBe("llama3.1:8b"));
    await waitFor(async () => {
      const stored = await runtime!.client.commands.settingsGet();
      expect(stored.llm.model).toBe("signet-mock");
    });
    expect(screen.queryByText(/保存为默认模型/)).not.toBeInTheDocument();
  });
});
