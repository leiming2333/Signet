import { useEffect, useState } from "react";

import HostsPage from "./pages/HostsPage";
import PlaceholderPage from "./pages/PlaceholderPage";
import WorkspacePanel from "./pages/workspace/WorkspacePanel";
import MockConfirmationHost from "./pages/runtime/MockConfirmationHost";
import type { HostSummary } from "./bindings";
import { useHostsStore } from "./stores/hosts";
import { useRuntimeStore } from "./stores/runtime";
import "./app.css";
import "./workspace.css";

type View = "hosts" | "workspace" | "audit" | "settings";

const navigation: Array<{ id: View; label: string; hint: string }> = [
  { id: "hosts", label: "主机", hint: "元数据" },
  { id: "workspace", label: "工作区", hint: "终端 + AI" },
  { id: "audit", label: "审计", hint: "未实现" },
  { id: "settings", label: "设置", hint: "未实现" },
];

const placeholders: Record<Exclude<View, "hosts" | "workspace">, {
  title: string;
  phase: string;
  description: string;
  dependencies: string[];
}> = {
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
 * Application shell. Host metadata and the connected workspace are the
 * implemented surfaces; audit and settings state that they are not implemented
 * instead of presenting fake data.
 */
export default function App() {
  const [view, setView] = useState<View>("hosts");
  /** The host the workspace is currently attached to; cleared on exit. */
  const [activeHost, setActiveHost] = useState<HostSummary | null>(null);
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

  // Leaving the workspace drops the selection. Reloading the host list is what
  // refreshes connection state; the workspace never caches an authorization.
  const exitWorkspace = () => {
    setActiveHost(null);
    setView("hosts");
  };

  const openWorkspace = (host: HostSummary) => {
    setActiveHost(host);
    setView("workspace");
  };

  const active = navigation.find((item) => item.id === view) ?? navigation[0];
  const modeLabel = runtime?.mode === "mock" ? "MOCK" : runtime?.mode === "real" ? "REAL" : "RUNTIME";
  const modeNote = runtime?.mode === "mock"
    ? "内存模拟 · 不执行真实命令"
    : runtime?.mode === "real"
      ? "真实后端 · 契约未就绪"
      : status === "error"
        ? "初始化失败 · 未降级到 mock"
        : "正在初始化…";

  const workspaceReady = view === "workspace" && runtime !== null && activeHost !== null;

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
          {navigation.map((item) => {
            const needsHost = item.id === "workspace" && activeHost === null;
            return (
              <button
                key={item.id}
                type="button"
                className="nav-item"
                aria-current={view === item.id ? "page" : undefined}
                onClick={() => {
                  if (item.id === "workspace" && activeHost === null) {
                    setView("hosts");
                    return;
                  }
                  setView(item.id);
                }}
              >
                <span className="nav-item-label">{item.label}</span>
                <span className="nav-item-hint">{needsHost ? "选择主机" : item.hint}</span>
              </button>
            );
          })}
        </nav>

        <div className="nav-spacer" />

        <section className="nav-runtime" aria-label="运行时状态">
          <span className={`mode-badge mode-${runtime?.mode ?? "none"}`}>{modeLabel}</span>
          <p>{modeNote}</p>
          {activeHost && <p className="nav-active-host">工作区：{activeHost.label}</p>}
          {status === "error" && error && <p className="nav-runtime-error">{error.title}</p>}
        </section>

        {import.meta.env.DEV && (
          <a className="nav-dev-link" href="/workspace.html" target="_blank" rel="noreferrer">
            开发入口 · 工作区独立视图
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
        <div className={`workspace-body${workspaceReady ? " workspace-body-full" : ""}`}>
          {view === "hosts" ? (
            <HostsPage onOpenWorkspace={openWorkspace} />
          ) : view === "workspace" ? (
            workspaceReady && runtime && activeHost ? (
              <WorkspacePanel
                key={activeHost.hostId}
                client={runtime.client}
                host={activeHost}
                confirmation={runtime.mockConfirmation}
                onExit={exitWorkspace}
              />
            ) : (
              <PlaceholderPage
                title="工作区"
                phase="需要先选择主机"
                description="从主机页选择一台主机进入工作区。终端和 AI 对话都绑定在当前会话上。"
                dependencies={["session_connect", "terminal_attach", "ai_send_message"]}
              />
            )
          ) : (
            <PlaceholderPage {...placeholders[view]} />
          )}
        </div>
      </main>

      {runtime?.mockConfirmation && <MockConfirmationHost confirmation={runtime.mockConfirmation} />}
    </div>
  );
}
