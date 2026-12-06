import { useCallback, useEffect, useState } from "react";

import type { HostSummary } from "../../bindings";
import { toErrorView, type ErrorView } from "../../lib/errors";
import { authLabels } from "../../lib/host-copy";
import { createRuntime, type Runtime } from "../../lib/runtime";
import MockConfirmationHost from "../../components/runtime/MockConfirmationHost";
import WorkspacePanel from "./WorkspacePanel";

/**
 * Standalone `/workspace.html` entry: host picker + `WorkspacePanel`.
 *
 * This page owns its own runtime because it runs outside the main app shell.
 * The main app injects its existing client into `WorkspacePanel` instead, so the
 * panel logic is shared while each entry keeps exactly one runtime.
 */
export default function WorkspacePage() {
  const [runtime, setRuntime] = useState<Runtime | null>(null);
  const [error, setError] = useState<ErrorView | null>(null);
  const [hosts, setHosts] = useState<HostSummary[]>([]);
  const [selected, setSelected] = useState<HostSummary | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    let active = true;
    let created: Runtime | null = null;
    void (async () => {
      try {
        const value = await createRuntime();
        created = value;
        if (!active) {
          value.client.dispose();
          return;
        }
        setRuntime(value);
        const list = await value.client.commands.hostsList();
        if (!active) return;
        setHosts(list);
      } catch (reason) {
        if (active) setError(toErrorView(reason));
      } finally {
        if (active) setLoading(false);
      }
    })();
    return () => {
      active = false;
      created?.client.dispose();
    };
  }, []);

  const exit = useCallback(() => setSelected(null), []);

  const mode = runtime?.mode ?? "unknown";

  return (
    <div className="workspace-shell">
      <header className="workspace-topbar">
        <div className="workspace-brand">
          <span className="brand-mark">&gt;_</span>
          <div>
            <strong>Signet</strong>
            <span className="workspace-brand-sub">连接后工作区 · 独立入口</span>
          </div>
        </div>
        <div className="workspace-topbar-right">
          <span className={`mode-badge mode-${mode}`}>
            {mode === "mock" ? "MOCK" : mode === "real" ? "REAL" : "…"}
          </span>
        </div>
      </header>

      {selected && runtime ? (
        <WorkspacePanel
          key={selected.hostId}
          client={runtime.client}
          host={selected}
          onExit={exit}
        />
      ) : (
        <section className="workspace-connect" aria-busy={loading}>
          <h1>选择主机并连接</h1>
          <p role="status">
            {loading
              ? "正在初始化后端运行时…"
              : runtime?.mode === "real"
                ? "选择一台主机连接。连接需要凭据，未知主机的指纹需要你核对；终端与 AI 对话都绑定在该会话上。"
                : runtime?.mode === "mock"
                  ? "选择一台主机连接。当前是内存 mock，不建立真实 SSH，也不执行任何命令。"
                  : "后端不可用，工作区不可用。"}
          </p>
          {error && (
            <div className="alert error" role="alert">
              <strong>{error.title}</strong>
              <p>{error.recovery}</p>
            </div>
          )}
          {!loading && !error && runtime?.mode === "real" && hosts.length === 0 && (
            <p className="workspace-connect-empty">
              还没有已保存的主机。请先在主应用的主机页添加一台，再回到这里连接。
            </p>
          )}
          {!loading && hosts.length > 0 && (
            <ul className="host-picker">
              {hosts.map((item) => (
                <li key={item.hostId}>
                  <button type="button" className="host-pick" onClick={() => setSelected(item)}>
                    <strong>{item.label}</strong>
                    <span>
                      {item.username}@{item.host}:{item.port}
                    </span>
                    <span className="host-pick-meta">
                      {authLabels[item.authKind]} · 凭据
                      {item.credential.configured ? "已配置" : "未配置"}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>
      )}

      {/*
        Entry-level ownership: exactly one confirmation host per entry, so a
        pending mock confirmation can never be rendered twice.
      */}
      {runtime?.mockConfirmation && <MockConfirmationHost confirmation={runtime.mockConfirmation} />}
    </div>
  );
}
