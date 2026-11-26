import { useEffect, useState } from "react";

import HostsPage from "./pages/HostsPage";
import PlaceholderPage from "./pages/PlaceholderPage";
import MockConfirmationHost from "./pages/runtime/MockConfirmationHost";
import { useHostsStore } from "./stores/hosts";
import { useRuntimeStore } from "./stores/runtime";
import "./app.css";

type View = "hosts" | "terminal" | "chat" | "audit" | "settings";

const navigation: Array<{ id: View; label: string; hint: string }> = [
  { id: "hosts", label: "主机", hint: "元数据" },
  { id: "terminal", label: "终端", hint: "未实现" },
  { id: "chat", label: "AI 对话", hint: "未实现" },
  { id: "audit", label: "审计", hint: "未实现" },
  { id: "settings", label: "设置", hint: "未实现" },
];

const placeholders: Record<Exclude<View, "hosts">, {
  title: string;
  phase: string;
  description: string;
  dependencies: string[];
}> = {
  terminal: {
    title: "终端",
    phase: "Phase 1d · 未实现",
    description: "真实 SSH 与 PTY 尚未接入。此页面不会显示伪造终端输出，也不会发送任何输入。",
    dependencies: ["terminal_attach", "terminal_write", "terminal_resize", "terminal_ack", "terminal_detach"],
  },
  chat: {
    title: "AI 对话",
    phase: "Phase 3 · 未实现",
    description: "审批卡片已在独立 runtime 入口验证，但真实 LLM、流式对话和工具调用尚未接入。",
    dependencies: ["ai_conversation_get", "ai_send_message", "ai_cancel_run"],
  },
  audit: {
    title: "审计",
    phase: "Phase 2 · 未实现",
    description: "真实审计写入、哈希链、加密和校验尚未实现；不使用假审计记录冒充真实结果。",
    dependencies: ["audit_list", "audit_get", "audit_verify"],
  },
  settings: {
    title: "设置",
    phase: "Phase 3 · 未实现",
    description: "模型配置与 API Key 存储尚未接入；本页不会收集或缓存任何密钥。",
    dependencies: ["settings_get", "settings_update_llm", "settings_set_api_key", "settings_clear_api_key"],
  },
};

/**
 * Application shell. The only implemented business page is host metadata in
 * mock mode; every other view states that it is not implemented instead of
 * presenting fake data.
 */
export default function App() {
  const [view, setView] = useState<View>("hosts");
  const status = useRuntimeStore((state) => state.status);
  const runtime = useRuntimeStore((state) => state.runtime);
  const error = useRuntimeStore((state) => state.error);
  const initialize = useRuntimeStore((state) => state.initialize);
  const dispose = useRuntimeStore((state) => state.dispose);

  useEffect(() => {
    void initialize();
    return () => dispose();
  }, [initialize, dispose]);

  useEffect(() => {
    if (!runtime) useHostsStore.getState().reset();
  }, [runtime]);

  const active = navigation.find((item) => item.id === view) ?? navigation[0];
  const modeLabel = runtime?.mode === "mock" ? "MOCK" : runtime?.mode === "real" ? "REAL" : "RUNTIME";
  const modeNote = runtime?.mode === "mock"
    ? "内存模拟 · 不执行真实命令"
    : runtime?.mode === "real"
      ? "真实后端 · 契约未就绪"
      : status === "error"
        ? "初始化失败 · 未降级到 mock"
        : "正在初始化…";

  return (
    <div className="app-frame">
      <aside className="nav-rail">
        <header className="brand nav-brand">
          <div className="brand-mark">&gt;_</div>
          <div>
            <div className="brand-name">SSHAI</div>
            <div className="brand-sub">SSH + AI workspace</div>
          </div>
        </header>

        <nav className="nav-list" aria-label="主导航">
          {navigation.map((item) => (
            <button
              key={item.id}
              type="button"
              className="nav-item"
              aria-current={view === item.id ? "page" : undefined}
              onClick={() => setView(item.id)}
            >
              <span className="nav-item-label">{item.label}</span>
              <span className="nav-item-hint">{item.hint}</span>
            </button>
          ))}
        </nav>

        <div className="nav-spacer" />

        <section className="nav-runtime" aria-label="运行时状态">
          <span className={`mode-badge mode-${runtime?.mode ?? "none"}`}>{modeLabel}</span>
          <p>{modeNote}</p>
          {status === "error" && error && <p className="nav-runtime-error">{error.title}</p>}
        </section>

        {import.meta.env.DEV && (
          <a className="nav-dev-link" href="/runtime.html" target="_blank" rel="noreferrer">
            开发入口 · Runtime 验证
          </a>
        )}

        <footer className="nav-footer">SSHAI 0.1 · 前端展示层</footer>
      </aside>

      <main className="workspace-frame">
        <header className="workspace-header">
          <span className="workspace-crumb">{active.label}</span>
          <div className="workspace-header-right">
            {status === "loading" && <span className="header-status">初始化中…</span>}
            <span className={`mode-badge mode-${runtime?.mode ?? "none"}`}>{modeLabel}</span>
          </div>
        </header>
        <div className="workspace-body">
          {view === "hosts" ? <HostsPage /> : <PlaceholderPage {...placeholders[view]} />}
        </div>
      </main>

      {runtime?.mockConfirmation && <MockConfirmationHost confirmation={runtime.mockConfirmation} />}
    </div>
  );
}
