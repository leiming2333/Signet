import { useCallback, useEffect, useState } from "react";

import WorkspaceTabs from "../../components/workspace/WorkspaceTabs";
import { useRuntimeStore } from "../../stores/runtime";
import { useWorkspacesStore } from "../../stores/workspaces";
import WorkspacePanel from "./WorkspacePanel";

type Props = {
  /** 工作区视图是否可见；不可见时仍然保持挂载，避免丢终端缓冲和 AI 流。 */
  active: boolean;
};

/**
 * 多标签工作区容器：标签状态来自 workspaces store，连接与对话状态仍留在
 * 各自的 `WorkspacePanel` 内。关闭标签时先关后端会话，再移除面板。
 */
export default function WorkspaceView({ active }: Props) {
  const runtime = useRuntimeStore((state) => state.runtime);
  const tabs = useWorkspacesStore((state) => state.tabs);
  const activeHostId = useWorkspacesStore((state) => state.activeHostId);
  const activate = useWorkspacesStore((state) => state.activate);
  const close = useWorkspacesStore((state) => state.close);
  const report = useWorkspacesStore((state) => state.report);
  const [closingHostId, setClosingHostId] = useState<string | null>(null);

  /**
   * 切到其他页面或别的标签后，旧面板里的焦点必须移走：否则 hidden 的
   * xterm / 输入框仍持有 document.activeElement，用户在新页面打字会写进
   * 看不见的会话。
   */
  useEffect(() => {
    const element = document.activeElement;
    if (!(element instanceof HTMLElement)) return;
    const panel = element.closest(".workspace-tab-panel");
    if (!panel) return;
    const belongsToActivePanel =
      active && activeHostId !== null && panel.getAttribute("data-active") === "true";
    if (!belongsToActivePanel) element.blur();
  }, [activeHostId, active]);

  const closeTab = useCallback(
    async (hostId: string) => {
      const tab = useWorkspacesStore
        .getState()
        .tabs.find((item) => item.host.hostId === hostId);
      if (!tab) return;
      setClosingHostId(hostId);
      // `session_close` 幂等：面板自己断开过，或连接还在途中（sessionId 为空），
      // 都由这里或 useConnectionFlow 的关闭竞态兜底。
      if (tab.sessionId) {
        await runtime?.client.commands.sessionClose(tab.sessionId).catch(() => {});
      }
      close(hostId);
      setClosingHostId(null);
    },
    [runtime, close],
  );

  if (!runtime || tabs.length === 0) return null;

  return (
    <section className="workspace-view" aria-hidden={!active} data-active={active}>
      <WorkspaceTabs
        tabs={tabs}
        activeHostId={activeHostId}
        closingHostId={closingHostId}
        onActivate={activate}
        onClose={(hostId) => void closeTab(hostId)}
      />
      <div className="workspace-stack">
        {tabs.map((tab) => {
          const isActive = tab.host.hostId === activeHostId;
          return (
            <div
              key={tab.host.hostId}
              id={`workspace-panel-${tab.host.hostId}`}
              role="tabpanel"
              aria-labelledby={`workspace-tab-${tab.host.hostId}`}
              aria-hidden={!isActive}
              className="workspace-tab-panel"
              data-active={isActive}
            >
              <WorkspacePanel
                client={runtime.client}
                host={tab.host}
                active={isActive}
                onStatusChange={report}
                onExit={() => void closeTab(tab.host.hostId)}
              />
            </div>
          );
        })}
      </div>
    </section>
  );
}
