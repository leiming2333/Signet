import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { createMockRuntime, type MockRuntime } from "../lib/runtime/mock";
import { useRuntimeStore } from "../stores/runtime";
import SettingsPage from "./SettingsPage";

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

/** Opens the create form and picks one template by its leading label. */
async function startTemplate(
  user: ReturnType<typeof userEvent.setup>,
  label: RegExp,
) {
  await user.click(screen.getByRole("button", { name: "添加供应商" }));
  const templates = screen.getByRole("group", { name: "供应商模板" });
  await user.click(within(templates).getByRole("button", { name: label }));
}

describe("SettingsPage", () => {
  let runtime: MockRuntime;

  beforeEach(() => {
    useRuntimeStore.getState().dispose();
    runtime = createMockRuntime({ seed: false, development: true });
    install(runtime);
  });

  afterEach(() => {
    useRuntimeStore.getState().dispose();
    localStorage.clear();
    sessionStorage.clear();
  });

  it("loads the saved provider and only ever shows the key flag", async () => {
    render(<SettingsPage />);
    expect(await screen.findByRole("heading", { name: "设置" })).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "Ollama 本地（默认）" })).toBeInTheDocument();
    expect(await screen.findByText("未配置")).toBeInTheDocument();
    // The page must never render a stored secret; only the boolean status.
    expect(document.querySelector('input[type="password"]')).not.toBeNull();
    expect(screen.queryByDisplayValue(/sk-/)).not.toBeInTheDocument();
  });

  it("adds a provider from a template and leaves the default untouched", async () => {
    const user = userEvent.setup();
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    await startTemplate(user, /^OpenAI/);
    // The template only fills the form; it does not contact the provider.
    expect((screen.getByLabelText("供应商名称") as HTMLInputElement).value).toBe("OpenAI");
    expect((screen.getByLabelText("Base URL") as HTMLInputElement).value).toBe(
      "https://api.openai.com/v1",
    );

    await user.click(screen.getByRole("button", { name: "保存供应商" }));
    expect(await screen.findByRole("button", { name: "OpenAI" })).toBeInTheDocument();

    const stored = await runtime.client.commands.settingsGet();
    expect(stored.llm.providers.map((provider) => provider.label)).toEqual([
      "Ollama 本地",
      "OpenAI",
    ]);
    // Adding a provider never silently takes over the working default.
    expect(stored.llm.defaultProviderId).toBe(stored.llm.providers[0].providerId);
    expect(stored.llm.defaultModel).toBe("signet-mock");
  });

  it("manages a provider's model list and saves it explicitly", async () => {
    const user = userEvent.setup();
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    const input = screen.getByLabelText("新增模型名");
    await user.type(input, "my-private-model:latest");
    await user.click(screen.getByRole("button", { name: "添加" }));
    expect(screen.getByText("my-private-model:latest")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "保存模型清单" }));
    expect(await screen.findByText(/模型清单已保存。对话面板/)).toBeInTheDocument();

    const stored = await runtime.client.commands.settingsGet();
    expect(stored.llm.providers[0].models).toContain("my-private-model:latest");
  });

  it("imports discovered models only after an explicit import and save", async () => {
    const user = userEvent.setup();
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    // A fresh Ollama provider starts with an empty list, so every discovered
    // model is importable. The seeded provider already has them.
    await startTemplate(user, /^Ollama 本地/);
    const name = screen.getByLabelText("供应商名称");
    await user.clear(name);
    await user.type(name, "备用 Ollama");
    await user.click(screen.getByRole("button", { name: "保存供应商" }));
    await screen.findByRole("button", { name: /^备用 Ollama/ });

    await user.click(screen.getByRole("button", { name: "从提供方获取模型" }));
    expect(await screen.findByText("提供方模型（3）")).toBeInTheDocument();
    // Discovery alone changes nothing.
    expect(
      (await runtime.client.commands.settingsGet()).llm.providers.find(
        (provider) => provider.label === "备用 Ollama",
      )?.models,
    ).toEqual([]);

    await user.click(screen.getByRole("button", { name: "全部导入" }));
    await user.click(screen.getByRole("button", { name: "保存模型清单" }));
    await screen.findByText(/模型清单已保存。对话面板/);

    const stored = await runtime.client.commands.settingsGet();
    expect(
      stored.llm.providers.find((provider) => provider.label === "备用 Ollama")?.models,
    ).toEqual(["deepseek-r1:8b", "llama3.1:8b", "qwen2.5-coder:7b"]);
  });

  it("submits an API key once, clears the input and never stores the secret", async () => {
    const user = userEvent.setup();
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    await startTemplate(user, /^OpenAI/);
    await user.click(screen.getByRole("button", { name: "保存供应商" }));
    await screen.findByRole("button", { name: "OpenAI" });

    const keyInput = screen.getByLabelText("API Key") as HTMLInputElement;
    await user.type(keyInput, "sk-test-fixture-not-a-real-key");
    await user.click(screen.getByRole("button", { name: "提交 API Key" }));

    // After submit the DOM value must be empty regardless of the outcome.
    await waitFor(() => expect(keyInput.value).toBe(""));
    expect(localStorage.length).toBe(0);
    expect(sessionStorage.length).toBe(0);
    // The secret text must not appear anywhere in the rendered document.
    expect(document.body.textContent ?? "").not.toContain("sk-test-fixture-not-a-real-key");

    const stored = await runtime.client.commands.settingsGet();
    expect(stored.llm.providers.find((provider) => provider.label === "OpenAI")?.apiKeyConfigured).toBe(
      true,
    );
  });

  it("tests a saved model and shows latency plus a preview", async () => {
    const user = userEvent.setup();
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    const row = within(screen.getByRole("list", { name: "模型清单" }))
      .getByText("signet-mock")
      .closest("li")!;
    await user.click(within(row).getByRole("button", { name: "测试" }));

    expect(await screen.findByText("正在连接模型服务…")).toBeInTheDocument();
    expect(await screen.findByText("自检成功：signet-mock · 往返 120 ms")).toBeInTheDocument();
    expect(screen.getByText(/OK（模拟自检：signet-mock/)).toBeInTheDocument();
  });

  it("maps a provider failure and keeps the test available", async () => {
    const user = userEvent.setup();
    runtime.controls?.setFaults({ model: "providerUnavailable" });
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    const row = within(screen.getByRole("list", { name: "模型清单" }))
      .getByText("signet-mock")
      .closest("li")!;
    await user.click(within(row).getByRole("button", { name: "测试" }));

    expect(await screen.findByText("模型服务不可达（signet-mock）")).toBeInTheDocument();
    expect(screen.getByText("错误码：providerUnavailable")).toBeInTheDocument();
    expect(within(row).getByRole("button", { name: "测试" })).toBeEnabled();
  });

  it("saves the default provider + model and protects the default from removal", async () => {
    const user = userEvent.setup();
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    await user.selectOptions(screen.getByLabelText("默认模型"), "qwen2.5-coder:7b");
    await user.click(screen.getByRole("button", { name: "保存默认模型" }));
    await screen.findByText(/默认模型已保存/);

    const stored = await runtime.client.commands.settingsGet();
    expect(stored.llm.defaultModel).toBe("qwen2.5-coder:7b");

    const row = within(screen.getByRole("list", { name: "模型清单" }))
      .getByText("qwen2.5-coder:7b")
      .closest("li")!;
    expect(within(row).getByRole("button", { name: "移除" })).toBeDisabled();
  });

  it("deletes a provider after confirmation and clears a default that pointed at it", async () => {
    const user = userEvent.setup();
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    await user.click(screen.getByRole("button", { name: "删除供应商" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/删除供应商「Ollama 本地」/)).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "删除供应商" }));

    await waitFor(async () => {
      const stored = await runtime.client.commands.settingsGet();
      expect(stored.llm.providers).toEqual([]);
      expect(stored.llm.defaultProviderId).toBeNull();
      expect(stored.llm.defaultModel).toBe("");
    });
    expect(await screen.findByText(/还没有保存的供应商/)).toBeInTheDocument();
    expect(screen.getByText("先添加供应商和模型。")).toBeInTheDocument();
  });

  it("asks before discarding unsaved provider edits when switching selection", async () => {
    const user = userEvent.setup();
    // A second provider makes the switch possible; create it through the
    // backend so this test stays about the unsaved-change guard.
    await runtime.client.commands.settingsCreateProvider({
      label: "备用",
      kind: "ollama",
      baseUrl: "http://127.0.0.1:11435",
    });
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    await user.click(screen.getByRole("button", { name: "Ollama 本地（默认）" }));
    const name = screen.getByLabelText("供应商名称");
    await user.clear(name);
    await user.type(name, "改名");

    await user.click(screen.getByRole("button", { name: "备用" }));
    let dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("放弃未保存的修改？")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "取消" }));
    expect((screen.getByLabelText("供应商名称") as HTMLInputElement).value).toBe("改名");

    await user.click(screen.getByRole("button", { name: "备用" }));
    dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "放弃并切换" }));
    await waitFor(() =>
      expect((screen.getByLabelText("供应商名称") as HTMLInputElement).value).toBe("备用"),
    );
  });

  it("shows the backend policy version and audit key status read-only", async () => {
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    expect(await screen.findByText("mock-policy-v1")).toBeInTheDocument();
    expect(screen.getByText("可用")).toBeInTheDocument();
    // No controls: the frontend cannot rotate the key or edit the policy here.
    expect(screen.queryByRole("button", { name: /策略|审计/ })).not.toBeInTheDocument();
  });

  it("explains that an unavailable audit key blocks AI tools but not the terminal", async () => {
    runtime.controls?.setFaults({ auditKeyUnavailable: true });
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    expect(await screen.findByText("不可用")).toBeInTheDocument();
    expect(screen.getByText(/AI 工具执行会被阻止/)).toBeInTheDocument();
    expect(screen.getByText(/手工终端仍可使用/)).toBeInTheDocument();
  });
});
