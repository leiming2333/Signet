import { useCallback, useEffect, useState, type RefObject } from "react";

import type { AppSettings, LlmProvider } from "../../../bindings";
import { toErrorView } from "../../../lib/errors";
import type { BackendClient } from "../../../lib/runtime/types";

/** Saved providers and the one default pair (contract v2.0). */
export type LlmState = {
  providers: LlmProvider[];
  defaultProviderId: string | null;
  defaultModel: string;
};

export type ModelChoice = { providerId: string; model: string };

type Options = {
  client: BackendClient;
  /** Runs the initial read only once a session exists. */
  enabled: boolean;
  /** A streaming run blocks both choosing and promoting a model. */
  streaming: boolean;
  notify: RefObject<(text: string, tone?: "info" | "error") => void>;
};

/**
 * Owns the per-session provider + model choice and the saved default.
 *
 * Two distinct operations that must never be conflated:
 * - `chooseModel` applies to **this session only** and touches no setting;
 * - `saveAsDefault` is the only path that writes `settings_update_llm`, and it
 *   sends only the saved provider id and a model from that provider's list.
 *
 * The model list itself is managed on the settings page, so the chat pane never
 * offers free-text entry or a provider query: every option it shows is already
 * runnable.
 */
export function useModelPicker({ client, enabled, streaming, notify }: Options) {
  const [llm, setLlm] = useState<LlmState | null>(null);
  /**
   * Provider + model chosen for **this session only**
   * (`ai_send_message.providerId` + `.model`, contract v2.0). `null` means
   * "follow the saved default". It is intentionally separate from `llm`: an
   * override must not rewrite global settings.
   */
  const [sessionChoice, setSessionChoice] = useState<ModelChoice | null>(null);
  const [modelBusy, setModelBusy] = useState(false);

  const apply = useCallback((settings: AppSettings) => {
    setLlm({
      providers: settings.llm.providers,
      defaultProviderId: settings.llm.defaultProviderId,
      defaultModel: settings.llm.defaultModel,
    });
  }, []);

  /**
   * Reads the saved selection so the pane can show what a run will use by
   * default. A failure here is not a workspace error: the conversation still
   * works, and `ai_send_message` reports `providerNotConfigured` if nothing is
   * configured.
   */
  const loadLlm = useCallback(async () => {
    try {
      apply(await client.commands.settingsGet());
    } catch {
      setLlm(null);
    }
  }, [apply, client]);

  useEffect(() => {
    if (!enabled) return;
    void loadLlm();
  }, [enabled, loadLlm]);

  const activeProviderId = sessionChoice?.providerId ?? llm?.defaultProviderId ?? null;
  const activeModel = sessionChoice?.model ?? llm?.defaultModel ?? "";
  const activeProvider =
    activeProviderId === null
      ? null
      : llm?.providers.find((provider) => provider.providerId === activeProviderId) ?? null;

  /**
   * Sets the pair for this session only. Nothing is persisted: this is the
   * "just this conversation" option that the saved default cannot express.
   * Choosing the saved default again clears the override.
   */
  const chooseModel = useCallback(
    (providerId: string, model: string) => {
      if (modelBusy || streaming) return;
      const isDefault =
        llm?.defaultProviderId === providerId && llm?.defaultModel === model;
      setSessionChoice(isDefault ? null : { providerId, model });
    },
    [llm, modelBusy, streaming],
  );

  /**
   * Promotes the active pair to the saved default via `settings_update_llm`.
   *
   * The provider is addressed by id, never by re-sending its endpoint, so this
   * cannot repoint an existing key at a different host.
   */
  const saveAsDefault = useCallback(async () => {
    if (!llm || !activeProviderId || !activeModel || modelBusy || streaming) return;
    if (
      llm.defaultProviderId === activeProviderId &&
      llm.defaultModel === activeModel
    ) {
      return;
    }
    setModelBusy(true);
    try {
      const settings = await client.commands.settingsUpdateLlm({
        defaultProviderId: activeProviderId,
        defaultModel: activeModel,
      });
      apply(settings);
      // The saved default now equals the session choice: drop the override so
      // the picker stops claiming a divergence that no longer exists.
      setSessionChoice(null);
      const label =
        settings.llm.providers.find(
          (provider) => provider.providerId === settings.llm.defaultProviderId,
        )?.label ?? "供应商";
      notify.current(
        `已将 ${label} / ${settings.llm.defaultModel} 保存为默认模型。设置页同步更新。`,
      );
    } catch (reason) {
      const view = toErrorView(reason);
      // A failed save must not clear an unrelated terminal or session error,
      // so it is reported in the conversation instead.
      notify.current(
        view.field
          ? `${view.title}：${view.recovery} 模型清单与供应商仍只能在设置页修改。`
          : `${view.title}：${view.recovery}`,
        "error",
      );
      // Re-read so the panel cannot keep claiming a default the backend rejected.
      void loadLlm();
    } finally {
      setModelBusy(false);
    }
  }, [
    client,
    llm,
    activeProviderId,
    activeModel,
    modelBusy,
    streaming,
    notify,
    apply,
    loadLlm,
  ]);

  return {
    llm,
    sessionChoice,
    activeProviderId,
    activeModel,
    activeProvider,
    modelBusy,
    chooseModel,
    saveAsDefault,
  };
}
