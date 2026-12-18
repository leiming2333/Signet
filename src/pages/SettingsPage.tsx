import { useCallback, useEffect, useRef, useState } from "react";

import type {
  AppSettings,
  AppUpdateInfo,
  AuditKeyStatus,
  LlmModelCatalog,
  LlmProvider,
  LlmProviderInput,
  LlmProviderKind,
  LlmSettings,
  LlmTestResult,
} from "../bindings";
import ConfirmDialog from "../components/common/ConfirmDialog";
import SegmentedControl from "../components/common/SegmentedControl";
import { toErrorView, type ErrorView } from "../lib/errors";
import {
  PROVIDER_TEMPLATES,
  providerKindLabel,
  type ProviderTemplate,
} from "../lib/settings/provider-templates";
import { useRuntimeStore } from "../stores/runtime";

type LoadState = "loading" | "ready" | "error";

type ProviderForm = {
  label: string;
  kind: LlmProviderKind;
  baseUrl: string;
};

const EMPTY_FORM: ProviderForm = {
  label: "",
  kind: "openaiCompatible",
  baseUrl: "",
};

/** Backend bound on one provider's saved list (`contract.md` §6.6). */
const MAX_MODELS = 500;

type ImportReport = {
  /** Models that passed the self-test and were written to the saved list. */
  imported: string[];
  failed: { model: string; error: ErrorView }[];
  /** The user stopped the batch before every candidate was probed. */
  stopped: boolean;
  /** False when probes passed but writing the list failed. */
  saved: boolean;
};

function localError(field: "label" | "baseUrl" | "apiKey"): ErrorView {
  const recovery =
    field === "label"
      ? "请填写供应商名称。"
      : field === "baseUrl"
        ? "请填写接口根路径。"
        : "API Key 只在提交时一次性读取，不会保存到页面状态。";
  return {
    title: "输入不符合要求",
    recovery,
    code: "invalidArgument",
    retryable: false,
    field,
    retryAfterMs: null,
  };
}

/**
 * LLM settings page (contract v2.2).
 *
 * Models are managed per saved provider and can only come from what the
 * provider advertises: a discovered model is self-tested first and is written to
 * the saved list only when the probe succeeds. Every list change goes straight
 * to the backend, so there is no draft list and no free-text model entry.
 *
 * Security notes:
 * - the API key is a **single-shot** value: it lives in a ref + uncontrolled
 *   `<input type="password">`, never in React state or Zustand, and the DOM value
 *   is cleared after submit/cancel/unmount (AGENTS.md §4 rule 2);
 * - only `apiKeyConfigured: boolean` is ever read back, never the key;
 * - templates only fill the form — nothing contacts a provider until the user
 *   explicitly asks for discovery or a self-test.
 */
