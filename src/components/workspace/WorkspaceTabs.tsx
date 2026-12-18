import type { KeyboardEvent } from "react";

import { redactForDisplay } from "../../lib/redaction";
import type { WorkspaceTab, WorkspaceTabStatus } from "../../stores/workspaces";

const STATUS_LABEL: Record<WorkspaceTabStatus, string> = {
  connecting: "连接中",
  "needs-input": "等待确认",
  connected: "已连接",
  disconnected: "已断线",
  failed: "连接失败",
};

type Props = {
  tabs: WorkspaceTab[];
  activeHostId: string | null;
  closingHostId: string | null;
  onActivate: (hostId: string) => void;
  onClose: (hostId: string) => void;
};

/**
 * 工作区标签栏。纯展示：不读 store、不发命令，关闭动作由容器决定。
 * 标签按钮与关闭按钮是兄弟节点，避免嵌套按钮。
 */
export default function WorkspaceTabs({
  tabs,
  activeHostId,
  closingHostId,
  onActivate,
  onClose,
}: Props) {
  const moveFocus = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
    event.preventDefault();
    const delta = event.key === "ArrowRight" ? 1 : -1;
    const next = tabs[(index + delta + tabs.length) % tabs.length];
    if (!next) return;
    onActivate(next.host.hostId);
    document.getElementById(`workspace-tab-${next.host.hostId}`)?.focus();
  };

  return (
    <div className="workspace-tabs" role="tablist" aria-label="打开的工作区">
      {tabs.map((tab, index) => {
        const active = tab.host.hostId === activeHostId;
        const closing = closingHostId === tab.host.hostId;
        const label = redactForDisplay(tab.host.label);
        return (
          <div key={tab.host.hostId} className={`workspace-tab${active ? " active" : ""}`}>
            <button
              type="button"
              role="tab"
              id={`workspace-tab-${tab.host.hostId}`}
              aria-selected={active}
              aria-controls={`workspace-panel-${tab.host.hostId}`}
              aria-label={`${label}，${redactForDisplay(tab.host.username)}@${tab.host.host}，${STATUS_LABEL[tab.status]}`}
              tabIndex={active ? 0 : -1}
              className="workspace-tab-main"
              onClick={() => onActivate(tab.host.hostId)}
              onKeyDown={(event) => moveFocus(event, index)}
            >
              <span
                className={`workspace-tab-dot status-${tab.status}`}
                aria-hidden="true"
              />
              <span className="workspace-tab-label">{label}</span>
              <span className="workspace-tab-addr mono">
                {redactForDisplay(tab.host.username)}@{tab.host.host}
              </span>
            </button>
            <button
              type="button"
              className="workspace-tab-close"
              aria-label={`关闭 ${label} 标签`}
              disabled={closing}
              onClick={() => onClose(tab.host.hostId)}
            >
              ×
            </button>
          </div>
        );
      })}
    </div>
  );
}
