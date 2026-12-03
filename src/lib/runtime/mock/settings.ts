import type { AppSettings, LlmSettingsInput } from "../../../bindings";
import { commandError } from "../../errors";
import type { MockFaults } from "./faults";
import { assertKnownFields, clone } from "./support";

export function createSettings(faults: () => MockFaults) {
  const value: AppSettings = {
    llm: { provider: "ollama", baseUrl: "http://127.0.0.1:11434", model: "sshai-mock", apiKeyConfigured: false },
    policyVersion: "mock-policy-v1", auditKeyStatus: "available",
  };
  const view = (): AppSettings => clone({ ...value, auditKeyStatus: faults().auditKeyUnavailable ? "unavailable" : "available" });

  /** Mirrors the Rust validation: a missing model or key never reaches a provider. */
  const requireModel = () => {
    if (!value.llm.model || (value.llm.provider === "openaiCompatible" && !value.llm.apiKeyConfigured)) {
      throw commandError("providerNotConfigured");
    }
    const error = faults().model;
    if (error !== "none") throw commandError(error, error !== "providerAuthFailed", error === "providerRateLimited" ? { retryAfterMs: 1000 } : undefined);
  };

  return {
    dispose() { value.llm.apiKeyConfigured = false; },
    requireModel,
    commands: {
      settingsGet: async () => view(),
      settingsUpdateLlm: async (input: LlmSettingsInput) => {
        assertKnownFields(input, ["provider", "baseUrl", "model"] satisfies Array<keyof LlmSettingsInput>);
        if (!input || (input.provider !== "ollama" && input.provider !== "openaiCompatible") ||
          typeof input.model !== "string" || !input.model.trim() || typeof input.baseUrl !== "string") {
          throw commandError("invalidProvider");
        }
        let url: URL;
        try { url = new URL(input.baseUrl); } catch { throw commandError("invalidProvider", false, { field: "baseUrl" }); }
        const local = url.hostname === "localhost" || url.hostname === "[::1]" || /^127\.(?:\d{1,3}\.){2}\d{1,3}$/.test(url.hostname);
        // Base URLs are endpoint roots: query strings and fragments are not
        // retained, since they may carry unrecognised credential parameters.
        if (!['http:', 'https:'].includes(url.protocol) || (!local && url.protocol !== "https:") ||
          url.username || url.password || url.search || url.hash) {
          throw commandError("invalidProvider", false, { field: "baseUrl" });
        }
        if (value.llm.provider !== input.provider || value.llm.baseUrl !== input.baseUrl.trim()) value.llm.apiKeyConfigured = false;
        value.llm.provider = input.provider;
        value.llm.baseUrl = input.baseUrl.trim();
        value.llm.model = input.model.trim();
        return view();
      },
      settingsSetApiKey: async (apiKey: string) => {
        if (typeof apiKey !== "string" || apiKey.length < 1 || apiKey.length > 8192) throw commandError("invalidArgument", false, { field: "apiKey" });
        value.llm.apiKeyConfigured = true;
        return view();
      },
      settingsClearApiKey: async () => {
        value.llm.apiKeyConfigured = false;
        return view();
      },
      settingsTestLlm: async () => {
        // Same validation order as Rust: saved config first, then the provider
        // failure fixtures. Nothing is persisted and no conversation is touched.
        requireModel();
        const latencyMs = 120;
        await new Promise((resolve) => setTimeout(resolve, latencyMs));
        return { latencyMs, replyPreview: "OK（模拟自检回复，未联网）" };
      },
    },
  };
}

export type MockSettings = ReturnType<typeof createSettings>;
