import { useEffect, useMemo, useState } from "react";

import type { LlmProvider } from "../../bindings";

type Props = {
  /** `null` while the saved settings are unknown or could not be read. */
  llm: {
    providers: LlmProvider[];
    defaultProviderId: string | null;
    defaultModel: string;
  } | null;
  /** Provider the next run will use: per-session choice, else the saved default. */
  activeProviderId: string | null;
  /** Model the next run will use. */
  activeModel: string;
  /** True when the active pair differs from the saved default. */
  overridden: boolean;
  /** True while a run streams or the session is busy: no switching mid-run. */
  disabled: boolean;
  /** True while a default save is in flight. */
  busy: boolean;
  onChoose: (providerId: string, model: string) => void;
  onSaveAsDefault: () => void;
};

type Pair = {
  providerId: string;
  providerLabel: string;
  model: string;
  isDefault: boolean;
};

/** Stable, collision-free value for one `<option>`. */
function pairKey(providerId: string, model: string): string {
  return JSON.stringify([providerId, model]);
}

/**
 * Provider + model selector for the AI pane.
 *
 * Two distinct operations, deliberately kept apart:
 * - choosing a pair applies it to **this session only** and persists nothing;
 * - "save as default" promotes it through `settings_update_llm`.
 *
 * Every option comes from a provider's **saved model list** (contract v2.0).
 * There is no free-text entry and no refresh here: a name the settings page has
 * not saved is not runnable, and inventing one in the chat pane would only fail
 * at send time. Models are managed in settings.
 *
 * The control is disabled while a run streams: the backend pins the pair when a
 * message is sent, so switching mid-run would misreport which model is
 * answering.
 */
export default function ChatModelPicker({
  llm,
  activeProviderId,
  activeModel,
  overridden,
  disabled,
  busy,
  onChoose,
  onSaveAsDefault,
}: Props) {
  const [pending, setPending] = useState<string | null>(null);
  const pairs = useMemo(() => buildPairs(llm), [llm]);

  // A failed save can leave a pending option selected; the real value wins.
  useEffect(() => {
    setPending(null);
  }, [activeProviderId, activeModel]);

  if (!llm) {
    return (
      <span className="chat-model chat-model-muted" role="status">
        模型未读取
      </span>
    );
  }

  if (llm.providers.length === 0) {
    return (
      <span className="chat-model chat-model-muted" role="status">
        未配置模型 · 前往设置添加供应商
      </span>
    );
  }

  const blocked = disabled || busy;
  const activeProvider =
    llm.providers.find((provider) => provider.providerId === activeProviderId) ?? null;
  const needsKey =
    activeProvider?.kind === "openaiCompatible" && !activeProvider.apiKeyConfigured;
  const activeKey =
    activeProviderId && activeModel ? pairKey(activeProviderId, activeModel) : "";
  const selected = pending ?? activeKey;

  const options = llm.providers
    .filter((provider) => provider.models.length > 0)
    .map((provider) => ({
      provider,
      models: provider.models,
    }));

  const handleChange = (value: string) => {
    if (!value) return;
    let pair: [string, string];
    try {
      pair = JSON.parse(value) as [string, string];
    } catch {
      return;
    }
    if (!Array.isArray(pair) || pair.length !== 2) return;
    setPending(value);
    onChoose(pair[0], pair[1]);
  };

  return (
    <span className="chat-model">
      <label className="chat-model-field">
        <span className="chat-model-label">模型</span>
        <select
          aria-label="对话模型"
          value={selected}
          disabled={blocked || pairs.length === 0}
          onChange={(event) => handleChange(event.target.value)}
        >
          {pairs.length === 0 && (
            <option value="">没有已保存的模型（前往设置添加）</option>
          )}
          {!activeKey && pairs.length > 0 && <option value="">未选择模型</option>}
          {options.map(({ provider, models }) => (
            <optgroup
              key={provider.providerId}
              label={
                provider.kind === "openaiCompatible" && !provider.apiKeyConfigured
                  ? `${provider.label}（缺 API Key）`
                  : provider.label
              }
            >
              {models.map((model) => (
                <option
                  key={pairKey(provider.providerId, model)}
                  value={pairKey(provider.providerId, model)}
                >
                  {model}
                  {isDefaultPair(llm, provider.providerId, model) ? "（默认）" : ""}
                </option>
              ))}
            </optgroup>
          ))}
          {activeKey &&
            !pairs.some(
              (pair) =>
                pair.providerId === activeProviderId && pair.model === activeModel,
            ) && <option value={activeKey}>{activeModel}（已失效）</option>}
        </select>
      </label>

      {overridden && (
        <>
          <button
            type="button"
            className="ghost-button small chat-model-save"
            disabled={blocked || !activeProviderId || !activeModel}
            onClick={onSaveAsDefault}
            title="把本会话的供应商与模型写回设置，作为以后所有对话的默认值"
          >
            {busy ? "保存中…" : "设为默认"}
          </button>
          <span className="chat-model-scope" role="note">
            仅本会话
          </span>
        </>
      )}

      <span className="chat-model-provider">
        {activeProvider?.label ?? "未选择供应商"}
      </span>
      {needsKey && (
        <span
          className="chat-model-warning"
          role="note"
          title="该 OpenAI 兼容供应商尚未配置 API Key"
        >
          缺 API Key
        </span>
      )}
    </span>
  );
}

function isDefaultPair(
  llm: NonNullable<Props["llm"]>,
  providerId: string,
  model: string,
): boolean {
  return llm.defaultProviderId === providerId && llm.defaultModel === model;
}

function buildPairs(llm: Props["llm"]): Pair[] {
  if (!llm) return [];
  return llm.providers.flatMap((provider) =>
    provider.models.map((model) => ({
      providerId: provider.providerId,
      providerLabel: provider.label,
      model,
      isDefault: isDefaultPair(llm, provider.providerId, model),
    })),
  );
}
