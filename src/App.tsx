import { useEffect, useState } from "react";

import HostsPage from "./pages/HostsPage";
import PlaceholderPage from "./pages/PlaceholderPage";
import SettingsPage from "./pages/SettingsPage";
import AuditPage from "./pages/audit/AuditPage";
import WorkspacePanel from "./pages/workspace/WorkspacePanel";
import MockConfirmationHost from "./components/runtime/MockConfirmationHost";
import Icon, { type IconName } from "./components/common/Icon";
import type { HostSummary } from "./bindings";
import { redactForDisplay } from "./lib/redaction";
import { useHostsStore } from "./stores/hosts";
import { useRuntimeStore } from "./stores/runtime";
import "./app.css";
import "./workspace.css";

type View = "hosts" | "workspace" | "audit" | "settings";

const navigation: Array<{ id: View; label: string; hint: string; icon: IconName }> = [
  { id: "hosts", label: "主机", hint: "连接资产", icon: "host" },
  { id: "workspace", label: "工作区", hint: "终端 + AI", icon: "terminal" },
  { id: "audit", label: "审计", hint: "只读哈希链", icon: "audit" },
  { id: "settings", label: "设置", hint: "模型与密钥", icon: "settings" },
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
  const mode = runtime?.mode ?? "none";
  const modeLabel = mode === "mock" ? "MOCK" : mode === "real" ? "REAL" : "RUNTIME";
  const modeNote =
    mode === "mock"
      ? "内存模拟 · 不执行真实命令"
      : mode === "real"
        ? "真实后端 · 逐项审批"
        : status === "error"
          ? "初始化失败 · 未降级到 mock"
          : "正在初始化…";

  const workspaceReady = view === "workspace" && runtime !== null && activeHost !== null;

  const go = (id: View) => {
    // The workspace is meaningless without a host: fall back to the host list
    // instead of rendering a session that does not exist.
    if (id === "workspace" && activeHost === null) {
      setView("hosts");
      return;
    }
    setView(id);
  };

  return (
    <div className="app-frame">
      <aside className="nav-rail">
        <div className="brand nav-brand">
          <div className="brand-mark" aria-hidden="true">
            &gt;_
          </div>
          <div className="brand-copy">
            <div className="brand-name">Signet</div>
            <div className="brand-sub">SSH + AI 工作区</div>
          </div>
        </div>

        <nav className="nav-list" aria-label="主导航">
          {navigation.map((item) => {
            const needsHost = item.id === "workspace" && activeHost === null;
            return (
              <button
                key={item.id}
                type="button"
                className="nav-item"
                aria-current={view === item.id ? "page" : undefined}
                onClick={() => go(item.id)}
              >
                <Icon name={item.icon} className="nav-item-icon" size={17} />
                <span className="nav-item-text">
                  <span className="nav-item-label">{item.label}</span>
                  <span className="nav-item-hint">{needsHost ? "先选择主机" : item.hint}</span>
                </span>
                {item.id === "workspace" && activeHost && <span className="nav-item-live" aria-hidden="true" />}
              </button>
            );
          })}
        </nav>

        <div className="nav-spacer" />

        {activeHost && (
          <section className="nav-session" aria-label="当前会话">
            <span className="nav-session-kicker">当前会话</span>
            <strong className="nav-session-label">{redactForDisplay(activeHost.label)}</strong>
            <span className="nav-session-addr">
              {redactForDisplay(activeHost.username)}@{redactForDisplay(activeHost.host)}:{activeHost.port}
            </span>
          </section>
        )}

        <section className="nav-runtime" aria-label="运行时状态">
          <div className="nav-runtime-head">
            <span className={`mode-badge mode-${mode}`}>{modeLabel}</span>
            <span className="nav-runtime-tag">后端</span>
          </div>
          <p>{modeNote}</p>
          {status === "error" && error && <p className="nav-runtime-error">{error.title}</p>}
        </section>

        {import.meta.env.DEV && (
          <a className="nav-dev-link" href="/workspace.html" target="_blank" rel="noreferrer">
            开发入口 · 工作区独立视图
          </a>
        )}

        <footer className="nav-footer">Signet 0.2 · 本地优先</footer>
      </aside>

      <div className="app-main">
        <header className="app-topbar">
          <div className="app-topbar-title">
            <span className="app-topbar-kicker">{active.hint}</span>
            <span className="app-topbar-crumb">{active.label}</span>
          </div>
          <div className="app-topbar-right">
            {status === "loading" && <span className="header-status">初始化中…</span>}
            {activeHost && (
              <span className="workspace-host-pill">
                <span className="status-dot" aria-hidden="true" />
                {redactForDisplay(activeHost.label)}
              </span>
            )}
            <span className={`mode-badge mode-${mode}`}>{modeLabel}</span>
          </div>
        </header>

        <div className={`app-content${workspaceReady ? " app-content-full" : ""}`}>
          {view === "hosts" ? (
            <HostsPage onOpenWorkspace={openWorkspace} />
          ) : view === "workspace" ? (
            workspaceReady && runtime && activeHost ? (
              <WorkspacePanel
                key={activeHost.hostId}
                client={runtime.client}
                host={activeHost}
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
      </div>

      <nav className="mobile-nav" aria-label="移动端主导航">
        {navigation.map((item) => (
          <button
            key={item.id}
            type="button"
            className="mobile-nav-item"
            aria-label={`移动端${item.label}`}
            aria-current={view === item.id ? "page" : undefined}
            onClick={() => go(item.id)}
          >
            <Icon name={item.icon} size={18} />
            <span>{item.label}</span>
          </button>
        ))}
      </nav>

      {runtime?.mockConfirmation && <MockConfirmationHost confirmation={runtime.mockConfirmation} />}
    </div>
  );
}