export default function SettingsPage() {
  const runtimeStatus = useRuntimeStore((state) => state.status);
  const runtime = useRuntimeStore((state) => state.runtime);

  const [state, setState] = useState<LoadState>("loading");
  const [error, setError] = useState<ErrorView | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const [settings, setSettings] = useState<LlmSettings | null>(null);
  const [policyVersion, setPolicyVersion] = useState("");
  const [auditKeyStatus, setAuditKeyStatus] = useState<AuditKeyStatus>("unavailable");

  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [templateId, setTemplateId] = useState(PROVIDER_TEMPLATES[0].id);
  const [form, setForm] = useState<ProviderForm>(EMPTY_FORM);
  const [busy, setBusy] = useState(false);

  const [modelNotice, setModelNotice] = useState<string | null>(null);
  const [catalog, setCatalog] = useState<LlmModelCatalog | null>(null);
  const [fetchingModels, setFetchingModels] = useState(false);
  /** Discovered models ticked for the next import. */
  const [selected, setSelected] = useState<string[]>([]);
  const [importing, setImporting] = useState<{
    done: number;
    total: number;
    current: string;
  } | null>(null);
  const [importReport, setImportReport] = useState<ImportReport | null>(null);
  const [testingModel, setTestingModel] = useState<string | null>(null);
  const [testResult, setTestResult] = useState<{ model: string; result: LlmTestResult } | null>(null);
  const [testError, setTestError] = useState<{ model: string; error: ErrorView } | null>(null);

  const [defaultProviderId, setDefaultProviderId] = useState("");
  const [defaultModel, setDefaultModel] = useState("");
  const [defaultBusy, setDefaultBusy] = useState(false);

  const [leaveIntent, setLeaveIntent] = useState<{ run: () => void } | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<LlmProvider | null>(null);
  const [deleteBusy, setDeleteBusy] = useState(false);
  const [deleteError, setDeleteError] = useState<ErrorView | null>(null);

  const [updateInfo, setUpdateInfo] = useState<AppUpdateInfo | null>(null);
  const [updateChecking, setUpdateChecking] = useState(false);
  const [updateError, setUpdateError] = useState<ErrorView | null>(null);
  const [openingRelease, setOpeningRelease] = useState(false);

  /** Uncontrolled one-shot secret. Never mirrored into React state. */
  const apiKeyRef = useRef<HTMLInputElement>(null);
  /** Cooperative stop for a running import batch. */
  const stopRef = useRef(false);

  const clearApiKeyInput = useCallback(() => {
    if (apiKeyRef.current) apiKeyRef.current.value = "";
  }, []);

  const client = runtime?.client ?? null;

  const applySettings = useCallback((next: AppSettings) => {
    setSettings(next.llm);
    setPolicyVersion(next.policyVersion);
    setAuditKeyStatus(next.auditKeyStatus);
  }, []);

  const syncDefaults = useCallback((llm: LlmSettings) => {
    const providerId = llm.defaultProviderId ?? llm.providers[0]?.providerId ?? "";
    setDefaultProviderId(providerId);
    setDefaultModel(
      llm.defaultProviderId && llm.defaultProviderId === providerId ? llm.defaultModel : "",
    );
  }, []);

  /** Switches the detail panels to one saved provider and drops any draft. */
  const selectProviderFrom = useCallback(
    (llm: LlmSettings, providerId: string | null) => {
      const provider = providerId
        ? llm.providers.find((candidate) => candidate.providerId === providerId) ?? null
        : null;
      setSelectedId(provider?.providerId ?? null);
      setCreating(false);
      setForm(
        provider
          ? { label: provider.label, kind: provider.kind, baseUrl: provider.baseUrl }
          : EMPTY_FORM,
      );
      setModelNotice(null);
      setCatalog(null);
      setSelected([]);
      setImportReport(null);
      setTestResult(null);
      setTestError(null);
      clearApiKeyInput();
    },
    [clearApiKeyInput],
  );

  useEffect(() => {
    if (!client) return;
    let active = true;
    setState("loading");
    void (async () => {
      try {
        const next = await client.commands.settingsGet();
        if (!active) return;
        applySettings(next);
        syncDefaults(next.llm);
        selectProviderFrom(next.llm, next.llm.providers[0]?.providerId ?? null);
        setState("ready");
      } catch (reason) {
        if (!active) return;
        setError(toErrorView(reason));
        setState("error");
      }
    })();
    return () => {
      active = false;
    };
  }, [client, applySettings, syncDefaults, selectProviderFrom]);

  // The secret must not survive unmount.
  useEffect(() => clearApiKeyInput, [clearApiKeyInput]);

  const provider =
    settings?.providers.find((candidate) => candidate.providerId === selectedId) ?? null;
  const defaultProvider =
    settings?.providers.find((candidate) => candidate.providerId === defaultProviderId) ?? null;

  const formDirty =
    !creating &&
    provider !== null &&
    (form.label.trim() !== provider.label ||
      form.kind !== provider.kind ||
      form.baseUrl.trim() !== provider.baseUrl);
  // Model lists are never drafted: every change is written straight to the
  // backend, so only provider fields can be lost by switching.
  const unsaved = creating
    ? form.label.trim() !== "" || form.baseUrl.trim() !== ""
    : formDirty;
  const defaultDirty =
    settings !== null &&
    (defaultProviderId !== (settings.defaultProviderId ?? "") ||
      defaultModel !== settings.defaultModel);

  const isDefaultModel = (model: string) =>
    settings?.defaultProviderId === provider?.providerId &&
    settings?.defaultModel === model;

  /** Runs a navigation action unless a draft would be lost. */
  const guarded = (run: () => void) => {
    if (busy || importing) return;
    if (unsaved) {
      setLeaveIntent({ run });
      return;
    }
    run();
  };

  const startCreate = (template: ProviderTemplate = PROVIDER_TEMPLATES[0]) => {
    setCreating(true);
    setSelectedId(null);
    setTemplateId(template.id);
    setForm({ label: template.label, kind: template.kind, baseUrl: template.baseUrl });
    setModelNotice(null);
    setCatalog(null);
    setSelected([]);
    setImportReport(null);
    setTestResult(null);
    setTestError(null);
    clearApiKeyInput();
  };

  const chooseTemplate = (template: ProviderTemplate) => {
    setTemplateId(template.id);
    // Templates are form fillers: they overwrite the fields deliberately.
    setForm({ label: template.label, kind: template.kind, baseUrl: template.baseUrl });
  };

  const submitProvider = async () => {
    if (!client || busy) return;
    if (!form.label.trim()) {
      setError(localError("label"));
      return;
    }
    if (!form.baseUrl.trim()) {
      setError(localError("baseUrl"));
      return;
    }
    setBusy(true);
    setError(null);
    setNotice(null);
    const input: LlmProviderInput = {
      label: form.label.trim(),
      kind: form.kind,
      baseUrl: form.baseUrl.trim(),
    };
    try {
      if (creating) {
        const before = new Set(settings?.providers.map((item) => item.providerId) ?? []);
        const next = await client.commands.settingsCreateProvider(input);
        applySettings(next);
        syncDefaults(next.llm);
        const created =
          next.llm.providers.find((item) => !before.has(item.providerId)) ?? null;
        selectProviderFrom(next.llm, created?.providerId ?? null);
        setNotice("供应商已添加。下一步：从提供方获取模型并导入，OpenAI 兼容供应商还需要提交 API Key。");
      } else if (provider) {
        const next = await client.commands.settingsUpdateProvider(provider.providerId, input);
        applySettings(next);
        const updated =
          next.llm.providers.find((item) => item.providerId === provider.providerId) ?? null;
        setForm(
          updated
            ? { label: updated.label, kind: updated.kind, baseUrl: updated.baseUrl }
            : EMPTY_FORM,
        );
        if (updated && updated.kind !== provider.kind) {
          setNotice("供应商已更新。协议变化后，已保存的 API Key 不再与该端点绑定，请重新提交。");
        } else if (updated && updated.baseUrl !== provider.baseUrl) {
          setNotice("供应商已更新。地址变化后，已保存的 API Key 不再与该端点绑定，请重新提交。");
        } else {
          setNotice("供应商已更新。");
        }
      }
    } catch (reason) {
      setError(toErrorView(reason));
    } finally {
      setBusy(false);
    }
  };

  const cancelForm = () => {
    guarded(() => {
      if (creating) {
        setCreating(false);
        const first = settings?.providers[0];
        if (settings && first) selectProviderFrom(settings, first.providerId);
        else {
          setSelectedId(null);
          setForm(EMPTY_FORM);
          setCatalog(null);
          setSelected([]);
          setImportReport(null);
        }
      } else if (settings && provider) {
        selectProviderFrom(settings, provider.providerId);
      }
    });
  };

  const confirmDelete = async () => {
    if (!client || !deleteTarget || deleteBusy) return;
    setDeleteBusy(true);
    setDeleteError(null);
    const deletedLabel = deleteTarget.label;
    try {
      const next = await client.commands.settingsDeleteProvider(deleteTarget.providerId);
      applySettings(next);
      syncDefaults(next.llm);
      selectProviderFrom(next.llm, next.llm.providers[0]?.providerId ?? null);
      setDeleteTarget(null);
      setNotice(`已删除供应商「${deletedLabel}」及其模型清单和 API Key。`);
    } catch (reason) {
      setDeleteError(toErrorView(reason));
    } finally {
      setDeleteBusy(false);
    }
  };

  const saveApiKey = async () => {
    if (!client || !provider || busy || formDirty) return;
    const value = apiKeyRef.current?.value ?? "";
    if (!value.trim()) {
      setError(localError("apiKey"));
      return;
    }
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const next = await client.commands.settingsSetProviderApiKey(provider.providerId, value);
      applySettings(next);
      setNotice(`「${provider.label}」的 API Key 已提交。页面不会回读或显示它。`);
    } catch (reason) {
      setError(toErrorView(reason));
    } finally {
      // Clear the DOM value regardless of outcome; also drops the local copy.
      clearApiKeyInput();
      setBusy(false);
    }
  };

  const clearApiKey = async () => {
    if (!client || !provider || busy) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const next = await client.commands.settingsClearProviderApiKey(provider.providerId);
      applySettings(next);
      setNotice(`已清除「${provider.label}」保存的 API Key。`);
    } catch (reason) {
      setError(toErrorView(reason));
    } finally {
      setBusy(false);
    }
  };

  const toggleSelected = (model: string, checked: boolean) => {
    setSelected((current) =>
      checked
        ? [...current, model]
        : current.filter((candidate) => candidate !== model),
    );
  };

  const removeModel = async (model: string) => {
    if (!client || !provider || busy || importing) return;
    if (isDefaultModel(model)) {
      setModelNotice("当前默认模型不能从清单移除，请先在「默认模型」中更换。");
      return;
    }
    setBusy(true);
    setError(null);
    setNotice(null);
    setModelNotice(null);
    try {
      const next = await client.commands.settingsUpdateProviderModels(
        provider.providerId,
        provider.models.filter((candidate) => candidate !== model),
      );
      applySettings(next);
      setNotice(`已从清单移除「${model}」。`);
    } catch (reason) {
      setError(toErrorView(reason));
    } finally {
      setBusy(false);
    }
  };

  const fetchModels = async () => {
    if (!client || !provider || busy || importing || fetchingModels || formDirty) return;
    setFetchingModels(true);
    setCatalog(null);
    setSelected([]);
    setImportReport(null);
    setError(null);
    setNotice(null);
    try {
      const result = await client.commands.settingsListModels(provider.providerId);
      setCatalog(result);
      setNotice(
        result.source === "provider"
          ? result.models.length > 0
            ? `提供方报告了 ${result.models.length} 个模型。勾选后导入，导入前会逐个自检。`
            : "提供方报告没有可用模型。"
          : "无法获取模型列表；当前不能添加模型。",
      );
    } catch (reason) {
      setCatalog(null);
      setError(toErrorView(reason));
    } finally {
      setFetchingModels(false);
    }
  };

  /**
   * Probes each candidate and writes the ones that pass.
   *
   * Probes run one at a time: a batch can hold hundreds of models and every
   * probe is a real request to the provider. Nothing is written until the
   * probes are done, so an unverified model never becomes runnable.
   */
  const importModels = async (candidates: string[]) => {
    if (!client || !provider || busy || importing || candidates.length === 0) return;
    const slots = MAX_MODELS - provider.models.length;
    if (candidates.length > slots) {
      setModelNotice(
        `模型清单最多 ${MAX_MODELS} 个，当前还能导入 ${Math.max(slots, 0)} 个。请先移除一些模型或减少选择。`,
      );
      return;
    }
    const providerId = provider.providerId;
    const savedModels = provider.models;
    setError(null);
    setNotice(null);
    setModelNotice(null);
    setImportReport(null);
    stopRef.current = false;
    // One batch at a time: provider edits, deletes and single probes must not
    // interleave with the list this batch is about to write.
    setBusy(true);
    const passed: string[] = [];
    const failed: { model: string; error: ErrorView }[] = [];
    setImporting({ done: 0, total: candidates.length, current: candidates[0] });
    for (let index = 0; index < candidates.length; index += 1) {
      if (stopRef.current) break;
      const model = candidates[index];
      setImporting({ done: index, total: candidates.length, current: model });
      try {
        await client.commands.settingsTestLlm(providerId, model);
        passed.push(model);
      } catch (reason) {
        failed.push({ model, error: toErrorView(reason) });
      }
    }
    const stopped = passed.length + failed.length < candidates.length;
    setImporting(null);

    let saved = true;
    if (passed.length > 0) {
      try {
        const next = await client.commands.settingsUpdateProviderModels(providerId, [
          ...savedModels,
          ...passed,
        ]);
        applySettings(next);
      } catch (reason) {
        saved = false;
        setError(toErrorView(reason));
      }
    }
    setImportReport({ imported: saved ? passed : [], failed, stopped, saved });
    setSelected([]);
    setBusy(false);
  };

  const testModel = async (model: string) => {
    if (!client || !provider || busy || importing || testingModel || formDirty) return;
    setTestingModel(model);
    setTestResult(null);
    setTestError(null);
    try {
      const result = await client.commands.settingsTestLlm(provider.providerId, model);
      setTestResult({ model, result });
    } catch (reason) {
      setTestError({ model, error: toErrorView(reason) });
    } finally {
      setTestingModel(null);
    }
  };

  const chooseDefaultProvider = (providerId: string) => {
    setDefaultProviderId(providerId);
    const next = settings?.providers.find((item) => item.providerId === providerId) ?? null;
    setDefaultModel(next?.models[0] ?? "");
  };

  const saveDefault = async () => {
    if (!client || defaultBusy || busy || !defaultProviderId || !defaultModel) return;
    setDefaultBusy(true);
    setError(null);
    setNotice(null);
    try {
      const next = await client.commands.settingsUpdateLlm({
        defaultProviderId,
        defaultModel,
      });
      applySettings(next);
      syncDefaults(next.llm);
      setNotice("默认模型已保存。新对话会默认使用该供应商与模型。");
    } catch (reason) {
      setError(toErrorView(reason));
    } finally {
      setDefaultBusy(false);
    }
  };

  /**
   * Asks the backend to check GitHub Releases (`contract.md` v2.3 §6.9).
   *
   * A failed check keeps the panel in an error state: it must never fall back
   * to showing "up to date". Nothing is downloaded or installed here.
   */
  const checkUpdate = async () => {
    if (!client || updateChecking) return;
    setUpdateChecking(true);
    setUpdateError(null);
    try {
      const info = await client.commands.appCheckUpdate();
      setUpdateInfo(info);
    } catch (reason) {
      setUpdateInfo(null);
      setUpdateError(toErrorView(reason));
    } finally {
      setUpdateChecking(false);
    }
  };

  const openReleasePage = async () => {
    if (!client || openingRelease) return;
    setOpeningRelease(true);
    setUpdateError(null);
    try {
      await client.commands.appOpenReleasePage();
    } catch (reason) {
      setUpdateError(toErrorView(reason));
    } finally {
      setOpeningRelease(false);
    }
  };

  if (runtimeStatus === "idle" || runtimeStatus === "loading" || state === "loading") {
    return (
      <section className="panel loading-panel" aria-busy="true" aria-live="polite">
        <span className="panel-spinner" aria-hidden="true" />
        <div>
          <h2>加载中</h2>
          <p>正在读取设置。本页不会显示任何已保存的密钥。</p>
        </div>
      </section>
    );
  }

  if (!client || state === "error" || !settings) {
    return (
      <section className="panel error-panel" role="alert">
        <p className="panel-eyebrow">无法读取设置</p>
        <h2>{error?.title ?? "设置不可用"}</h2>
        <p>{error?.recovery ?? "后端未就绪，本页不会显示默认值并假装成功。"}</p>
        {error && <p className="panel-error-code">错误码：{error.code}</p>}
      </section>
    );
  }

  const savedModels = provider?.models ?? [];
  const importable =
    catalog?.source === "provider"
      ? catalog.models.filter((model) => !savedModels.includes(model))
      : [];
  const chosen = importable.filter((model) => selected.includes(model));

  return (
    <section className="settings-page">
      <header className="page-header">
        <div>
          <p className="page-eyebrow">模型</p>
          <h1>设置</h1>
          <p className="page-description">
            管理多个模型供应商。每个供应商有自己的地址、API Key 和模型清单；对话只能使用已保存的清单。
          </p>
        </div>
      </header>

      {error && (
        <div className="alert error" role="alert">
          <strong>{error.title}</strong>
          <p>{error.recovery}</p>
          {error.field && <p className="panel-error-code">相关字段：{error.field}</p>}
        </div>
      )}
      {notice && (
        <p className="settings-notice" role="status">
          {notice}
        </p>
      )}

      <div className="settings-layout">
        <div className="settings-main">
          <section className="panel settings-panel">
            <div className="settings-panel-header">
              <h2>供应商</h2>
              <button
                type="button"
                className="ghost-button small"
                disabled={busy}
                onClick={() => guarded(() => startCreate())}
              >
                添加供应商
              </button>
            </div>

            {settings.providers.length === 0 && !creating ? (
              <div className="settings-empty">
                <p className="field-hint">
                  还没有保存的供应商。选择一个模板开始；模板只填表，不联网。
                </p>
                <div className="model-presets" role="group" aria-label="供应商模板">
                  {PROVIDER_TEMPLATES.map((template) => (
                    <button
                      key={template.id}
                      type="button"
                      className="model-preset"
                      disabled={busy}
                      onClick={() => startCreate(template)}
                    >
                      <strong>{template.label}</strong>
                      <span className="model-preset-id">
                        {template.baseUrl || "手动填写地址"}
                      </span>
                      <span className="model-preset-note">{template.help}</span>
                    </button>
                  ))}
                </div>
              </div>
            ) : (
              <ul className="provider-list">
                {settings.providers.map((item) => (
                  <li key={item.providerId}>
                    <button
                      type="button"
                      className={`provider-card${item.providerId === selectedId && !creating ? " selected" : ""}`}
                      aria-label={`${item.label}${settings.defaultProviderId === item.providerId ? "（默认）" : ""}`}
                      aria-pressed={item.providerId === selectedId && !creating}
                      disabled={busy}
                      onClick={() =>
                        guarded(() => selectProviderFrom(settings, item.providerId))
                      }
                    >
                      <span className="provider-card-head">
                        <strong>{item.label}</strong>
                        {settings.defaultProviderId === item.providerId && (
                          <span className="provider-default-badge">默认</span>
                        )}
                      </span>
                      <span className="provider-card-meta">
                        {providerKindLabel(item.kind)} · {item.baseUrl}
                      </span>
                      <span className="provider-card-meta">
                        {item.models.length} 个模型 ·{" "}
                        {item.apiKeyConfigured
                          ? "密钥已配置"
                          : item.kind === "ollama"
                            ? "本地通常无需密钥"
                            : "密钥未配置"}
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </section>

          {(creating || provider) && (
            <section
              className="panel settings-panel"
              aria-label={creating ? "添加供应商" : "编辑供应商"}
            >
              <h2>{creating ? "添加供应商" : "编辑供应商"}</h2>

              {creating && (
                <div className="field">
                  <span>模板</span>
                  <div className="model-presets" role="group" aria-label="供应商模板">
                    {PROVIDER_TEMPLATES.map((template) => (
                      <button
                        key={template.id}
                        type="button"
                        className={`model-preset${templateId === template.id ? " selected" : ""}`}
                        aria-pressed={templateId === template.id}
                        disabled={busy}
                        onClick={() => chooseTemplate(template)}
                      >
                        <strong>{template.label}</strong>
                        <span className="model-preset-id">{providerKindLabel(template.kind)}</span>
                        <span className="model-preset-note">{template.help}</span>
                      </button>
                    ))}
                  </div>
                  <small className="field-hint">
                    选择模板会覆盖下列字段；之后仍可自由修改。
                  </small>
                </div>
              )}

              <label className="field">
                <span>名称</span>
                <input
                  value={form.label}
                  onChange={(event) => setForm((current) => ({ ...current, label: event.target.value }))}
                  maxLength={64}
                  aria-label="供应商名称"
                  disabled={busy}
                />
                <small className="field-hint">用于区分多个供应商，不能重名。</small>
              </label>

              <div className="field">
                <span>协议</span>
                <SegmentedControl
                  label="模型协议"
                  value={form.kind}
                  onChange={(kind) => setForm((current) => ({ ...current, kind }))}
                  disabled={busy}
                  options={[
                    { value: "ollama", label: "Ollama" },
                    { value: "openaiCompatible", label: "OpenAI 兼容" },
                  ]}
                />
                <small className="field-hint">
                  协议决定请求格式；OpenAI、DeepSeek、OpenRouter 和自建 vLLM 都使用
                  OpenAI 兼容协议。
                </small>
              </div>

              <label className="field">
                <span>Base URL</span>
                <input
                  value={form.baseUrl}
                  onChange={(event) =>
                    setForm((current) => ({ ...current, baseUrl: event.target.value }))
                  }
                  placeholder="https://api.example.com/v1"
                  maxLength={2048}
                  aria-label="Base URL"
                  disabled={busy}
                />
                <small className="field-hint">
                  接口根路径，不要带查询参数或片段；非本机地址必须使用 https。
                </small>
              </label>

              {form.kind === "openaiCompatible" && (
                <p className="dialog-note" role="note">
                  OpenAI 兼容供应商通常需要 API Key。保存供应商后，在右侧密钥面板一次性提交；
                  修改地址或协议会使旧密钥失效，需要重新提交。
                </p>
              )}

              <div className="settings-actions">
                <button
                  type="button"
                  className="primary-button"
                  disabled={busy}
                  onClick={() => void submitProvider()}
                >
                  {busy ? "保存中…" : creating ? "保存供应商" : "保存修改"}
                </button>
                <button
                  type="button"
                  className="ghost-button"
                  disabled={busy}
                  onClick={cancelForm}
                >
                  取消
                </button>
                {!creating && provider && (
                  <button
                    type="button"
                    className="ghost-button danger"
                    disabled={busy}
                    onClick={() => {
                      setDeleteError(null);
                      setDeleteTarget(provider);
                    }}
                  >
                    删除供应商
                  </button>
                )}
              </div>
              {formDirty && (
                <small className="field-hint">
                  有未保存的供应商修改。保存后才能从提供方获取模型、测试连接或提交密钥。
                </small>
              )}
            </section>
          )}

          {provider && !creating && (
            <section className="panel settings-panel" aria-label="模型清单">
              <h2>模型清单</h2>
              <p className="field-hint">
                对话只能使用这张清单中的模型。模型只能从提供方发现的模型中导入：导入前逐个自检，通过后才写入清单；移除立即生效，当前默认模型不能移除。
              </p>

              {savedModels.length === 0 ? (
                <p className="settings-key-status">还没有模型。请从提供方获取模型后导入。</p>
              ) : (
                <ul className="model-list" aria-label="模型清单">
                  {savedModels.map((model) => (
                    <li key={model} className="model-row">
                      <span className="model-row-name">
                        {model}
                        {isDefaultModel(model) && (
                          <span className="model-default-badge">默认</span>
                        )}
                      </span>
                      <span className="settings-actions">
                        <button
                          type="button"
                          className="ghost-button small"
                          disabled={
                            busy || Boolean(importing) || Boolean(testingModel) || formDirty
                          }
                          onClick={() => void testModel(model)}
                        >
                          {testingModel === model ? "测试中…" : "测试"}
                        </button>
                        <button
                          type="button"
                          className="ghost-button small danger"
                          disabled={busy || Boolean(importing) || isDefaultModel(model)}
                          title={
                            isDefaultModel(model)
                              ? "默认模型不能移除，请先在「默认模型」中更换"
                              : undefined
                          }
                          onClick={() => void removeModel(model)}
                        >
                          移除
                        </button>
                      </span>
                    </li>
                  ))}
                </ul>
              )}

              {modelNotice && (
                <p className="settings-notice" role="status">
                  {modelNotice}
                </p>
              )}

              <div className="settings-actions">
                <button
                  type="button"
                  className="ghost-button"
                  disabled={busy || Boolean(importing) || fetchingModels || formDirty}
                  onClick={() => void fetchModels()}
                >
                  {fetchingModels ? "查询中…" : "从提供方获取模型"}
                </button>
                {importing && (
                  <button
                    type="button"
                    className="ghost-button"
                    onClick={() => {
                      stopRef.current = true;
                    }}
                  >
                    停止
                  </button>
                )}
              </div>
              {formDirty && (
                <small className="field-hint">
                  供应商信息有未保存修改。获取模型和自检使用已保存的地址与密钥，请先保存供应商。
                </small>
              )}

              {catalog && (
                <div className="settings-subpanel">
                  <p className="settings-key-status">
                    {catalog.source === "provider"
                      ? `提供方模型（${catalog.models.length}）`
                      : "提供方列表不可用"}
                  </p>
                  {catalog.source !== "provider" ? (
                    <p className="field-hint">
                      无法从提供方获取模型列表，因此现在不能添加模型。请检查地址、API Key
                      或网络后重试；页面不会把「查不到」说成「没有模型」。
                    </p>
                  ) : importable.length === 0 ? (
                    <p className="field-hint">
                      {savedModels.length > 0
                        ? "提供方返回的模型都已在清单中。"
                        : "提供方没有返回模型，无法导入。"}
                    </p>
                  ) : (
                    <>
                      <ul className="model-list" aria-label="可导入模型">
                        {importable.map((model) => (
                          <li key={model} className="model-row">
                            <label className="model-row-name">
                              <input
                                type="checkbox"
                                checked={selected.includes(model)}
                                disabled={busy || Boolean(importing)}
                                onChange={(event) => toggleSelected(model, event.target.checked)}
                              />
                              {model}
                            </label>
                          </li>
                        ))}
                      </ul>
                      <div className="settings-actions">
                        <button
                          type="button"
                          className="primary-button"
                          disabled={busy || Boolean(importing) || chosen.length === 0}
                          onClick={() => void importModels(chosen)}
                        >
                          导入所选（{chosen.length}）
                        </button>
                        <button
                          type="button"
                          className="ghost-button"
                          disabled={busy || Boolean(importing)}
                          onClick={() => void importModels(importable)}
                        >
                          全部导入
                        </button>
                        <button
                          type="button"
                          className="ghost-button"
                          disabled={busy || Boolean(importing) || selected.length === 0}
                          onClick={() => setSelected([])}
                        >
                          取消选择
                        </button>
                      </div>
                    </>
                  )}
                </div>
              )}

              {importing && (
                <p className="settings-notice" role="status">
                  正在自检 {importing.done + 1}/{importing.total}：{importing.current}
                </p>
              )}

              {importReport && (
                <div className="settings-subpanel" role="status">
                  <p className="settings-key-status">
                    {importReport.saved
                      ? `已导入 ${importReport.imported.length} 个通过自检的模型。`
                      : "自检完成，但保存清单失败，没有任何模型被写入。"}
                    {importReport.stopped ? "（已停止，未自检的模型已跳过）" : ""}
                  </p>
                  {importReport.failed.length > 0 && (
                    <ul className="model-list" aria-label="自检失败的模型">
                      {importReport.failed.map((item) => (
                        <li key={item.model} className="model-row">
                          <span className="model-row-name">{item.model}</span>
                          <span className="provider-card-meta">
                            {item.error.title}（{item.error.code}）
                          </span>
                        </li>
                      ))}
                    </ul>
                  )}
                </div>
              )}

              <div className="settings-test" aria-live="polite">
                {testingModel && <p role="status">正在连接模型服务…</p>}
                {testResult && (
                  <div className="alert" role="status">
                    <strong>
                      自检成功：{testResult.model} · 往返 {testResult.result.latencyMs} ms
                    </strong>
                    <pre className="settings-test-preview">
                      {testResult.result.replyPreview || "（模型返回了空文本）"}
                    </pre>
                  </div>
                )}
                {testError && (
                  <div className="alert error" role="alert">
                    <strong>
                      {testError.error.title}（{testError.model}）
                    </strong>
                    <p>{testError.error.recovery}</p>
                    <p className="panel-error-code">错误码：{testError.error.code}</p>
                  </div>
                )}
              </div>
              <small className="field-hint">
                自检会向该供应商发送一次最小请求（不含对话内容），不写对话或审计记录。
              </small>
            </section>
          )}
        </div>

        <div className="settings-side">
          <section className="panel settings-panel" aria-label="默认模型设置">
            <h2>默认模型</h2>
            <p className="field-hint">
              新对话默认使用这里的供应商 + 模型。对话面板可以临时切换；只有「设为默认」会写回这里。
            </p>
            {settings.providers.length === 0 ? (
              <p className="settings-key-status">先添加供应商和模型。</p>
            ) : (
              <>
                <label className="field">
                  <span>默认供应商</span>
                  <select
                    value={defaultProviderId}
                    onChange={(event) => chooseDefaultProvider(event.target.value)}
                    disabled={defaultBusy || busy}
                  >
                    {settings.providers.map((item) => (
                      <option key={item.providerId} value={item.providerId}>
                        {item.label}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="field">
                  <span>默认模型</span>
                  <select
                    value={defaultModel}
                    onChange={(event) => setDefaultModel(event.target.value)}
                    disabled={
                      defaultBusy ||
                      busy ||
                      !defaultProvider ||
                      defaultProvider.models.length === 0
                    }
                  >
                    {!defaultProvider || defaultProvider.models.length === 0 ? (
                      <option value="">该供应商没有模型</option>
                    ) : (
                      defaultProvider.models.map((model) => (
                        <option key={model} value={model}>
                          {model}
                        </option>
                      ))
                    )}
                  </select>
                </label>
                <div className="settings-actions">
                  <button
                    type="button"
                    className="primary-button"
                    disabled={
                      defaultBusy ||
                      busy ||
                      !defaultProviderId ||
                      !defaultModel ||
                      !defaultDirty
                    }
                    onClick={() => void saveDefault()}
                  >
                    {defaultBusy ? "保存中…" : "保存默认模型"}
                  </button>
                </div>
                <p className="settings-key-status" role="status">
                  当前默认：
                  <strong>
                    {settings.defaultProviderId
                      ? `${settings.providers.find((item) => item.providerId === settings.defaultProviderId)?.label ?? "已删除"} / ${settings.defaultModel || "未设置"}`
                      : "未设置"}
                  </strong>
                </p>
                {defaultDirty && (
                  <small className="field-hint">有未保存的默认模型修改。</small>
                )}
              </>
            )}
          </section>

          {provider && !creating && (
            <section className="panel settings-panel" aria-label="API Key 管理">
              <h2>API Key</h2>
              <p className="settings-key-status" role="status">
                当前状态：
                <strong>{provider.apiKeyConfigured ? "已配置" : "未配置"}</strong>
                {provider.kind === "ollama"
                  ? "（本地服务通常不需要）"
                  : "（OpenAI 兼容端点通常需要）"}
              </p>

              {/*
                Uncontrolled on purpose: the value is read from the DOM only at
                submit time and cleared immediately. It never enters React state
                or Zustand.
              */}
              <label className="field">
                <span>{provider.apiKeyConfigured ? "替换 API Key" : "设置 API Key"}</span>
                <input
                  key={provider.providerId}
                  ref={apiKeyRef}
                  type="password"
                  name={`provider-key-${provider.providerId}`}
                  autoComplete="off"
                  spellCheck={false}
                  /* The backend caps keys at 4096 characters. */
                  maxLength={4096}
                  placeholder="粘贴后将一次性提交"
                  aria-label="API Key"
                  disabled={busy || formDirty}
                />
                <small className="field-hint">
                  提交后输入框立即清空；页面只保留「已配置/未配置」，无法回读密钥本身。密钥与当前
                  Base URL 绑定，修改地址或协议后需要重新提交。
                </small>
              </label>

              <div className="settings-actions">
                <button
                  type="button"
                  className="primary-button"
                  disabled={busy || formDirty}
                  onClick={() => void saveApiKey()}
                >
                  提交 API Key
                </button>
                <button
                  type="button"
                  className="ghost-button danger"
                  disabled={busy || formDirty || !provider.apiKeyConfigured}
                  onClick={() => void clearApiKey()}
                >
                  清除已保存密钥
                </button>
              </div>
              {formDirty && (
                <small className="field-hint">
                  先保存供应商修改，避免把密钥绑定到旧地址。
                </small>
              )}

              <p className="dialog-note" role="note">
                远端模型的使用会产生数据外发。Signet 不会默认开启遥测；对话内容会发送给所选提供方，工具调用仍需逐项审批，执行结果在回填模型前脱敏。
              </p>
            </section>
          )}

          <section className="panel settings-panel" aria-label="软件更新">
            <h2>软件更新</h2>
            <p className="field-hint">
              检查 GitHub 上 Signet 的最新正式发布。这里只做检查与打开发布页，不自动下载或安装。
            </p>
            {updateInfo && (
              <div aria-live="polite">
                <p className="settings-key-status">
                  当前版本：<strong>{updateInfo.currentVersion}</strong>
                </p>
                {updateInfo.status === "updateAvailable" ? (
                  <p className="settings-key-status">
                    发现新版本：<strong>{updateInfo.latestVersion}</strong>
                  </p>
                ) : updateInfo.status === "upToDate" ? (
                  <p className="settings-key-status">已是最新版本。</p>
                ) : (
                  <p className="settings-key-status">仓库还没有已发布的正式版本。</p>
                )}
              </div>
            )}
            {updateInfo?.status === "updateAvailable" && (
              <div className="settings-subpanel">
                {updateInfo.releaseName && (
                  <p className="settings-key-status">
                    <strong>{updateInfo.releaseName}</strong>
                  </p>
                )}
                {updateInfo.releaseNotes && (
                  <pre className="settings-test-preview">{updateInfo.releaseNotes}</pre>
                )}
                {updateInfo.publishedAt && (
                  <small className="field-hint">发布时间：{updateInfo.publishedAt}</small>
                )}
              </div>
            )}
            {updateError && (
              <div className="alert error" role="alert">
                <strong>{updateError.title}</strong>
                <p>{updateError.recovery}</p>
                <p className="panel-error-code">错误码：{updateError.code}</p>
              </div>
            )}
            <div className="settings-actions">
              <button
                type="button"
                className="primary-button"
                disabled={updateChecking}
                onClick={() => void checkUpdate()}
              >
                {updateChecking ? "检查中…" : "检查更新"}
              </button>
              <button
                type="button"
                className="ghost-button"
                disabled={openingRelease}
                onClick={() => void openReleasePage()}
              >
                {openingRelease ? "正在打开…" : "打开发布页"}
              </button>
            </div>
            <p className="dialog-note" role="note">
              检查更新只读取 GitHub Releases 的公开元数据，不上传本机信息，也不会自动下载或执行安装包；新版本请在发布页手动下载安装。
            </p>
          </section>

          <section className="panel settings-panel" aria-label="安全状态">
            <h2>安全状态</h2>
            <p className="settings-key-status" role="status">
              策略版本：<strong>{policyVersion || "未知"}</strong>
            </p>
            <p className="settings-key-status" role="status">
              审计主密钥：<strong>{auditKeyStatus === "available" ? "可用" : "不可用"}</strong>
            </p>
            <p className="dialog-note" role="note">
              {auditKeyStatus === "available"
                ? "审批通过的工具调用会写入审计链；审计写入失败时执行会失败关闭，不会静默绕过。"
                : "审计主密钥不可用：AI 工具执行会被阻止并返回 auditKeyUnavailable；手工终端仍可使用。"}
            </p>
          </section>
        </div>
      </div>

      {leaveIntent && (
        <ConfirmDialog
          title="放弃未保存的修改？"
          description="切换后会丢失当前未保存的供应商字段修改。已保存的配置不受影响。"
          confirmLabel="放弃并切换"
          busy={false}
          error={null}
          onConfirm={() => {
            const run = leaveIntent.run;
            setLeaveIntent(null);
            run();
          }}
          onCancel={() => setLeaveIntent(null)}
        />
      )}

      {deleteTarget && (
        <ConfirmDialog
          title={`删除供应商「${deleteTarget.label}」？`}
          description="将同时删除该供应商的模型清单和系统钥匙串中的 API Key，且无法撤销。若它是默认供应商，默认选择也会被清除。"
          confirmLabel="删除供应商"
          busy={deleteBusy}
          error={deleteError}
          onConfirm={() => void confirmDelete()}
          onCancel={() => {
            if (deleteBusy) return;
            setDeleteTarget(null);
            setDeleteError(null);
          }}
        />
      )}
    </section>
  );
}
