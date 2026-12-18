import { create } from "zustand";

import type { HostSummary } from "../bindings";

export type WorkspaceTabStatus =
  | "connecting"
  | "needs-input"
  | "connected"
  | "disconnected"
  | "failed";

export type WorkspaceTab = {
  /** 打开标签时的主机快照；会话地址以面板内的 SessionInfo 为准。 */
  host: HostSummary;
  status: WorkspaceTabStatus;
  /** 连接成功后由面板上报，关闭标签时用来调用 session_close。 */
  sessionId: string | null;
};

export type OpenWorkspaceResult = "opened" | "focused" | "limit";

/** 每个标签都保留一条 SSH 传输与一个 xterm 实例，上限是内存约束。 */
export const WORKSPACE_TAB_LIMIT = 8;

type WorkspacesState = {
  tabs: WorkspaceTab[];
  activeHostId: string | null;
  open: (host: HostSummary) => OpenWorkspaceResult;
  activate: (hostId: string) => void;
  close: (hostId: string) => void;
  report: (hostId: string, status: WorkspaceTabStatus, sessionId: string | null) => void;
  reset: () => void;
};

const initialState = {
  tabs: [] as WorkspaceTab[],
  activeHostId: null as string | null,
};

/**
 * 打开的工作区标签。只保存主机元数据、标签状态和会话 id，
 * 终端字节、AI 对话和凭据仍然留在各自的面板与后端。
 */
export const useWorkspacesStore = create<WorkspacesState>()((set, get) => ({
  ...initialState,

  open(host) {
    const existing = get().tabs.find((tab) => tab.host.hostId === host.hostId);
    if (existing) {
      // 后端一主机一传输：重复连接只能聚焦已有标签，不能再开一个会话。
      set({ activeHostId: host.hostId });
      return "focused";
    }
    if (get().tabs.length >= WORKSPACE_TAB_LIMIT) return "limit";
    set((state) => ({
      tabs: [...state.tabs, { host, status: "connecting", sessionId: null }],
      activeHostId: host.hostId,
    }));
    return "opened";
  },

  activate(hostId) {
    if (!get().tabs.some((tab) => tab.host.hostId === hostId)) return;
    if (get().activeHostId !== hostId) set({ activeHostId: hostId });
  },

  close(hostId) {
    set((state) => {
      const index = state.tabs.findIndex((tab) => tab.host.hostId === hostId);
      if (index < 0) return state;
      const tabs = state.tabs.filter((tab) => tab.host.hostId !== hostId);
      if (state.activeHostId !== hostId) return { tabs };
      // 关闭活动标签后优先激活右侧邻居，没有则退回左侧。
      const next = tabs[index] ?? tabs[index - 1] ?? null;
      return { tabs, activeHostId: next?.host.hostId ?? null };
    });
  },

  report(hostId, status, sessionId) {
    set((state) => {
      const index = state.tabs.findIndex((tab) => tab.host.hostId === hostId);
      if (index < 0) return state;
      const tab = state.tabs[index];
      // 面板每次渲染都会上报，值没变时返回原状态，避免无意义的重渲染。
      if (tab.status === status && tab.sessionId === sessionId) return state;
      const tabs = state.tabs.slice();
      tabs[index] = { ...tab, status, sessionId };
      return { tabs };
    });
  },

  reset() {
    set({ ...initialState });
  },
}));
