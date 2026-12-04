import { useEffect, useState } from "react";

import HostsPage from "./pages/HostsPage";
import PlaceholderPage from "./pages/PlaceholderPage";
import SettingsPage from "./pages/SettingsPage";
import AuditPage from "./pages/audit/AuditPage";
import WorkspacePanel from "./pages/workspace/WorkspacePanel";
import MockConfirmationHost from "./pages/runtime/MockConfirmationHost";
import type { HostSummary } from "./bindings";
import { useHostsStore } from "./stores/hosts";
import { useRuntimeStore } from "./stores/runtime";
import "./app.css";
import "./workspace.css";

type View = "hosts" | "workspace" | "audit" | "settings";

const navigation: Array<{ id: View; label: string; hint: string; icon: string }> = [
  { id: "hosts", label: "主机", hint: "连接资产", icon: "⌂" },
  { id: "workspace", label: "工作区", hint: "终端 + AI", icon: "⌁" },
  { id: "audit", label: "审计", hint: "只读链", icon: "≋" },
  { id: "settings", label: "设置", hint: "模型与安全", icon: "⚙" },
];

/**
 * Application shell. Host metadata, the connected workspace and the audit log
 * are implemented surfaces; settings states what it does and does not cover.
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
      ? "真实后端 · 逐项审批"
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
                <span className="nav-item-label">
                  <span className="nav-item-icon" aria-hidden="true">{item.icon}</span>
                  <span>{item.label}</span>
                </span>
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

        <footer className="nav-footer">SSHAI 0.1 · 本地 SSH 工作区</footer>
      </aside>

      <main className="workspace-frame">
        <header className="workspace-header">
          <div className="workspace-title-group">
            <span className="workspace-kicker">工作台 / {active.hint}</span>
            <span className="workspace-crumb">{active.label}</span>
          </div>
          <div className="workspace-header-right">
            {activeHost && (
              <span className="workspace-host-pill">
                <span className="status-dot" aria-hidden="true" />
                {activeHost.label}
              </span>
            )}
            {status === "loading" && <span className="header-status">初始化中…</span>}
            <span className={`mode-badge mode-${runtime?.mode ?? "none"}`}>{modeLabel}</span>
          </div>
        </header>
        <div className={`workspace-body app-content${workspaceReady ? " workspace-body-full" : ""}`}>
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
          ) : view === "settings" ? (
            <SettingsPage />
          ) : (
            <AuditPage />
          )}
        </div>
      </main>

      <nav className="mobile-nav" aria-label="移动端主导航">
        {navigation.map((item) => {
          return (
            <button
              key={item.id}
              type="button"
              className="mobile-nav-item"
              aria-label={`移动端${item.label}`}
              aria-current={view === item.id ? "page" : undefined}
              onClick={() => {
                if (item.id === "workspace" && activeHost === null) {
                  setView("hosts");
                  return;
                }
                setView(item.id);
              }}
            >
              <span className="mobile-nav-icon" aria-hidden="true">{item.icon}</span>
              <span>{item.label}</span>
            </button>
          );
        })}
      </nav>

      {runtime?.mockConfirmation && <MockConfirmationHost confirmation={runtime.mockConfirmation} />}
    </div>
  );
}
