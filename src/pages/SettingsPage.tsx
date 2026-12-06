import { useCallback, useEffect, useRef, useState } from "react";

import type { AuditKeyStatus, LlmModelCatalog, LlmProvider, LlmSettingsInput, LlmTestResult } from "../bindings";
import SegmentedControl from "../components/common/SegmentedControl";
import { toErrorView, type ErrorView } from "../lib/errors";
import { PROVIDER_PROFILES, isPresetModel, presetsFor } from "../lib/settings/model-presets";
import { useRuntimeStore } from "../stores/runtime";

type LoadState = "loading" | "ready" | "error";

/**
 * LLM settings page.
 *
 * Security notes:
 * - the API key is a **single-shot** value: it lives in a ref + uncontrolled
 *   `<input type="password">`, never in React state or Zustand, and the DOM value
 *   is cleared after submit/cancel/unmount (AGENTS.md §4 rule 2);
 * - the page only ever reads back `apiKeyConfigured: boolean`, never the key;
 * - choosing a model preset touches the form only — nothing contacts a provider.
 *
 * The model field is free text on purpose: the contract has no "list models"
 * command, so a fixed dropdown would silently forbid valid model names.
 */
export default function SettingsPage() {
  const runtimeStatus = useRuntimeStore((state) => state.status);
  const runtime = useRuntimeStore((state) => state.runtime);

  const [state, setState] = useState<LoadState>("loading");
  const [error, setError] = useState<ErrorView | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const [provider, setProvider] = useState<LlmProvider>("ollama");
  const [baseUrl, setBaseUrl] = useState(PROVIDER_PROFILES.ollama.defaultBaseUrl);
  const [model, setModel] = useState("");
  const [apiKeyConfigured, setApiKeyConfigured] = useState(false);
  const [policyVersion, setPolicyVersion] = useState("");
  const [auditKeyStatus, setAuditKeyStatus] = useState<AuditKeyStatus>("unavailable");
  const [modelTouched, setModelTouched] = useState(false);
  const [busy, setBusy] = useState(false);
  /** Configuration the backend actually stores; the self-test uses only this. */
  const [saved, setSaved] = useState<LlmSettingsInput | null>(null);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<LlmTestResult | null>(null);
  const [testError, setTestError] = useState<ErrorView | null>(null);
  /** Provider-advertised models; `null` until asked, or when unavailable. */
  const [catalog, setCatalog] = useState<LlmModelCatalog | null>(null);
  const [fetchingModels, setFetchingModels] = useState(false);

  /** Uncontrolled one-shot secret. Never mirrored into React state. */
  const apiKeyRef = useRef<HTMLInputElement>(null);

  const clearApiKeyInput = useCallback(() => {
    if (apiKeyRef.current) apiKeyRef.current.value = "";
  }, []);

  const client = runtime?.client ?? null;

  useEffect(() => {
    if (!client) return;
    let active = true;
    setState("loading");
    void (async () => {
      try {
        const settings = await client.commands.settingsGet();
        if (!active) return;
        setProvider(settings.llm.provider);
        setBaseUrl(settings.llm.baseUrl);
        setModel(settings.llm.model);
        setApiKeyConfigured(settings.llm.apiKeyConfigured);
        setPolicyVersion(settings.policyVersion);
        setAuditKeyStatus(settings.auditKeyStatus);
        setSaved({
          provider: settings.llm.provider,
          baseUrl: settings.llm.baseUrl,
          model: settings.llm.model,
        });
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
  }, [client]);

  // The secret must not survive unmount.
  useEffect(() => clearApiKeyInput, [clearApiKeyInput]);

  const profile = PROVIDER_PROFILES[provider];

  /**
   * The self-test runs against the **saved** configuration, so an unsaved edit
   * must block it instead of silently testing the previous endpoint.
   */
  const dirty =
    saved !== null &&
    (provider !== saved.provider ||
      baseUrl.trim() !== saved.baseUrl ||
      model.trim() !== saved.model);

  // A result belongs to the configuration it was measured against.
  useEffect(() => {
    setTestResult(null);
    setTestError(null);
  }, [provider, baseUrl, model]);

  const chooseProvider = (next: LlmProvider) => {
    if (next === provider) return;
    setProvider(next);
    setModelTouched(false);
    // Switching provider resets the endpoint to that provider's default: an
    // OpenAI base URL left behind would point an Ollama request at the internet.
    setBaseUrl(PROVIDER_PROFILES[next].defaultBaseUrl);
    setModel("");
    setNotice(null);
  };

  const choosePreset = (nextModel: string) => {
    setModel(nextModel);
    setModelTouched(true);
    setNotice(null);
  };

  /**
   * Asks the provider which models it actually has (contract v1.5).
   *
   * This is the only way to know a model name is real before saving. It uses the
   * **saved** endpoint and key, so it must stay disabled while the form is dirty;
   * a failed query reports "unavailable" and the field stays free text.
   */
  const fetchModels = async () => {
    if (!client || busy || dirty || fetchingModels) return;
    setFetchingModels(true);
    setCatalog(null);
    try {
      const result = await client.commands.settingsListModels();
      setCatalog(result);
      setNotice(
        result.source === "provider"
          ? result.models.length > 0
            ? `提供方报告了 ${result.models.length} 个模型。点击可填入模型名，仍需保存。`
            : "提供方报告没有可用模型。"
          : "无法获取模型列表；可以直接输入模型名。",
      );
    } catch (reason) {
      // A discovery failure is informational, not a settings error: the manual
      // field remains the supported path.
      setCatalog(null);
      setTestError(toErrorView(reason));
    } finally {
      setFetchingModels(false);
    }
  };

  const save = async () => {
    if (!client || busy) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const input: LlmSettingsInput = { provider, baseUrl: baseUrl.trim(), model: model.trim() };
      const settings = await client.commands.settingsUpdateLlm(input);
      setApiKeyConfigured(settings.llm.apiKeyConfigured);
      setPolicyVersion(settings.policyVersion);
      setAuditKeyStatus(settings.auditKeyStatus);
      // Mirror the stored (trimmed) values so "unsaved changes" reflects reality.
      setProvider(settings.llm.provider);
      setBaseUrl(settings.llm.baseUrl);
      setModel(settings.llm.model);
      setSaved({
        provider: settings.llm.provider,
        baseUrl: settings.llm.baseUrl,
        model: settings.llm.model,
      });
      setNotice("模型设置已保存。");
    } catch (reason) {
      setError(toErrorView(reason));
    } finally {
      setBusy(false);
    }
  };

  /**
   * One minimal request through the backend; nothing is persisted.
   *
   * The model name is passed explicitly (contract v1.5) so the unsaved field can
   * be checked before saving. `null` means "use the saved default", which is the
   * normal path when the form is clean. Provider/base URL still come from saved
   * settings, so an unsaved endpoint can never be probed.
   */
  const testConnection = async () => {
    if (!client || busy || testing || dirty) return;
    setTesting(true);
    setTestResult(null);
    setTestError(null);
    try {
      setTestResult(await client.commands.settingsTestLlm(null));
    } catch (reason) {
      setTestError(toErrorView(reason));
    } finally {
      setTesting(false);
    }
  };

  const saveApiKey = async () => {
    if (!client || busy) return;
    const value = apiKeyRef.current?.value ?? "";
    if (!value.trim()) {
      setError({
        title: "请输入 API Key",
        recovery: "API Key 只在提交时一次性读取，不会保存到页面状态。",
        code: "invalidArgument",
        retryable: false,
        field: "apiKey",
        retryAfterMs: null,
      });
      return;
    }
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const settings = await client.commands.settingsSetApiKey(value);
      setApiKeyConfigured(settings.llm.apiKeyConfigured);
      setPolicyVersion(settings.policyVersion);
      setAuditKeyStatus(settings.auditKeyStatus);
      setNotice("API Key 已提交。页面不会回读或显示它。");
    } catch (reason) {
      setError(toErrorView(reason));
    } finally {
      // Clear the DOM value regardless of outcome; also drops the local copy.
      clearApiKeyInput();
      setBusy(false);
    }
  };

  const clearApiKey = async () => {
    if (!client || busy) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const settings = await client.commands.settingsClearApiKey();
      setApiKeyConfigured(settings.llm.apiKeyConfigured);
      setPolicyVersion(settings.policyVersion);
      setAuditKeyStatus(settings.auditKeyStatus);
      setNotice("已清除保存的 API Key。");
    } catch (reason) {
      setError(toErrorView(reason));
    } finally {
      setBusy(false);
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

  if (!client || state === "error") {
    return (
      <section className="panel error-panel" role="alert">
        <p className="panel-eyebrow">无法读取设置</p>
        <h2>{error?.title ?? "设置不可用"}</h2>
        <p>{error?.recovery ?? "后端未就绪，本页不会显示默认值并假装成功。"}</p>
        {error && <p className="panel-error-code">错误码：{error.code}</p>}
      </section>
    );
  }

  return (
    <section className="settings-page">
      <header className="page-header">
        <div>
          <p className="page-eyebrow">模型</p>
          <h1>设置</h1>
          <p className="page-description">
            选择 AI 使用的模型。API Key 只在提交时一次性读取，页面不会回读、显示或缓存它。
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
          <h2>模型服务</h2>

          <div className="field">
            <span>提供方</span>
            <SegmentedControl
              label="模型提供方"
              value={provider}
              onChange={chooseProvider}
              disabled={busy}
              options={[
                { value: "ollama", label: "Ollama 本地" },
                { value: "openaiCompatible", label: "OpenAI 兼容" },
              ]}
            />
            <small className="field-hint">{profile.help}</small>
          </div>

          <label className="field">
            <span>Base URL</span>
            <input
              value={baseUrl}
              onChange={(event) => setBaseUrl(event.target.value)}
              placeholder={profile.defaultBaseUrl}
              maxLength={512}
              aria-label="Base URL"
              disabled={busy}
            />
            <small className="field-hint">
              接口根路径，不要带查询参数或片段；非本机地址必须使用 https。
            </small>
          </label>

          <label className="field">
            <span>模型</span>
            <input
              value={model}
              onChange={(event) => {
                setModel(event.target.value);
                setModelTouched(true);
              }}
              placeholder="选择下方预设，或直接输入模型名"
              maxLength={128}
              aria-label="模型名称"
              disabled={busy}
            />
            {model && isPresetModel(provider, model) && (
              <small className="field-hint">
                {presetsFor(provider).find((preset) => preset.model === model)?.note}
              </small>
            )}
            {model && !isPresetModel(provider, model) && !modelTouched && (
              <small className="field-hint">自定义模型名，将原样发送给该提供方。</small>
            )}
          </label>

          <div className="field">
            <span>预设模型</span>
            <div className="model-presets" role="group" aria-label="预设模型">
              {presetsFor(provider).map((preset) => (
                <button
                  key={preset.model}
                  type="button"
                  className={`model-preset${model === preset.model ? " selected" : ""}`}
                  aria-pressed={model === preset.model}
                  disabled={busy}
                  onClick={() => choosePreset(preset.model)}
                >
                  <strong>{preset.label}</strong>
                  <span className="model-preset-id">{preset.model}</span>
                  <span className="model-preset-note">{preset.note}</span>
                </button>
              ))}
            </div>
            <small className="field-hint">
              预设只是填表建议，不联网。要确认真实可用模型，用下方「从提供方获取模型列表」。
            </small>
          </div>

          <div className="field">
            <span>提供方模型</span>
            <div className="settings-actions">
              <button
                type="button"
                className="ghost-button"
                disabled={busy || dirty || fetchingModels}
                onClick={() => void fetchModels()}
              >
                {fetchingModels ? "查询中…" : "从提供方获取模型列表"}
              </button>
            </div>
            {catalog?.source === "provider" && catalog.models.length > 0 && (
              <div className="model-presets" role="group" aria-label="提供方模型">
                {catalog.models.map((name) => (
                  <button
                    key={name}
                    type="button"
                    className={`model-preset${model === name ? " selected" : ""}`}
                    aria-pressed={model === name}
                    disabled={busy}
                    onClick={() => choosePreset(name)}
                  >
                    <span className="model-preset-id">{name}</span>
                  </button>
                ))}
              </div>
            )}
            {catalog?.source === "provider" && catalog.models.length === 0 && (
              <small className="field-hint">提供方报告没有可用模型；可以手动输入。</small>
            )}
            <small className="field-hint">
              只使用已保存的地址与密钥；查询不写设置、不写审计。列表不可用时仍可直接输入模型名。
            </small>
          </div>

          <div className="settings-actions">
            <button
              type="button"
              className="primary-button"
              disabled={busy || !model.trim() || !baseUrl.trim()}
              onClick={() => void save()}
            >
              {busy ? "保存中…" : "保存模型设置"}
            </button>
            <button
              type="button"
              className="ghost-button"
              disabled={busy || testing || dirty || !model.trim()}
              onClick={() => void testConnection()}
            >
              {testing ? "测试中…" : "测试连接"}
            </button>
          </div>
          <small className="field-hint">
            {dirty
              ? "有未保存的修改：自检使用已保存的配置，请先保存再测试。"
              : "自检会向该提供方发送一次最小请求（不含对话内容），不写对话或审计记录。"}
          </small>

          <div className="settings-test" aria-live="polite">
            {testing && <p role="status">正在连接模型服务…</p>}
            {testResult && (
              <div className="alert" role="status">
                <strong>自检成功：往返 {testResult.latencyMs} ms</strong>
                <pre className="settings-test-preview">
                  {testResult.replyPreview || "（模型返回了空文本）"}
                </pre>
              </div>
            )}
            {testError && (
              <div className="alert error" role="alert">
                <strong>{testError.title}</strong>
                <p>{testError.recovery}</p>
                <p className="panel-error-code">错误码：{testError.code}</p>
              </div>
            )}
          </div>
        </section>
        </div>

        <div className="settings-side">
        <section className="panel settings-panel">
          <h2>API Key</h2>
          <p className="settings-key-status" role="status">
            当前状态：
            <strong>{apiKeyConfigured ? "已配置" : "未配置"}</strong>
            {profile.requiresApiKey ? "（该提供方通常需要密钥）" : "（本地服务通常不需要）"}
          </p>

          {/*
            Uncontrolled on purpose: the value is read from the DOM only at submit
            time and cleared immediately. It never enters React state or Zustand.
          */}
          <label className="field">
            <span>{apiKeyConfigured ? "替换 API Key" : "设置 API Key"}</span>
            <input
              ref={apiKeyRef}
              type="password"
              name="llm-api-key"
              autoComplete="off"
              spellCheck={false}
              maxLength={8192}
              placeholder="粘贴后将一次性提交"
              aria-label="API Key"
              disabled={busy}
            />
            <small className="field-hint">
              提交后输入框立即清空；页面只保留「已配置/未配置」，无法回读密钥本身。
            </small>
          </label>

          <div className="settings-actions">
            <button type="button" className="primary-button" disabled={busy} onClick={() => void saveApiKey()}>
              提交 API Key
            </button>
            <button
              type="button"
              className="ghost-button danger"
              disabled={busy || !apiKeyConfigured}
              onClick={() => void clearApiKey()}
            >
              清除已保存密钥
            </button>
          </div>

          <p className="dialog-note" role="note">
            远端模型的使用会产生数据外发。Signet 不会默认开启遥测；对话内容会发送给所选提供方，工具调用仍需逐项审批，执行结果在回填模型前脱敏。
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
    </section>
  );
}
