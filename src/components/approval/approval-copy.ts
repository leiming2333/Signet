import type {
  ApprovalDecisionKind,
  ApprovalResultStatus,
  CapabilityTag,
  ConfirmationSource,
  EffectiveScope,
  RiskLevel,
} from "../../bindings";

export const riskLabels: Record<RiskLevel, string> = {
  low: "低风险",
  medium: "中风险",
  high: "高风险",
  critical: "严重风险",
};

export const decisionLabels: Record<ApprovalDecisionKind, string> = {
  allowOnce: "仅本次",
  allowConversationScope: "本对话同类不再询问",
  deny: "拒绝",
};

export const capabilityLabels: Record<CapabilityTag, string> = {
  readFile: "读取文件",
  writeFile: "写入文件",
  deleteFile: "删除文件",
  privilege: "提权",
  networkEgress: "网络出站",
  packageManager: "包管理",
  serviceControl: "服务控制",
  processControl: "进程控制",
  systemConfig: "系统配置",
  bootConfig: "引导配置",
  disk: "磁盘",
  userManagement: "用户管理",
  unknown: "未知能力",
};

export const resultLabels: Record<ApprovalResultStatus, string> = {
  approved: "后端已批准",
  denied: "已拒绝",
  expired: "已过期",
};

export const scopeLabels: Record<EffectiveScope, string> = {
  once: "仅本次",
  conversation: "本对话同类",
  none: "无授权",
};

export const confirmedByLabels: Record<ConfirmationSource, string> = {
  nativeDialog: "系统确认框",
  conversationScope: "本对话已授权",
  policy: "策略自动放行",
};