import type {
  AppSettings,
  LlmDefaultInput,
  LlmModelCatalog,
  LlmProvider,
  LlmProviderInput,
  LlmProviderKind,
} from "../../../bindings";
import { commandError } from "../../errors";
import type { MockFaults } from "./faults";
import { assertKnownFields, clone, id, timestamp } from "./support";

const MAX_LABEL = 64;
const MAX_BASE_URL = 2048;
const MAX_MODEL = 128;
const MAX_MODELS = 500;
const MAX_PROVIDERS = 20;
const MAX_API_KEY = 4096;

/**
 * Models the mock's fake providers "advertise" for discovery only.
 *
 * Importing them is an explicit user action, exactly like the real backend: a
 * discovered name is not runnable until it is saved in the provider's list.
 */
const DISCOVERY: Record<LlmProviderKind, string[]> = {
  ollama: ["deepseek-r1:8b", "llama3.1:8b", "qwen2.5-coder:7b"],
  openaiCompatible: ["deepseek-chat", "gpt-4o", "gpt-4o-mini"],
};

const invalid = (field: string) => commandError("invalidArgument", false, { field });

/**
 * In-memory mirror of the v2.0 multi-provider settings service.
 *
 * It reproduces the rules that matter to the UI: unique labels, bounded lists,
 * strict model membership, per-provider keys, and the "a key belongs to the
 * endpoint it was submitted for" binding. Secrets are only represented by a
 * boolean and are never stored or returned.
 */
