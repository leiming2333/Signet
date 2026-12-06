import type { CommandError, ErrorCode } from "../bindings";

type ErrorCopy = { title: string; recovery: string };

const copy = {
  invalidArgument: { title: "输入不符合要求", recovery: "检查标出的字段后重新提交。" },
  notFound: { title: "目标已不存在", recovery: "刷新列表或重新选择当前会话。" },
  conflict: { title: "操作与当前状态冲突", recovery: "检查重复配置，或等待正在进行的系统确认结束。" },
  internal: { title: "内部处理失败", recovery: "刷新状态后重试；不要重复提交未核对的审批。" },
  unavailable: { title: "所需能力暂不可用", recovery: "检查依赖和后端契约是否就绪；审批不会因此自动放行。" },
  timeout: { title: "等待结果超时", recovery: "先刷新核对状态，再决定是否重试。" },
  cancelled: { title: "操作已取消", recovery: "可以返回并重新发起操作。" },
  challengeExpired: { title: "主机指纹确认已过期", recovery: "重新连接，获取新的指纹确认请求。" },
  challengeNotFound: { title: "主机指纹确认已失效", recovery: "不要复用旧请求，请重新连接。" },
  credentialRequired: { title: "需要连接凭据", recovery: "输入密码或私钥口令；可显式选择仅在内存中使用。" },
  credentialInvalid: { title: "凭据格式不符合要求", recovery: "检查认证方式并重新输入凭据。" },
  credentialStoreUnavailable: { title: "系统钥匙串不可用", recovery: "稍后重试，或显式选择仅在内存中使用。" },
  authFailed: { title: "SSH 认证失败", recovery: "核对用户名和认证方式，重新输入凭据。" },
  hostUnreachable: { title: "无法访问主机", recovery: "检查地址、端口和网络后重试。" },
  hostKeyChanged: { title: "主机密钥已变化，连接被拒绝", recovery: "独立核对新指纹后，删除主机并重新添加、确认信任；不能忽略后继续。" },
  notConnected: { title: "SSH 会话已断开", recovery: "手动重新连接；旧提议和授权不能复用。" },
  sessionBusy: { title: "主机已有活动连接", recovery: "等待连接完成，或先关闭已有会话。" },
  reconnectFailed: { title: "重连失败", recovery: "保留当前画面，检查网络或凭据后手动重试。" },
  terminalAlreadyAttached: { title: "会话已有终端", recovery: "复用已有终端，或先 detach 再打开。" },
  terminalNotAttached: { title: "终端尚未打开", recovery: "重新 attach 终端后再输入。" },
  ptyUnavailable: { title: "服务器拒绝分配终端", recovery: "检查 SSH 服务的 PTY 权限和限制。" },
  hostInUse: { title: "主机仍有活动会话", recovery: "先关闭会话再删除；不提供强制删除。" },
  sftpUnavailable: { title: "该服务器不支持文件传输", recovery: "服务器的 SSH 未启用 SFTP 子系统；仍可使用终端。" },
  remotePathDenied: {
    title: "远端拒绝该路径",
    recovery: "检查远端路径是否存在、类型和访问权限；目录浏览要求目录，上传写入要求目录可写，下载要求普通文件或指向文件的符号链接。",
  },
  transferBusy: { title: "该会话已有文件传输", recovery: "等待当前传输结束，或先取消它。" },
  approvalRequired: { title: "操作需要人工审批", recovery: "读取后端提议，在审批卡片中选择处理方式。" },
  approvalNotFound: { title: "审批提议已失效", recovery: "刷新当前对话，不要复用旧提议。" },
  approvalExpired: { title: "审批提议已过期", recovery: "让 AI 重新提议；不会自动重试批准。" },
  approvalAlreadyDecided: { title: "提议已有其他决策", recovery: "刷新对话查看最终结果。" },
  decisionNotAllowed: { title: "该决策不被后端允许", recovery: "刷新提议，只使用后端允许的动作。" },
  scopeNotAllowed: { title: "策略不允许本对话范围授权", recovery: "核对提议后，可以重新选择仅本次或拒绝。" },
  policyDenied: { title: "策略已拒绝该提议", recovery: "审批不能覆盖硬拒绝，请让 AI 提供替代方案。" },
  commandChanged: { title: "命令与原提议不一致", recovery: "本次不会执行，必须重新生成提议。" },
  runNotFound: { title: "AI 运行已结束或不存在", recovery: "刷新当前对话。" },
  runBusy: { title: "当前会话已有 AI 运行", recovery: "等待完成，或先取消当前运行。" },
  runCancelled: { title: "AI 运行已取消", recovery: "待决提议不会继续执行，可以重新提问。" },
  providerNotConfigured: { title: "模型尚未配置", recovery: "前往设置，配置模型及必要的 API Key。" },
  providerAuthFailed: { title: "模型认证失败", recovery: "前往设置重新输入 API Key。" },
  providerRateLimited: { title: "模型服务限流", recovery: "等待提示的冷却时间，再手动重试。" },
  providerUnavailable: { title: "模型服务不可达", recovery: "检查模型地址或网络；不影响手动终端。" },
  modelRefused: { title: "模型拒绝回答", recovery: "调整问题后重新提交。" },
  contextTooLarge: { title: "对话上下文过大", recovery: "缩短问题、重新建立对话，或更换模型。" },
  auditUnavailable: { title: "审计存储不可用", recovery: "恢复审计后再处理新的 AI 放行；不会先执行再补审计。" },
  auditKeyUnavailable: { title: "审计密钥不可用", recovery: "恢复钥匙串和审计密钥；新的 AI 放行已被阻止。" },
  invalidProvider: { title: "模型配置不符合要求", recovery: "检查 provider、模型名和 URL；远程地址必须使用 HTTPS。" },
} satisfies Record<ErrorCode, ErrorCopy>;

export type ErrorView = ErrorCopy & {
  code: ErrorCode;
  retryable: boolean;
  field: string | null;
  retryAfterMs: number | null;
};

export function isCommandError(value: unknown): value is CommandError {
  if (typeof value !== "object" || value === null) return false;
  const candidate = value as Record<string, unknown>;
  return (
    typeof candidate.code === "string" &&
    Object.hasOwn(copy, candidate.code) &&
    typeof candidate.message === "string" &&
    typeof candidate.retryable === "boolean"
  );
}

/** Never display unknown error strings, backend stacks, or arbitrary details. */
export function toErrorView(value: unknown): ErrorView {
  const error = isCommandError(value) ? value : null;
  const code = error?.code ?? "internal";
  const details = error?.details;
  const field = typeof details?.field === "string" && /^[a-zA-Z]{1,32}$/.test(details.field)
    ? details.field
    : null;
  const delay = details?.retryAfterMs;

  return {
    ...copy[code],
    code,
    retryable: error?.retryable ?? false,
    field,
    retryAfterMs:
      typeof delay === "number" && Number.isFinite(delay) && delay >= 0
        ? delay
        : null,
  };
}

export function commandError(
  code: ErrorCode,
  retryable = false,
  details?: CommandError["details"],
): CommandError {
  return {
    code,
    message: `${copy[code].title}。${copy[code].recovery}`,
    retryable,
    ...(details ? { details } : {}),
  };
}
