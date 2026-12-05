import type { AuthKind, ConnectionState } from "../bindings";

/**
 * Display labels for host enums.
 *
 * Shared so the host card and the standalone workspace host picker cannot drift
 * apart when the backend adds an auth kind or a connection state.
 */
export const authLabels: Record<AuthKind, string> = {
  password: "密码",
  privateKey: "私钥",
};

export const connectionLabels: Record<ConnectionState, string> = {
  idle: "未连接",
  connecting: "连接中",
  connected: "已连接",
  disconnected: "已断开",
  failed: "连接失败",
};