export function createSettings(faults: () => MockFaults) {
  const createdAt = timestamp();
  const seeded: LlmProvider = {
    providerId: id(),
    label: "Ollama 本地",
    kind: "ollama",
    baseUrl: "http://127.0.0.1:11434",
    apiKeyConfigured: false,
    models: ["deepseek-r1:8b", "llama3.1:8b", "qwen2.5-coder:7b", "signet-mock"],
    createdAt,
    updatedAt: createdAt,
  };
  let providers: LlmProvider[] = [seeded];
  let defaultProviderId: string | null = seeded.providerId;
  let defaultModel = "signet-mock";

  const view = (): AppSettings => ({
    llm: {
      providers: providers.map((provider) => clone(provider)),
      defaultProviderId,
      defaultModel,
    },
    policyVersion: "mock-policy-v1",
    auditKeyStatus: faults().auditKeyUnavailable ? "unavailable" : "available",
  });

  const find = (providerId: string): LlmProvider => {
    const provider = providers.find((candidate) => candidate.providerId === providerId);
    // A deleted provider must never be re-created implicitly by a stale id.
    if (!provider) throw commandError("notFound");
    return provider;
  };

  const validateLabel = (value: unknown): string => {
    if (typeof value !== "string") throw invalid("label");
    const label = value.trim();
    if (!label || label.length > MAX_LABEL || /[\u0000-\u001f\u007f]/.test(label)) {
      throw invalid("label");
    }
    return label;
  };

  const validateKind = (value: unknown): LlmProviderKind => {
    if (value !== "ollama" && value !== "openaiCompatible") throw invalid("kind");
    return value;
  };

  /** Same URL rules as Rust `settings::validate_base_url` (contract §6.6). */
  const validateBaseUrl = (value: unknown): string => {
    if (typeof value !== "string") throw invalid("baseUrl");
    const trimmed = value.trim();
    if (
      !trimmed ||
      trimmed.length > MAX_BASE_URL ||
      /[\s\u0000-\u001f\u007f]/.test(trimmed)
    ) {
      throw invalid("baseUrl");
    }
    let url: URL;
    try {
      url = new URL(trimmed);
    } catch {
      throw invalid("baseUrl");
    }
    const host = url.hostname.replace(/^\[|\]$/g, "");
    const local =
      host === "localhost" ||
      host === "127.0.0.1" ||
      host === "::1" ||
      host === "0.0.0.0";
    // Endpoint roots only: credentials and query strings are not retained.
    if (
      !["http:", "https:"].includes(url.protocol) ||
      (!local && url.protocol !== "https:") ||
      url.username ||
      url.password ||
      url.search ||
      url.hash
    ) {
      throw invalid("baseUrl");
    }
    return trimmed;
  };

  const providerInput = (input: LlmProviderInput) => {
    assertKnownFields(input, ["label", "kind", "baseUrl"] satisfies Array<keyof LlmProviderInput>);
    return {
      label: validateLabel(input.label),
      kind: validateKind(input.kind),
      baseUrl: validateBaseUrl(input.baseUrl),
    };
  };

  const validateModel = (value: unknown) => {
    if (typeof value !== "string") throw invalid("model");
    const model = value.trim();
    if (!model || model.length > MAX_MODEL || /[\u0000-\u001f\u007f]/.test(model)) {
      throw invalid("model");
    }
    return model;
  };

  /** Mirrors Rust `normalise_models`: trim, drop unusable names, sort, dedupe. */
  const normaliseModels = (models: unknown): string[] => {
    if (!Array.isArray(models)) throw invalid("models");
    const names = models
      .filter((value): value is string => typeof value === "string")
      .map((value) => value.trim())
      .filter(
        (value) =>
          value.length > 0 &&
          value.length <= MAX_MODEL &&
          !/[\u0000-\u001f\u007f]/.test(value),
      )
      .sort();
    return [...new Set(names)].slice(0, MAX_MODELS);
  };

  const requireKey = (provider: LlmProvider) => {
    if (provider.kind === "openaiCompatible" && !provider.apiKeyConfigured) {
      throw commandError("providerNotConfigured");
    }
  };

  /** Applies the development fault switch after configuration is valid. */
  const applyProviderFault = () => {
    const error = faults().model;
    if (error === "none") return;
    throw commandError(
      error,
      error !== "providerAuthFailed",
      error === "providerRateLimited" ? { retryAfterMs: 1000 } : undefined,
    );
  };

  const ensureUniqueLabel = (label: string, exceptId?: string) => {
    if (
      providers.some(
        (provider) =>
          provider.providerId !== exceptId &&
          provider.label.toLocaleLowerCase() === label.toLocaleLowerCase(),
      )
    ) {
      throw commandError("conflict", false, { field: "label" });
    }
  };

  /**
   * Resolves the provider + model pair for one mock run.
   *
   * Mirrors `settings::resolve_target`: provider without model is ambiguous and
   * rejected, model without provider uses the default provider, and the model
   * must already be in the provider's saved list.
   */
  const resolveTarget = (providerId: string | null, model: string | null) => {
    const requestedProvider =
      typeof providerId === "string" ? providerId.trim() : "";
    const requestedModel = typeof model === "string" ? model.trim() : "";

    if (requestedProvider && !requestedModel) throw invalid("model");
    if (requestedModel && !requestedProvider && !defaultProviderId) {
      throw commandError("providerNotConfigured");
    }

    const provider = requestedProvider
      ? find(requestedProvider)
      : providers.find((candidate) => candidate.providerId === defaultProviderId);
    if (!provider) throw commandError("providerNotConfigured");

    let chosen: string;
    if (requestedModel) {
      chosen = validateModel(requestedModel);
    } else {
      if (!defaultModel) throw commandError("providerNotConfigured");
      chosen = defaultModel;
    }
    if (!provider.models.includes(chosen)) throw invalid("model");

    requireKey(provider);
    applyProviderFault();
    return { providerId: provider.providerId, model: chosen };
  };

  /**
   * Mirrors `settings::resolve_probe_target` (v2.2) for the self-test.
   *
   * An explicit candidate only has to be a well-formed name, so a discovered
   * model can be verified before it is imported. Without a candidate the saved
   * default or the single saved model is used.
   */
  const resolveProbeModel = (provider: LlmProvider, model: string | null): string => {
    const requested = typeof model === "string" ? model.trim() : "";
    if (requested) return validateModel(requested);
    if (
      defaultProviderId === provider.providerId &&
      provider.models.includes(defaultModel)
    ) {
      return defaultModel;
    }
    if (provider.models.length === 1) return provider.models[0];
    throw commandError("providerNotConfigured");
  };

  return {
    dispose() {
      for (const provider of providers) provider.apiKeyConfigured = false;
    },
    resolveTarget,
    commands: {
      settingsGet: async () => view(),

      settingsCreateProvider: async (input: LlmProviderInput) => {
        const value = providerInput(input);
        if (providers.length >= MAX_PROVIDERS) {
          throw invalid("providers");
        }
        ensureUniqueLabel(value.label);
        const now = timestamp();
        const provider: LlmProvider = {
          providerId: id(),
          label: value.label,
          kind: value.kind,
          baseUrl: value.baseUrl,
          apiKeyConfigured: false,
          models: [],
          createdAt: now,
          updatedAt: now,
        };
        providers = [...providers, provider];
        // A new provider never silently takes over the default selection.
        return view();
      },

      settingsUpdateProvider: async (providerId: string, input: LlmProviderInput) => {
        const value = providerInput(input);
        const provider = find(providerId);
        ensureUniqueLabel(value.label, providerId);
        if (provider.kind !== value.kind || provider.baseUrl !== value.baseUrl) {
          // The key stays in the keychain but is no longer bound to this endpoint.
          provider.apiKeyConfigured = false;
        }
        provider.label = value.label;
        provider.kind = value.kind;
        provider.baseUrl = value.baseUrl;
        provider.updatedAt = timestamp();
        return view();
      },

      settingsDeleteProvider: async (providerId: string) => {
        find(providerId);
        providers = providers.filter((provider) => provider.providerId !== providerId);
        if (defaultProviderId === providerId) {
          defaultProviderId = null;
          defaultModel = "";
        }
        return view();
      },

      settingsSetProviderApiKey: async (providerId: string, apiKey: string) => {
        const provider = find(providerId);
        if (typeof apiKey !== "string" || apiKey.length < 1 || apiKey.length > MAX_API_KEY) {
          throw invalid("apiKey");
        }
        provider.apiKeyConfigured = true;
        provider.updatedAt = timestamp();
        return view();
      },

      settingsClearProviderApiKey: async (providerId: string) => {
        const provider = find(providerId);
        // Idempotent: clearing an absent key succeeds.
        provider.apiKeyConfigured = false;
        provider.updatedAt = timestamp();
        return view();
      },

      settingsUpdateProviderModels: async (providerId: string, models: string[]) => {
        const provider = find(providerId);
        const normalised = normaliseModels(models);
        if (
          defaultProviderId === provider.providerId &&
          defaultModel &&
          !normalised.includes(defaultModel)
        ) {
          throw invalid("models");
        }
        provider.models = normalised;
        provider.updatedAt = timestamp();
        return view();
      },

      settingsUpdateLlm: async (input: LlmDefaultInput) => {
        assertKnownFields(input, [
          "defaultProviderId",
          "defaultModel",
        ] satisfies Array<keyof LlmDefaultInput>);
        const model = validateModel(input.defaultModel);
        const provider = find(input.defaultProviderId);
        if (!provider.models.includes(model)) throw invalid("defaultModel");
        defaultProviderId = provider.providerId;
        defaultModel = model;
        return view();
      },

      settingsTestLlm: async (providerId: string, model: string | null) => {
        const provider = find(providerId);
        // Candidate validation precedes the saved-configuration check, matching
        // the backend's validation order.
        const candidate = resolveProbeModel(provider, model);
        requireKey(provider);
        applyProviderFault();
        const latencyMs = 120;
        await new Promise((resolve) => setTimeout(resolve, latencyMs));
        return {
          latencyMs,
          replyPreview: `OK（模拟自检：${candidate}，未联网）`,
        };
      },

      settingsListModels: async (providerId: string) => {
        const provider = find(providerId);
        // Discovery still needs a usable endpoint/key, but not a saved model:
        // its purpose is to help build the list.
        requireKey(provider);
        const failed = faults().model !== "none";
        const catalog: LlmModelCatalog = {
          models: failed ? [] : [...DISCOVERY[provider.kind]],
          source: failed ? "unavailable" : "provider",
        };
        return clone(catalog);
      },
    },
  };
}

export type MockSettings = ReturnType<typeof createSettings>;
