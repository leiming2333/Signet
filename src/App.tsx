import { useEffect, useState } from "react";

import HostsPage from "./pages/HostsPage";
import PlaceholderPage from "./pages/PlaceholderPage";
import SettingsPage from "./pages/SettingsPage";
import AuditPage from "./pages/audit/AuditPage";
import WorkspaceView from "./pages/workspace/WorkspaceView";
import MockConfirmationHost from "./components/runtime/MockConfirmationHost";
import TitleBar from "./components/layout/TitleBar";
import Icon, { type IconName } from "./components/common/Icon";
import type { HostSummary } from "./bindings";
import { redactForDisplay } from "./lib/redaction";
import { useHostsStore } from "./stores/hosts";
import { useRuntimeStore } from "./stores/runtime";
import { useWorkspacesStore, WORKSPACE_TAB_LIMIT } from "./stores/workspaces";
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
  const [tabNotice, setTabNotice] = useState<string | null>(null);
  const tabs = useWorkspacesStore((state) => state.tabs);
  const activeHostId = useWorkspacesStore((state) => state.activeHostId);
  const openTab = useWorkspacesStore((state) => state.open);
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
    if (!runtime) {
      useHostsStore.getState().reset();
      useWorkspacesStore.getState().reset();
    }
  }, [runtime]);

  // 最后一个标签关闭（或运行时被重置）后，工作区视图没有内容可显示，
  // 主动退回主机页；不留下一个空的“工作区”页面。
  useEffect(() => {
    if (view === "workspace" && tabs.length === 0) setView("hosts");
  }, [view, tabs.length]);

  /** 当前活动标签的主机；只在显示层使用，不构成会话状态。 */
  const activeHost = tabs.find((tab) => tab.host.hostId === activeHostId)?.host ?? null;

  const openWorkspace = (host: HostSummary) => {
    const result = openTab(host);
    if (result === "limit") {
      setTabNotice(`最多同时打开 ${WORKSPACE_TAB_LIMIT} 个会话，请先关闭一个标签。`);
      return;
    }
    setTabNotice(null);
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

  const workspaceReady = view === "workspace" && runtime !== null && tabs.length > 0;

  const go = (id: View) => {
    // 没有打开任何标签时，工作区没有可信内容可显示，退回主机页。
    if (id === "workspace" && tabs.length === 0) {
      setView("hosts");
      return;
    }
    setView(id);
  };

  return (
    <div className="app-shell">
      <TitleBar />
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
              const needsHost = item.id === "workspace" && tabs.length === 0;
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

          <footer className="nav-footer">Signet 0.3 · 本地优先</footer>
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
            {tabNotice && view !== "workspace" && (
              <div className="alert error hosts-alert" role="alert">
                <strong>会话数量已达上限</strong>
                <p>{tabNotice}</p>
                <button type="button" className="ghost-button small" onClick={() => setTabNotice(null)}>
                  知道了
                </button>
              </div>
            )}

            {/*
              工作区层始终挂载（有标签时），只切换可见性：切到审计或设置
              再回来，终端缓冲、AI 流和待决提议都还在。标签本身在 store 里。
            */}
            {tabs.length > 0 && runtime && (
              <WorkspaceView active={view === "workspace"} />
            )}

            {view === "workspace" ? (
              !workspaceReady && (
                <PlaceholderPage
                  title="工作区"
                  phase="需要先选择主机"
                  description="从主机页选择一台主机进入工作区。终端和 AI 对话都绑定在各自会话上。"
                  dependencies={["session_connect", "terminal_attach", "ai_send_message"]}
                />
              )
            ) : view === "hosts" ? (
              <HostsPage onOpenWorkspace={openWorkspace} />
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
    </div>
  );
}
