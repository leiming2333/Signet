import type { LlmProviderKind } from "../../bindings";

/**
 * Starting points for a **new** saved provider (contract v2.0).
 *
 * Templates only fill the form. Nothing here contacts a provider, and the
 * template is not stored: after saving, the provider is an ordinary record with
 * its own label, protocol, endpoint and user-managed model list.
 *
 * OpenAI, DeepSeek, OpenRouter and self-hosted servers all speak the same
 * OpenAI-compatible protocol, so they differ only in their default endpoint.
 */
export type ProviderTemplate = {
  /** Stable key for tests and `aria-pressed`; never persisted. */
  id: string;
  /** Suggested provider label; the user may change it. */
  label: string;
  kind: LlmProviderKind;
  baseUrl: string;
  /** True when the endpoint normally requires an API key. */
  requiresApiKey: boolean;
  help: string;
};

export const PROVIDER_TEMPLATES: ProviderTemplate[] = [
  {
    id: "ollama",
    label: "Ollama 本地",
    kind: "ollama",
    baseUrl: "http://127.0.0.1:11434",
    requiresApiKey: false,
    help: "本地运行，数据不出本机。模型清单需与 `ollama list` 中的名称一致。",
  },
  {
    id: "openai",
    label: "OpenAI",
    kind: "openaiCompatible",
    baseUrl: "https://api.openai.com/v1",
    requiresApiKey: true,
    help: "使用 OpenAI Chat Completions 协议。Base URL 填接口根路径，不要带查询参数。",
  },
  {
    id: "deepseek",
    label: "DeepSeek",
    kind: "openaiCompatible",
    baseUrl: "https://api.deepseek.com/v1",
    requiresApiKey: true,
    help: "DeepSeek 的 OpenAI 兼容端点。模型清单可手动填写，也可从提供方导入。",
  },
  {
    id: "openrouter",
    label: "OpenRouter",
    kind: "openaiCompatible",
    baseUrl: "https://openrouter.ai/api/v1",
    requiresApiKey: true,
    help: "聚合多家模型的 OpenAI 兼容端点。模型名通常包含提供方前缀。",
  },
  {
    id: "custom",
    label: "自定义兼容服务",
    kind: "openaiCompatible",
    baseUrl: "",
    requiresApiKey: true,
    help: "vLLM、LM Studio 或其他 OpenAI 兼容服务。请填写接口根路径。",
  },
];

export function providerKindLabel(kind: LlmProviderKind): string {
  return kind === "ollama" ? "Ollama" : "OpenAI 兼容";
}
