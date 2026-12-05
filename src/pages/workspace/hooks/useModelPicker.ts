import { useCallback, useEffect, useState, type RefObject } from "react";

import type { AppSettings, LlmModelCatalog, LlmProvider } from "../../../bindings";
import { toErrorView } from "../../../lib/errors";
import type { BackendClient } from "../../../lib/runtime/types";

export type LlmState = {
  provider: LlmProvider;
  baseUrl: string;
  model: string;
  apiKeyConfigured: boolean;
};

type Options = {
  client: BackendClient;
  /** Runs the initial read only once a session exists. */
  enabled: boolean;
  /** A streaming run blocks both choosing and promoting a model. */
  streaming: boolean;
  notify: RefObject<(text: string, tone?: "info" | "error") => void>;
};

/**
 * Owns the per-session model choice and the saved default.
 *
 * Two distinct operations that must never be conflated:
 * - `chooseModel` applies to **this session only** and touches no setting;
 * - `saveAsDefault` is the only path that writes `settings_update_llm`, and it
 *   re-sends the saved provider and base URL unchanged so an existing API key
 *   can never be repointed at a different endpoint.
 */
export function useModelPicker({ client, enabled, streaming, notify }: Options) {
  const [llm, setLlm] = useState<LlmState | null>(null);
  /**
   * Model chosen for **this session only** (`ai_send_message.model`, contract
   * v1.5). `null` means "follow the saved default". It is intentionally separate
   * from `llm.model`: overriding per session must not rewrite global settings.
   */
  const [sessionModel, setSessionModel] = useState<string | null>(null);
  /** Advertised models for the saved provider, when discovery succeeded. */
  const [catalog, setCatalog] = useState<LlmModelCatalog | null>(null);
  const [catalogBusy, setCatalogBusy] = useState(false);
  const [modelBusy, setModelBusy] = useState(false);

  /**
   * Reads the saved model so the pane can show what a run will use by default.
   * A failure here is not a workspace error: the conversation still works, and
   * `ai_send_message` reports `providerNotConfigured` if nothing is configured.
   */
  const loadLlm = useCallback(async () => {
    try {
      const settings: AppSettings = await client.commands.settingsGet();
      // Only the non-secret LLM fields are retained; no key material exists on
      // this type to begin with (`apiKeyConfigured` is a boolean).
      setLlm({
        provider: settings.llm.provider,
        baseUrl: settings.llm.baseUrl,
        model: settings.llm.model,
        apiKeyConfigured: settings.llm.apiKeyConfigured,
      });
    } catch {
      setLlm(null);
    }
  }, [client]);

  /**
   * Asks the provider which models it actually advertises (`settings_list_models`).
   * Discovery failure is not an error state: the picker stays free-text and the
   * catalogue is simply absent, which is exactly what `source: "unavailable"`
   * means. Only a readable catalogue may constrain the UI.
   */
  const loadCatalog = useCallback(async () => {
    setCatalogBusy(true);
    try {
      const result = await client.commands.settingsListModels();
      setCatalog(result.source === "provider" ? result : null);
    } catch {
      setCatalog(null);
    } finally {
      setCatalogBusy(false);
    }
  }, [client]);

  useEffect(() => {
    if (!enabled) return;
    void loadLlm();
    void loadCatalog();
  }, [enabled, loadLlm, loadCatalog]);

  /** The model the next message will actually use. */
  const activeModel = sessionModel ?? llm?.model ?? "";

  /**
   * Sets the model for this session only. Nothing is persisted: this is the
   * "just this conversation" option that the saved default cannot express.
   */
  const chooseModel = useCallback(
    (model: string) => {
      if (modelBusy || streaming) return;
      const trimmed = model.trim();
      // An empty choice means "back to the saved default".
      setSessionModel(trimmed && trimmed !== llm?.model ? trimmed : null);
    },
    [llm, modelBusy, streaming],
  );

  /**
   * Promotes the current model to the saved default via `settings_update_llm`,
   * keeping the saved provider and base URL.
   */
  const saveAsDefault = useCallback(
    async (model: string) => {
      if (!llm || !model || model === llm.model || modelBusy || streaming) return;
      setModelBusy(true);
      try {
        const settings = await client.commands.settingsUpdateLlm({
          provider: llm.provider,
          baseUrl: llm.baseUrl,
          model,
        });
        setLlm({
          provider: settings.llm.provider,
          baseUrl: settings.llm.baseUrl,
          model: settings.llm.model,
          apiKeyConfigured: settings.llm.apiKeyConfigured,
        });
        // The saved default now equals the session choice: drop the override so
        // the picker stops claiming a divergence that no longer exists.
        setSessionModel(null);
        notify.current(`已将 ${settings.llm.model} 保存为默认模型。设置页同步更新。`);
      } catch (reason) {
        const view = toErrorView(reason);
        // A failed save must not clear an unrelated terminal or session error,
        // so it is reported in the conversation instead.
        notify.current(
          view.field
            ? `${view.title}：${view.recovery} provider 与 Base URL 仍只能在设置页修改。`
            : `${view.title}：${view.recovery}`,
          "error",
        );
        // Re-read so the panel cannot keep claiming a default the backend rejected.
        void loadLlm();
      } finally {
        setModelBusy(false);
      }
    },
    [client, llm, modelBusy, streaming, notify, loadLlm],
  );

  return {
    llm,
    sessionModel,
    activeModel,
    catalog,
    catalogBusy,
    modelBusy,
    chooseModel,
    saveAsDefault,
    loadCatalog,
  };
}
