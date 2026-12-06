import type { AppSettings, LlmModelCatalog, LlmSettingsInput } from "../../../bindings";
import { PROVIDER_PROFILES } from "../../settings/model-presets";
import { commandError } from "../../errors";
import type { MockFaults } from "./faults";
import { assertKnownFields, clone } from "./support";

export function createSettings(faults: () => MockFaults) {
  const value: AppSettings = {
    llm: { provider: "ollama", baseUrl: "http://127.0.0.1:11434", model: "signet-mock", apiKeyConfigured: false },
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

  /**
   * Mirrors `settings::resolve_model_override`: a blank per-run model means
   * "use the saved default", anything else is trimmed and validated with the
   * same rules as the settings page.
   */
  const resolveModelOverride = (model: string | null | undefined): string | undefined => {
    if (typeof model !== "string") return undefined;
    const trimmed = model.trim();
    if (!trimmed) return undefined;
    if (/[\u0000-\u001f\u007f]/.test(trimmed)) {
      throw commandError("invalidArgument", false, { field: "model" });
    }
    if (trimmed.length > 128) throw commandError("invalidArgument", false, { field: "model" });
    return trimmed;
  };

  /** The mock advertises the same presets the UI offers; it never contacts a provider. */
  const modelCatalog = (): LlmModelCatalog => {
    const error = faults().model;
    if (error !== "none") return { models: [], source: "unavailable" };
    const names = PROVIDER_PROFILES[value.llm.provider].presets.map((preset) => preset.model);
    // Include the saved model so the catalogue is honest about what is in use.
    return {
      models: [...new Set([...names, value.llm.model].filter(Boolean))].sort(),
      source: "provider",
    };
  };

  return {
    dispose() { value.llm.apiKeyConfigured = false; },
    requireModel,
    resolveModelOverride,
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
      settingsTestLlm: async (model: string | null) => {
        // Same order as Rust: a candidate model may be checked before it is
        // saved, so the override is validated first and only then does the
        // saved provider configuration get a say.
        resolveModelOverride(model);
        requireModel();
        const latencyMs = 120;
        await new Promise((resolve) => setTimeout(resolve, latencyMs));
        return { latencyMs, replyPreview: "OK（模拟自检回复，未联网）" };
      },
      settingsListModels: async () => {
        // Discovery still needs a usable endpoint/key, but not a saved model:
        // its purpose is to help pick one.
        if (value.llm.provider === "openaiCompatible" && !value.llm.apiKeyConfigured) {
          throw commandError("providerNotConfigured");
        }
        return clone(modelCatalog());
      },
    },
  };
}

export type MockSettings = ReturnType<typeof createSettings>;
