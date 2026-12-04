import { render, screen, waitFor } from "@testing-library/react";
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

  it("loads existing settings and shows the configured flag, never the key", async () => {
    render(<SettingsPage />);
    expect(await screen.findByRole("heading", { name: "设置" })).toBeInTheDocument();
    expect(await screen.findByText("未配置")).toBeInTheDocument();
    // The page must never render a stored secret; only the boolean status.
    expect(document.querySelector('input[type="password"]')).not.toBeNull();
    expect(screen.queryByDisplayValue(/sk-/)).not.toBeInTheDocument();
  });

  it("offers model presets that fill the free-text model field", async () => {
    const user = userEvent.setup();
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    // Ollama is the default provider in the mock settings.
    const preset = await screen.findByRole("button", { name: /Qwen2\.5 Coder 7B/ });
    await user.click(preset);

    const modelInput = screen.getByLabelText("模型名称") as HTMLInputElement;
    expect(modelInput.value).toBe("qwen2.5-coder:7b");
    expect(preset).toHaveAttribute("aria-pressed", "true");
  });

  it("keeps the model field editable so unknown model names are allowed", async () => {
    const user = userEvent.setup();
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    const modelInput = screen.getByLabelText("模型名称") as HTMLInputElement;
    await user.clear(modelInput);
    await user.type(modelInput, "my-private-model:latest");
    expect(modelInput.value).toBe("my-private-model:latest");
    // Saving is still possible for a custom name.
    expect(screen.getByRole("button", { name: "保存模型设置" })).toBeEnabled();
  });

  it("switches provider and resets the base URL to that provider's default", async () => {
    const user = userEvent.setup();
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    await user.click(screen.getByRole("button", { name: "OpenAI 兼容" }));
    const baseUrl = screen.getByLabelText("Base URL") as HTMLInputElement;
    expect(baseUrl.value).toBe("https://api.openai.com/v1");

    // Presets follow the provider.
    expect(await screen.findByRole("button", { name: /GPT-4o mini/ })).toBeInTheDocument();
  });

  it("clears the API key input after submit and never stores it", async () => {
    const user = userEvent.setup();
    const storage = { local: 0, session: 0 };
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    const keyInput = screen.getByLabelText("API Key") as HTMLInputElement;
    await user.type(keyInput, "sk-test-fixture-not-a-real-key");
    await user.click(screen.getByRole("button", { name: "提交 API Key" }));

    // After submit the DOM value must be empty regardless of the outcome.
    await waitFor(() => expect(keyInput.value).toBe(""));

    storage.local = localStorage.length;
    storage.session = sessionStorage.length;
    expect(storage.local).toBe(0);
    expect(storage.session).toBe(0);
    // The secret text must not appear anywhere in the rendered document.
    expect(document.body.textContent ?? "").not.toContain("sk-test-fixture-not-a-real-key");
  });

  it("switching provider resets the model so a stale name cannot persist", async () => {
    const user = userEvent.setup();
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    await user.click(await screen.findByRole("button", { name: /Qwen2\.5 Coder 7B/ }));
    expect((screen.getByLabelText("模型名称") as HTMLInputElement).value).toBe("qwen2.5-coder:7b");

    await user.click(screen.getByRole("button", { name: "OpenAI 兼容" }));
    expect((screen.getByLabelText("模型名称") as HTMLInputElement).value).toBe("");
  });

  it("tests the saved configuration and shows latency plus a preview", async () => {
    const user = userEvent.setup();
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    const testButton = screen.getByRole("button", { name: "测试连接" });
    expect(testButton).toBeEnabled();
    await user.click(testButton);

    // In flight: repeat submissions are blocked.
    expect(await screen.findByText("正在连接模型服务…")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "测试中…" })).toBeDisabled();

    expect(await screen.findByText("自检成功：往返 120 ms")).toBeInTheDocument();
    expect(screen.getByText(/OK（模拟自检回复/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "测试连接" })).toBeEnabled();
  });

  it("maps a provider failure and keeps the test available", async () => {
    const user = userEvent.setup();
    runtime.controls?.setFaults({ model: "providerUnavailable" });
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    await user.click(screen.getByRole("button", { name: "测试连接" }));
    expect(await screen.findByText("模型服务不可达")).toBeInTheDocument();
    expect(screen.getByText("错误码：providerUnavailable")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "测试连接" })).toBeEnabled();
  });

  it("blocks the self-test while the form has unsaved changes", async () => {
    const user = userEvent.setup();
    render(<SettingsPage />);
    await screen.findByRole("heading", { name: "设置" });

    await user.type(screen.getByLabelText("模型名称"), "-edited");
    expect(screen.getByRole("button", { name: "测试连接" })).toBeDisabled();
    expect(screen.getByText(/有未保存的修改/)).toBeInTheDocument();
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
