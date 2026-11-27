import type { LlmProvider } from "../../bindings";

/**
 * Suggested models for the settings page.
 *
 * The contract (`LlmSettings`) only carries `provider` / `baseUrl` / `model` —
 * there is no "list available models" command, and adding one would be a
 * contract change (AGENTS.md §5). So this is a **client-side suggestion list**,
 * and the model field stays free text: any name the endpoint accepts works.
 *
 * Nothing here contacts a provider. Choosing an entry only fills the form.
 */
export type ModelPreset = {
  /** Sent verbatim as `LlmSettings.model`. */
  model: string;
  label: string;
  /** Short note shown under the field while selected. */
  note: string;
};

export type ProviderProfile = {
  provider: LlmProvider;
  label: string;
  /** Default endpoint root for this provider. */
  defaultBaseUrl: string;
  /** True when the endpoint normally requires an API key. */
  requiresApiKey: boolean;
  presets: ModelPreset[];
  help: string;
};

export const PROVIDER_PROFILES: Record<LlmProvider, ProviderProfile> = {
  openaiCompatible: {
    provider: "openaiCompatible",
    label: "OpenAI 兼容",
    defaultBaseUrl: "https://api.openai.com/v1",
    requiresApiKey: true,
    help: "任何实现 OpenAI Chat Completions 协议的服务都可以，例如 vLLM、LM Studio、OpenRouter。Base URL 填接口根路径，不要带查询参数。",
    presets: [
      { model: "gpt-4o-mini", label: "GPT-4o mini", note: "成本低，适合常规诊断" },
      { model: "gpt-4o", label: "GPT-4o", note: "能力更强，成本较高" },
      { model: "gpt-4.1", label: "GPT-4.1", note: "较新的通用模型" },
      { model: "deepseek-chat", label: "DeepSeek Chat", note: "OpenAI 兼容端点" },
      { model: "qwen2.5-coder-32b-instruct", label: "Qwen2.5 Coder 32B", note: "自建常见" },
    ],
  },
  ollama: {
    provider: "ollama",
    label: "Ollama 本地",
    defaultBaseUrl: "http://127.0.0.1:11434",
    requiresApiKey: false,
    help: "本地运行，数据不出本机。Base URL 填 Ollama 服务地址；模型名需与 `ollama list` 中的名称一致。",
    presets: [
      { model: "qwen2.5-coder:7b", label: "Qwen2.5 Coder 7B", note: "轻量，适合本机" },
      { model: "llama3.1:8b", label: "Llama 3.1 8B", note: "通用对话" },
      { model: "deepseek-r1:8b", label: "DeepSeek R1 8B", note: "推理向" },
    ],
  },
};

/** Presets for the currently selected provider. */
export function presetsFor(provider: LlmProvider): ModelPreset[] {
  return PROVIDER_PROFILES[provider].presets;
}

/** True when `model` matches a known preset, used to explain free-text values. */
export function isPresetModel(provider: LlmProvider, model: string): boolean {
  return presetsFor(provider).some((preset) => preset.model === model);
}
