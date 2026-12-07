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
 * - choosing a provider + model applies it to **this session only** and must not
 *   touch the saved setting (contract v2.0 `ai_send_message.providerId/model`);
 * - "设为默认" is the only path that writes `settings_update_llm`.
 *
 * Every option is an already-saved pair; there is no free-text model entry in
 * the chat pane.
 */
describe("WorkspacePanel model picker", () => {
  let runtime: ReturnType<typeof mockRuntime> | null = null;

  afterEach(() => {
    runtime?.client.dispose();
    runtime = null;
    vi.restoreAllMocks();
  });

  /** A private-key host connects in the mock without a credential prompt. */
  async function connectedPanel(
    configure?: (runtime: ReturnType<typeof mockRuntime>) => Promise<void>,
  ) {
    runtime = mockRuntime();
    if (configure) await configure(runtime);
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

  const pair = (providerId: string, model: string) => JSON.stringify([providerId, model]);

  async function defaultProvider() {
    return (await runtime!.client.commands.settingsGet()).llm.providers[0];
  }

  it("applies a pair to this session without rewriting the saved default", async () => {
    const user = userEvent.setup();
    await connectedPanel();
    const provider = await defaultProvider();

    const picker = (await screen.findByLabelText("对话模型")) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe(pair(provider.providerId, "signet-mock")));

    await user.selectOptions(picker, pair(provider.providerId, "qwen2.5-coder:7b"));

    await waitFor(() =>
      expect(picker.value).toBe(pair(provider.providerId, "qwen2.5-coder:7b")),
    );
    // The override is visible as such, and offers the explicit promotion path.
    expect(screen.getByText("仅本会话")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "设为默认" })).toBeInTheDocument();

    // The saved default is untouched: that is the whole point of the override.
    const stored = await runtime!.client.commands.settingsGet();
    expect(stored.llm.defaultModel).toBe("signet-mock");
  });

  it("sends the session pair with the run and leaves the default alone", async () => {
    const user = userEvent.setup();
    await connectedPanel();
    const provider = await defaultProvider();

    const picker = (await screen.findByLabelText("对话模型")) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe(pair(provider.providerId, "signet-mock")));
    await user.selectOptions(picker, pair(provider.providerId, "qwen2.5-coder:7b"));

    const send = vi.spyOn(runtime!.client.commands, "aiSendMessage");
    await user.type(screen.getByPlaceholderText(/描述要诊断的问题/), "检查磁盘使用");
    await user.click(screen.getByRole("button", { name: "发送" }));

    // The pair travels as the run's arguments, not as a settings write.
    await waitFor(() => expect(send).toHaveBeenCalled());
    expect(send.mock.calls[0]![3]).toBe(provider.providerId);
    expect(send.mock.calls[0]![4]).toBe("qwen2.5-coder:7b");
    const stored = await runtime!.client.commands.settingsGet();
    expect(stored.llm.defaultModel).toBe("signet-mock");
  });

  it("writes the saved default only when explicitly promoted", async () => {
    const user = userEvent.setup();
    await connectedPanel();
    const provider = await defaultProvider();

    const picker = (await screen.findByLabelText("对话模型")) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe(pair(provider.providerId, "signet-mock")));
    await user.selectOptions(picker, pair(provider.providerId, "qwen2.5-coder:7b"));
    await user.click(screen.getByRole("button", { name: "设为默认" }));

    await waitFor(async () => {
      const stored = await runtime!.client.commands.settingsGet();
      expect(stored.llm.defaultModel).toBe("qwen2.5-coder:7b");
    });
    // The provider is addressed by id; its endpoint is not re-sent or changed.
    const stored = await runtime!.client.commands.settingsGet();
    expect(stored.llm.defaultProviderId).toBe(provider.providerId);
    expect(stored.llm.providers[0].baseUrl).toBe("http://127.0.0.1:11434");
    // With the default now equal to the choice, no override remains.
    await waitFor(() => expect(screen.queryByText("仅本会话")).not.toBeInTheDocument());
    expect(await screen.findByText(/已将 Ollama 本地 \/ qwen2\.5-coder:7b 保存为默认模型/)).toBeInTheDocument();
  });

  it("keeps the selector disabled while a run is streaming", async () => {
    const user = userEvent.setup();
    await connectedPanel();

    const picker = (await screen.findByLabelText("对话模型")) as HTMLSelectElement;
    await waitFor(() => expect(picker.disabled).toBe(false));

    await user.type(screen.getByPlaceholderText(/描述要诊断的问题/), "检查磁盘使用");
    await user.click(screen.getByRole("button", { name: "发送" }));

    // The backend pins the pair when the run starts, so switching mid-run would
    // misreport which model is answering.
    await waitFor(() => expect(picker.disabled).toBe(true));
  });

  it("marks a provider that still needs an API key", async () => {
    const user = userEvent.setup();
    await connectedPanel(async (instance) => {
      const created = await instance.client.commands.settingsCreateProvider({
        label: "远端 OpenAI",
        kind: "openaiCompatible",
        baseUrl: "https://api.example.test/v1",
      });
      const provider = created.llm.providers.find((item) => item.label === "远端 OpenAI")!;
      await instance.client.commands.settingsUpdateProviderModels(provider.providerId, ["gpt-4o"]);
    });
    const openai = (await runtime!.client.commands.settingsGet()).llm.providers.find(
      (provider) => provider.label === "远端 OpenAI",
    )!;

    const picker = (await screen.findByLabelText("对话模型")) as HTMLSelectElement;
    await user.selectOptions(picker, pair(openai.providerId, "gpt-4o"));

    // The warning belongs to the active provider, not to the saved default.
    expect(await screen.findByText("缺 API Key")).toBeInTheDocument();
  });

  it("reports a rejected promotion inline and keeps the saved default", async () => {
    const user = userEvent.setup();
    await connectedPanel();
    const provider = await defaultProvider();

    const picker = (await screen.findByLabelText("对话模型")) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe(pair(provider.providerId, "signet-mock")));

    // Only the promotion path writes settings, so that is what is made to fail.
    vi.spyOn(runtime!.client.commands, "settingsUpdateLlm").mockRejectedValue(
      commandError("invalidArgument", false, { field: "model" }),
    );

    await user.selectOptions(picker, pair(provider.providerId, "llama3.1:8b"));
    await user.click(screen.getByRole("button", { name: "设为默认" }));

    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent(/输入不符合要求/));
    // The session choice survives; the saved default does not move.
    await waitFor(() =>
      expect(picker.value).toBe(pair(provider.providerId, "llama3.1:8b")),
    );
    await waitFor(async () => {
      const stored = await runtime!.client.commands.settingsGet();
      expect(stored.llm.defaultModel).toBe("signet-mock");
    });
    expect(screen.queryByText(/保存为默认模型/)).not.toBeInTheDocument();
  });
});
