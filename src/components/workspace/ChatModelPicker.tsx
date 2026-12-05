import { useEffect, useState } from "react";

import type { LlmModelCatalog, LlmProvider } from "../../bindings";
import { PROVIDER_PROFILES } from "../../lib/settings/model-presets";

type Props = {
  /** `null` while the saved settings are unknown or could not be read. */
  llm: { provider: LlmProvider; model: string; apiKeyConfigured: boolean } | null;
  /** Model the next run will use: per-session override, else the saved default. */
  activeModel: string;
  /** True when `activeModel` differs from the saved default. */
  overridden: boolean;
  /** Advertised models, or `null` when discovery was unavailable. */
  catalog: LlmModelCatalog | null;
  /** True while a run streams or the session is busy: no switching mid-run. */
  disabled: boolean;
  /** True while a model save is in flight. */
  busy: boolean;
  /** True while the catalogue is being fetched. */
  catalogBusy: boolean;
  onChoose: (model: string) => void;
  onSaveAsDefault: (model: string) => void;
  onRefreshCatalog: () => void;
};

/**
 * Model selector for the AI pane.
 *
 * Two distinct operations, deliberately kept apart:
 * - choosing a model applies it to **this session only** and persists nothing;
 * - "save as default" promotes it through `settings_update_llm`.
 *
 * The contract has no way to list every conceivable model, so the options are
 * the provider's advertised names when discovery succeeded plus whatever is
 * already saved. When discovery fails the control falls back to free-text entry
 * instead of pretending the provider has no models.
 *
 * The control is disabled while a run streams: the backend pins the model when a
 * message is sent, so switching mid-run would misreport which model is answering.
 */
export default function ChatModelPicker({
  llm,
  activeModel,
  overridden,
  catalog,
  disabled,
  busy,
  catalogBusy,
  onChoose,
  onSaveAsDefault,
  onRefreshCatalog,
}: Props) {
  /*
    Free text is committed on blur/Enter, never per keystroke. Committing on every
    change would round-trip through `activeModel` on each character: clearing the
    field would instantly snap back to the saved default, making the input
    impossible to edit.

    These hooks run before the `llm === null` early return on purpose: a hook
    after a conditional return changes the hook order between renders.
  */
  const [draft, setDraft] = useState(activeModel);
  const [editing, setEditing] = useState(false);
  useEffect(() => {
    if (!editing) setDraft(activeModel);
  }, [activeModel, editing]);

  if (!llm) {
    return (
      <span className="chat-model chat-model-muted" role="status">
        模型未读取
      </span>
    );
  }

  const blocked = disabled || busy;
  const providerLabel = PROVIDER_PROFILES[llm.provider].label;
  // Discovery is authoritative when it succeeds; otherwise keep free text.
  const options = catalogueOptions(catalog, llm.model, activeModel);
  const needsKey = llm.provider === "openaiCompatible" && !llm.apiKeyConfigured;

  const commitDraft = () => {
    setEditing(false);
    const trimmed = draft.trim();
    if (trimmed !== activeModel) onChoose(trimmed);
  };

  return (
    <span className="chat-model">
      <label className="chat-model-field">
        <span className="chat-model-label">模型</span>
        {options ? (
          <select
            aria-label="对话模型"
            value={activeModel}
            disabled={blocked}
            onChange={(event) => onChoose(event.target.value)}
          >
            {!activeModel && <option value="">未配置模型</option>}
            {options.map((model) => (
              <option key={model} value={model}>
                {model}
                {model === llm.model ? "（默认）" : ""}
              </option>
            ))}
            {activeModel && !options.includes(activeModel) && (
              <option value={activeModel}>{activeModel}（本会话）</option>
            )}
          </select>
        ) : (
          /*
            Free text is the fallback, not a convenience: without a catalogue the
            UI has no honest list to offer, and a fixed dropdown would forbid
            valid model names. The backend validates on send.
          */
          <input
            aria-label="对话模型"
            type="text"
            className="chat-model-input"
            value={draft}
            maxLength={128}
            disabled={blocked}
            placeholder="输入模型名"
            onChange={(event) => {
              setEditing(true);
              setDraft(event.target.value);
            }}
            onBlur={commitDraft}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                commitDraft();
              }
              if (event.key === "Escape") {
                setEditing(false);
                setDraft(activeModel);
              }
            }}
          />
        )}
      </label>

      {overridden && (
        <>
          <button
            type="button"
            className="ghost-button small chat-model-save"
            disabled={blocked || !activeModel.trim()}
            onClick={() => onSaveAsDefault(activeModel)}
            title="把本会话的模型写回设置，作为以后所有对话的默认值"
          >
            {busy ? "保存中…" : "设为默认"}
          </button>
          <span className="chat-model-scope" role="note">
            仅本会话
          </span>
        </>
      )}

      <span className="chat-model-provider">{providerLabel}</span>
      {needsKey && (
        <span className="chat-model-warning" role="note" title="OpenAI 兼容端点需要 API Key">
          缺 API Key
        </span>
      )}
      <button
        type="button"
        className="ghost-button small chat-model-refresh"
        disabled={blocked || catalogBusy}
        onClick={onRefreshCatalog}
        title="向提供方查询可用模型列表"
      >
        {catalogBusy ? "查询中…" : "刷新列表"}
      </button>
      {catalog === null && !catalogBusy && (
        <span className="chat-model-note" role="note">
          列表不可用，可直接输入
        </span>
      )}
    </span>
  );
}

/**
 * Builds the select options, or `null` when a select would be dishonest.
 *
 * A catalogue with models is authoritative. An empty catalogue marks the one
 * case where free text is required: the provider listed nothing, so any choice
 * must be typed.
 */
function catalogueOptions(
  catalog: LlmModelCatalog | null,
  savedModel: string,
  activeModel: string,
): string[] | null {
  if (!catalog || catalog.models.length === 0) return null;
  const values = new Set(catalog.models);
  // Keep the saved default and the current override selectable even when the
  // provider stopped advertising them: the user must be able to see and undo
  // what is actually configured.
  if (savedModel) values.add(savedModel);
  if (activeModel) values.add(activeModel);
  return [...values].sort();
}
