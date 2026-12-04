# SSHAI IPC 契约 v1.2

- 状态：目标契约，Phase 0 基线
- 契约版本：v1.3（对 v1 的兼容修订；v1.1 为语义澄清，v1.2 为生成器落地修订，v1.3 新增模型自检命令）
- 日期：2026-12-02
- 适用版本：SSHAI 0.1.x
- 权威来源：`src-tauri` 中的 Rust 类型、命令实现和 tauri-specta 导出结果
- 前端入口：`src/bindings.ts`

这版契约描述目标行为。Rust 侧已注册并交付本契约全部 30 个命令与 3 个事件：主机存储、SSH、终端、审批、审计、AI 与设置均已接真实实现，`src/bindings.ts` 由 tauri-specta 生成。实现状态与阶段记录见 §14。

### 变更记录

**v1.1（2026-11-25，兼容修订，未修改既有命令名、入参名或错误码集合）**

1. §9.2 / §9.3：明确原生确认只用于「首次执行授权」和「范围授权的创建」。命中已有范围授权时不弹框，但必须完成同等强度的复算与校验。
2. §5.4：`ApprovalResult.confirmedBy` 增加 `conversationScope`。此前类型无法表达「范围命中直接批准」，属于类型缺口。
3. §6.3：`session_connect` 对已连接主机幂等返回既有 `SessionInfo`；`Connecting` 状态返回 `sessionBusy`。
4. §5.2：known_hosts 的权威存储改为应用数据库，`trustAndSave` 时 best-effort 同步到用户 `known_hosts`；密钥变化的恢复路径固定为「删除主机后重新添加并信任」。
5. §10.4：新增内部截断锚点 `audit.head`；`audit_verify` 的 `firstBrokenSeq` 允许指向库中已不存在的序号。
6. §4：`CommandError` 固定为 `code` / `message` / `retryable` / `details` 四字段；未知主机通过 `SessionConnectResult` 表达，不允许再使用原型期的 `fingerprint`、`hostKey` 字段或契约外错误码。
7. §14：新增阶段 1 后端交付约定（29 命令全注册、未实现返回 `unavailable`）。

修订后 `src/bindings.ts` 只需同步 `ApprovalResult.confirmedBy` 一处类型；其余为语义澄清，类型形状不变。

**v1.2（2026-11-25，生成器落地修订。IPC 命令名、参数名、事件名、错误码集合均未变，变化只发生在生成器产出的 TypeScript 包装形状）**

1. `src/bindings.ts` 不再是手写预览，改由 tauri-specta 2.0.0-rc.29 / specta rc.28 生成，文件头为生成器标记。重新生成命令：`cargo run --bin export_bindings`（工作目录 `src-tauri`）。禁止手改。
2. 无返回值命令（`hosts_delete`、`terminal_write`、`session_close` 等）的 Promise 解析为 `null`，不再是 `void`。前端 mock 需要返回 `null`。
3. `events.*.listen(cb)` 的回调收到完整 Tauri 事件对象 `{ event, id, payload }`，不再是单独的 payload。取出 `payload` 由 `src/lib/runtime/real.ts` 的适配层负责，组件和 store 仍然只看到契约载荷类型。
4. 每个生成的命令多一个末尾可选参数 `options?: InvokeOptions`；调用方可以忽略。
5. 类型不再分 `_Serialize` / `_Deserialize` 两套，导出单一类型名，与前端现有 import 一致。
6. 前端迁移清单（3 项，必须与 v1.2 同批合入）：`mock.ts` 的 void 命令改 `null`；`real.ts` 与 `mock.ts` 的事件适配改为解包 `payload`；`terminal.test.ts` 与 `RuntimeHarness.tsx` 的模拟事件按 `Event<T>` 形状构造。

不提升主版本的理由：SSH/IPC 语义没有变化，破坏面只在前端适配层，且 `real.ts` 是契约允许的薄适配位置（§1.6）。

**v1.3（2026-12-02，兼容修订。新增一个命令，未修改既有命令、事件、错误码集合或字段）**

1. §6.1 新增 `settings_test_llm`（无入参，返回 `LlmTestResult`），用于设置页的模型连通性自检。命令数 29 → 30。
2. §5.5 新增 `LlmTestResult`：`latencyMs` 与 `replyPreview`。
3. §6.6 规定自检语义：只发一次最小请求，不写对话、审计或持久化，不回传密钥；预览已脱敏且不超过 200 字节；总超时 15 秒。
4. 不新增错误码：失败复用 §4.4 的 `providerNotConfigured` / `providerAuthFailed` / `providerRateLimited` / `providerUnavailable` / `contextTooLarge` / `modelRefused`，超时复用 §4.1 的 `timeout`。

## 1. 契约地位与变更规则

1. Rust 类型和命令实现是唯一权威。`contract.md` 说明语义，`src/bindings.ts` 说明 TypeScript 形状。
2. 前端不得自行发明 command、event、错误码或字段。缺接口时先列出需要补充的内容，等 Rust 侧确认。
3. 契约变更顺序：先改 Rust 类型和实现，再重新生成 bindings，最后改前端。不能先在前端写 `invoke("new_command")`。
4. tauri-specta 接入后，`src/bindings.ts` 由生成器覆盖，任何人不得手改。生成后如果发现类型不对，改 Rust，不要改生成文件。
5. 破坏性变更提升契约主版本，并在本文档顶部记录。新增可选字段、增加错误码属于兼容变更。
6. 前端只能通过 `src/bindings.ts` 和 `src/lib/runtime/real.ts` 调用 Tauri。组件、store、测试里都不允许出现裸 `invoke`。

## 2. 威胁模型

### 2.1 信任边界

受信任：

- Rust 核心进程、策略引擎、审批拦截、审计写入
- 操作系统钥匙串
- 本地 SQLite 文件及其加密密钥（前提是钥匙串未被攻破）

不受信任：

- Webview 渲染层。它可能被 XSS、恶意依赖、调试工具或用户脚本控制。
- LLM 输出。模型可能被提示注入、幻觉或主动生成危险命令。
- 终端输出、SSH 服务器 banner、工具返回内容。可能包含控制字符、伪造提示、密钥或二进制数据。
- AI 对话文本、命令提议卡片里的说明文字。
- 首次连接时的主机公钥。TOFU 需要用户核对指纹后才能信任。

### 2.2 被绕过时会发生什么

- Webview 被控制后，可以调用任何已注册的 Tauri command，也可以伪造 `approval_decide` 的参数。
- 但不能读取钥匙串里的私钥、密码或 API Key。
- 不能绕过 Rust 侧的策略复算、审批状态检查和高危原生确认。
- 可以直接向交互式终端写入字符。这是终端通道的固有风险，见 §11。
- 可以伪造 UI 文案，让用户以为某条命令风险很低。原生确认框由 Rust 生成，不使用 webview 传入的说明。

### 2.3 不在范围内

- 操作系统或 SSHAI 二进制被攻破
- 能读取当前用户钥匙串的本地攻击者
- 物理访问、内存抓取、侧信道
- SSH 协议本身的密码学缺陷
- 用户主动批准了一条危险命令

## 3. 传输约定

- Tauri 2 `invoke`，命令名 snake_case，例如 `hosts_list`。
- JavaScript 调用参数使用 camelCase，例如 `hostId`。
- Rust 结构体统一 `#[serde(rename_all = "camelCase")]`。
- 命令返回 `Result<T, CommandError>`，bindings 使用 `ErrorHandlingMode::Throw`，Promise 拒绝值是 `CommandError`。
- 时间使用 UTC RFC3339，带毫秒，例如 `2026-11-25T08:30:00.000Z`。
- ID 使用 UUID v4 字符串。前端不得解析 ID 内容，只把它当不透明标识。
- `Option<T>` 序列化为 `null`；输入里的可选字段可以省略，后端按 `null` 处理。
- 除 `CredentialInput`、`settings_set_api_key` 的参数外，任何请求、响应、事件都不得携带秘密。

### 3.1 输入限制

| 字段 | 限制 |
|---|---|
| host label | 1–64 字符，去首尾空白后不能为空 |
| host | 1–255 字符，IPv4、IPv6 或域名，不能含空白 |
| username | 1–64 字符 |
| port | 1–65535 |
| keyPath | `privateKey` 认证必填，绝对路径或以 `~/` 开头 |
| password / passphrase | 1–4096 字符 |
| API Key | 1–8192 字符 |
| 对话文本 | 1–65536 字符，UTF-8 |
| 终端写入 | 1–65536 字节，UTF-8 |
| cols / rows | cols 20–1000，rows 5–500 |
| 审计分页 | limit 1–100，默认 50 |
| 终端输出块 | 单块不超过 32 KiB |
| 终端未确认窗口 | 1 MiB |
| 审批有效期 | 120 秒 |

后端必须重新校验并截断越界值，不能信任前端的 clamp。

## 4. 错误模型

```ts
type CommandError = {
  code: ErrorCode;
  message: string;
  retryable: boolean;
  details?: Record<string, string | number | boolean | null>;
};
```

`message` 由后端生成，面向用户，中文，不能包含密码、私钥、API Key、完整终端输出或内部堆栈。`details` 只允许放 `hostId`、`sessionId`、`proposalId`、`field`、`authKind`、`retryAfterMs` 这类定位信息。

前端按 `code` 决定重试、跳转设置、重新输入凭据或直接显示错误。不能把 `message` 当程序分支依据。

`CommandError` 只有 `code`、`message`、`retryable`、`details` 四个字段。主机公钥、指纹、挑战状态一律通过 `SessionConnectResult` 返回，不得塞进错误对象。原型期出现的 `fingerprint`、`hostKey` 字段，以及 `unknownHostKey`、`sshError`、`keyError`、`shellAlreadyOpen`、`shellNotOpen` 这些契约外错误码，在 v1.1 中不允许再出现；Rust 侧的 `CommandError` 结构必须与本节一致。

### 4.1 通用与校验

| code | 含义 | 可重试 | 前端处理 |
|---|---|---|---|
| `invalidArgument` | 参数缺失、越界或不合法 | 否 | 标出字段，不重试 |
| `notFound` | 目标不存在或已删除 | 否 | 刷新列表 |
| `conflict` | 标签重复、同一主机重复、已有原生确认框 | 否 | 显示冲突原因 |
| `internal` | 未分类内部错误 | 视情况 | 显示通用错误，记录 trace id |
| `unavailable` | 依赖不可用，例如原生对话框打不开 | 是 | 提示稍后重试 |
| `timeout` | 操作超时 | 是 | 提供重试 |
| `cancelled` | 操作被取消 | 是 | 恢复空闲状态 |
| `challengeExpired` | 主机密钥挑战已过期 | 是 | 重新连接 |
| `challengeNotFound` | 挑战不存在或已使用 | 否 | 重新连接 |

### 4.2 凭据、SSH 与主机

| code | 含义 | 可重试 | 前端处理 |
|---|---|---|---|
| `credentialRequired` | 需要密码或私钥口令 | 否 | 打开凭据输入 |
| `credentialInvalid` | 凭据格式不合法 | 否 | 重新输入 |
| `credentialStoreUnavailable` | 系统钥匙串不可用 | 是 | 提供仅本次内存保存 |
| `authFailed` | SSH 认证失败 | 否 | 重新输入凭据 |
| `hostUnreachable` | DNS、TCP 或网络不可达 | 是 | 检查地址后重试 |
| `hostKeyChanged` | 重连时发现主机密钥变化 | 否 | 硬拒绝，提示手动核对 known_hosts |
| `notConnected` | 会话不存在或已断开 | 是 | 重新连接 |
| `sessionBusy` | 同一主机已有进行中的连接 | 是 | 等待或关闭旧会话 |
| `reconnectFailed` | 重连失败 | 是 | 保留终端内容，提供重试 |
| `terminalAlreadyAttached` | 会话已有 PTY | 否 | 复用现有终端或先 detach |
| `terminalNotAttached` | 会话没有 PTY | 是 | 重新 attach |
| `ptyUnavailable` | 远端拒绝分配 PTY | 否 | 提示服务器限制 |
| `hostInUse` | 主机仍有活动会话，不能删除 | 否 | 先断开再删除 |

### 4.3 审批与策略

| code | 含义 | 可重试 | 前端处理 |
|---|---|---|---|
| `approvalRequired` | 该操作必须走审批 | 否 | 创建或刷新提议 |
| `approvalNotFound` | 提议不存在 | 否 | 刷新对话 |
| `approvalExpired` | 提议超过 120 秒 | 是 | 让 AI 重新提议 |
| `approvalAlreadyDecided` | 已用另一个决策处理过 | 否 | 显示已有结果 |
| `decisionNotAllowed` | 决策不在 `allowedDecisions` 内 | 否 | 只渲染后端给的动作 |
| `scopeNotAllowed` | 策略拒绝范围授权 | 否 | 退回仅本次 |
| `policyDenied` | 策略硬拒绝，审批也不能放行 | 否 | 显示拒绝原因 |
| `commandChanged` | 执行前命令哈希与提议不一致 | 否 | 拒绝执行并写审计 |

### 4.4 AI 与设置

| code | 含义 | 可重试 | 前端处理 |
|---|---|---|---|
| `runNotFound` | 运行不存在或已结束 | 否 | 刷新对话 |
| `runBusy` | 同一会话已有运行中的 AI 请求 | 是 | 先取消或等待 |
| `runCancelled` | 运行已取消 | 是 | 恢复输入框 |
| `providerNotConfigured` | 未配置模型或 API Key | 否 | 跳转设置 |
| `providerAuthFailed` | 模型服务拒绝认证 | 否 | 重新输入 API Key |
| `providerRateLimited` | 模型服务限流 | 是 | 按 `retryAfterMs` 重试 |
| `providerUnavailable` | 模型服务不可达 | 是 | 提供重试 |
| `modelRefused` | 模型拒绝回答 | 否 | 显示消息，允许改写 |
| `contextTooLarge` | 上下文超过模型限制 | 否 | 提示缩短对话或换模型 |
| `auditUnavailable` | 审计存储不可用 | 是 | 禁止新的 AI 执行 |
| `auditKeyUnavailable` | 审计密钥不可用 | 是 | 禁止新的 AI 执行，显示警告 |
| `invalidProvider` | 模型提供方参数不合法 | 否 | 标出字段 |

## 5. 类型

字段名、可空性和字面量联合以 `src/bindings.ts` 为准。本节写语义和约束，避免在 Markdown 里维护第二份字段定义。

### 5.1 主机与凭据

- `HostSummary`：列表用。含 `hostId`、`label`、`host`、`port`、`username`、`authKind`、`credential`、`knownHostFingerprint`、`connection`、`lastConnectedAt`、`updatedAt`。不含 `keyPath`、密码、口令或私钥内容。
- `HostDetail`：在 `HostSummary` 基础上增加 `keyPath` 和 `createdAt`。`keyPath` 只是路径，不是密钥材料。
- `HostInput`：创建和编辑主机的输入。字段为 `label`、`host`、`port`、`username`、`authKind`、`keyPath`。`authKind` 只能是 `password` 或 `privateKey`。
- `CredentialStatus`：`configured` 表示当前进程或钥匙串里有可用秘密，`persisted` 表示秘密已写入钥匙串。私钥没有口令时 `configured` 可以是 `false`，连接仍可能成功。
- `CredentialInput`：只出现在 `hosts_credentials_set` 入参里。联合类型为 `{ type: "password"; password: string }` 或 `{ type: "privateKeyPassphrase"; passphrase: string }`。不得出现在返回值和事件里。

规则：

- 创建或编辑主机时如果改了 `authKind` 或 `keyPath`，后端必须清除该主机已保存的凭据，返回的 `credential.configured` 为 `false`，前端提示重新输入。
- `persist: false` 时凭据只放内存，进程退出或显式清除后消失；`persist: true` 时写入系统钥匙串。
- 删除主机时如果有活动会话，返回 `hostInUse`；没有活动会话时删除元数据和钥匙串条目，审计记录保留。
- 同一 `label` 不区分大小写唯一；同一 `host + port + username` 不允许重复。

### 5.2 会话与主机密钥

- `SessionInfo`：已连接会话的元数据，含 `sessionId`、`hostId`、`host`、`port`、`username`、`fingerprintSha256`、`connectedAt`。不含任何认证材料。
- `SessionSummary`：会话列表用，额外含 `state` 和 `lastError`。
- `SessionConnectResult`：三选一。
  - `{ status: "connected"; session: SessionInfo }`
  - `{ status: "hostKeyChallenge"; challenge: HostKeyChallenge }`
  - `{ status: "rejected" }`
- `HostKeyChallenge`：含 `challengeId`、`host`、`port`、`keyType`、`fingerprintSha256`、`publicKey`、`reason`、`allowedDecisions`、`expiresAt`。`reason` 为 `unknown` 或 `changed`。
- `HostKeyDecision`：`trustAndSave` 或 `reject`。未知主机两者都允许；密钥变化只允许 `reject`。
- `SessionStatusEvent`：完整状态事件，含 `sessionId`、`hostId`、`state`、`reason`、`attempt`、`at`、`error`。状态为 `connecting`、`connected`、`reconnecting`、`disconnected`、`closed`、`failed` 之一。

规则：

- 首次连接未知主机必须返回挑战，不能静默写入 `known_hosts`。
- 主机密钥变化必须硬拒绝，不提供“仍然连接”按钮。恢复路径固定为：人工核对指纹 → 删除该主机 → 重新添加并信任新指纹。不提供“忘记此主机密钥”之类的单独命令。
- 挑战 120 秒过期，单次使用。`trustAndSave` 只对 `unknown` 有效。
- 挑战必须钉死首次观察到的 `fingerprintSha256`：`session_resolve_host_key` 重新连接时只接受该指纹，握手期间换成另一把密钥一律按 `hostKeyChanged` 拒绝。任何来自前端的“信任所有主机”开关都不允许存在。
- known_hosts 的权威存储是应用数据库（`known_hosts` 表，按 `host`、`port`、`keyType` 建唯一约束），`HostSummary.knownHostFingerprint` 由它派生。`trustAndSave` 成功后 best-effort 同步到用户 `~/.ssh/known_hosts`，同步失败只记录警告，不影响信任结果。
- 代价：在其它客户端已信任的主机，首次在 SSHAI 连接时仍会要求一次确认。导入现有 `known_hosts` 不在 MVP 范围内。
- `session_reconnect` 创建新的 `sessionId`，旧会话立即失效，旧审批范围、待决提议、终端 attachment 全部作废。

### 5.3 终端

- `TerminalInfo`：`sessionId`、`terminalId`、`cols`、`rows`、`windowBytes`。
- `TerminalClosedEvent`：`sessionId`、`terminalId`、`reason`、`message`。`reason` 为 `remoteEof`、`userDetach`、`connectionLost`、`replaced`、`ackTimeout`、`backendError` 之一。
- 输出通道类型是 `Channel<ArrayBuffer>`，只传原始字节。

### 5.4 AI 与审批

- `RiskAssessment`：后端算出的风险。含 `level`、`capabilities`、`summary`、`impact`、`rollback`、`reasons`、`requiresApproval`、`allowedDecisions`、`policyVersion`。前端只展示，不重算。
- `CommandProposal`：含 `proposalId`、`runId`、`conversationId`、`sessionId`、`hostId`、`tool`、`command`、`purpose`、`risk`、`status`、`createdAt`、`expiresAt`、`approval`、`execution`。
- `ProposalApproval`：`mode` 为 `once`、`conversationScope`、`policyReadOnly`；`confirmedBy` 为 `nativeDialog`、`conversationScope`、`policy`；含 `decidedAt`。
- `ProposalExecution`：`outcome` 为 `running`、`succeeded`、`failed`、`cancelled`、`blocked`；含 `exitCode`、`durationMs`、`resultPreview`。`resultPreview` 已脱敏且不超过 2 KiB。
- `ApprovalDecision`：`{ kind: "allowOnce" }`、`{ kind: "allowConversationScope" }`、`{ kind: "deny" }`。没有布尔字段。
- `ApprovalResult`：含 `status`、`decision`、`effectiveScope`、`confirmedBy`、`nativeConfirmation`、`decidedAt`。`nativeConfirmation` 为 `confirmed`、`denied`、`notRequired`。`confirmedBy` 为 `nativeDialog`、`conversationScope`、`policy` 或 `null`：`nativeDialog` 表示本次授权经过原生确认框，`conversationScope` 表示命中后端维护的对话范围授权，`policy` 表示策略自动放行的只读工具，`null` 表示拒绝或过期。
- `AiEvent`：带 `runId`、`seq`、`at` 的判别联合。类型见 §8。
- `ConversationView`：当前会话的 `messages`、`toolCalls`、`proposals`。后端最多返回最近 200 条消息、100 个工具调用和 100 个提议，更早的内容不进 MVP。

### 5.5 审计与设置

- `AuditEntry`：只读视图，含 `entryId`、`seq`、`at`、`kind`、`actor`、`sessionId`、`hostId`、`conversationId`、`proposalId`、`command`、`commandHash`、`riskLevel`、`capabilities`、`decision`、`effectiveScope`、`confirmedBy`、`exitCode`、`durationMs`、`outcome`、`hashVersion`、`prevHash`、`hash`。`command` 已脱敏，不返回密文。
- `AuditQuery`：可选过滤 `hostId`、`sessionId`、`kind`、`from`、`to`、`cursor`、`limit`。
- `AuditPage`：`entries` 和 `nextCursor`，按 `seq` 倒序。
- `AuditVerification`：`valid`、`checkedEntries`、`firstBrokenSeq`、`keyAvailable`、`checkedAt`。`valid` 只有在链完整、密文完整、密钥可用且截断锚点一致时才为 `true`；`firstBrokenSeq` 可以指向一个已不存在的序号（尾部被删除时）。
- `AppSettings`：`llm`、`policyVersion`、`auditKeyStatus`。`llm` 只含 `provider`、`baseUrl`、`model`、`apiKeyConfigured`。
- `LlmSettingsInput`：`provider`、`baseUrl`、`model`，不含 API Key。
- `LlmTestResult`：模型连通性自检结果。`latencyMs` 是一次最小请求的往返耗时（毫秒）；`replyPreview` 是模型回复经后端脱敏后的预览，最多 200 字节，不含提示词、地址或密钥。

## 6. 命令

### 6.1 命令清单

| 命令 | 入参 | 返回 | 主要错误 | 阶段 |
|---|---|---|---|---|
| `hosts_list` | — | `HostSummary[]` | `internal`, `unavailable` | P1 |
| `hosts_get` | `hostId` | `HostDetail` | `notFound` | P1 |
| `hosts_create` | `input` | `HostDetail` | `invalidArgument`, `conflict` | P1 |
| `hosts_update` | `hostId`, `input` | `HostDetail` | `invalidArgument`, `notFound`, `conflict` | P1 |
| `hosts_delete` | `hostId` | `void` | `notFound`, `hostInUse` | P1 |
| `hosts_credentials_set` | `hostId`, `credential`, `persist` | `CredentialStatus` | `invalidArgument`, `credentialInvalid`, `notFound`, `credentialStoreUnavailable` | P1 |
| `hosts_credentials_status` | `hostId` | `CredentialStatus` | `notFound` | P1 |
| `hosts_credentials_clear` | `hostId` | `void` | `notFound` | P1 |
| `sessions_list` | — | `SessionSummary[]` | `internal` | P1 |
| `session_connect` | `hostId` | `SessionConnectResult` | `credentialRequired`, `credentialInvalid`, `credentialStoreUnavailable`, `authFailed`, `hostUnreachable`, `timeout` | P1 |
| `session_resolve_host_key` | `challengeId`, `decision` | `SessionConnectResult` | `challengeExpired`, `challengeNotFound`, `decisionNotAllowed`, `credentialStoreUnavailable`, `authFailed`, `hostUnreachable` | P1 |
| `session_reconnect` | `sessionId` | `SessionInfo` | `notFound`, `credentialRequired`, `credentialStoreUnavailable`, `authFailed`, `hostKeyChanged`, `reconnectFailed` | P2 |
| `session_close` | `sessionId` | `void` | — | P1 |
| `terminal_attach` | `sessionId`, `cols`, `rows`, `output` | `TerminalInfo` | `notConnected`, `terminalAlreadyAttached`, `ptyUnavailable` | P1 |
| `terminal_write` | `sessionId`, `data` | `void` | `invalidArgument`, `terminalNotAttached` | P1 |
| `terminal_resize` | `sessionId`, `cols`, `rows` | `void` | `terminalNotAttached` | P1 |
| `terminal_ack` | `sessionId`, `bytes` | `void` | — | P1 |
| `terminal_detach` | `sessionId` | `void` | — | P2 |
| `ai_conversation_get` | `sessionId` | `ConversationView` | `notFound` | P3 |
| `ai_send_message` | `sessionId`, `text`, `onEvent` | `AiRunHandle` | `invalidArgument`, `notFound`, `runBusy`, `providerNotConfigured`, `providerAuthFailed`, `providerRateLimited`, `contextTooLarge` | P3 |
| `ai_cancel_run` | `runId` | `void` | `runNotFound` | P3 |
| `approval_decide` | `proposalId`, `decision` | `ApprovalResult` | `approvalNotFound`, `approvalExpired`, `approvalAlreadyDecided`, `decisionNotAllowed`, `scopeNotAllowed`, `policyDenied`, `commandChanged`, `unavailable` | P2 |
| `audit_list` | `query` | `AuditPage` | `invalidArgument`, `auditUnavailable` | P2 |
| `audit_get` | `entryId` | `AuditEntry` | `notFound`, `auditUnavailable` | P2 |
| `audit_verify` | — | `AuditVerification` | `auditUnavailable` | P2 |
| `settings_get` | — | `AppSettings` | `internal` | P1 |
| `settings_update_llm` | `input` | `AppSettings` | `invalidArgument`, `invalidProvider` | P3 |
| `settings_set_api_key` | `apiKey` | `AppSettings` | `invalidArgument`, `credentialStoreUnavailable` | P3 |
| `settings_clear_api_key` | — | `AppSettings` | `credentialStoreUnavailable` | P3 |
| `settings_test_llm` | — | `LlmTestResult` | `providerNotConfigured`, `providerAuthFailed`, `providerRateLimited`, `providerUnavailable`, `contextTooLarge`, `modelRefused`, `timeout` | P3 |

### 6.2 主机命令语义

- `hosts_create` 和 `hosts_update` 只保存元数据。密码、口令和 API Key 不走这两个命令。
- `hosts_update` 修改 `authKind` 或 `keyPath` 时，后端清除旧凭据；只改 label、host、port、username 时保留凭据。
- `hosts_credentials_set` 的 `credential.type` 必须和主机的 `authKind` 匹配：`password` 主机只接受密码，`privateKey` 主机只接受口令。
- `hosts_delete` 不接受 `force` 参数。活动会话必须先断开。
- `hosts_list` 的连接状态来自当前进程的会话表，不读历史状态。

### 6.3 会话与终端命令语义

- `session_connect` 只建立 SSH 连接，不打开 PTY。连接超时 20 秒。
- `session_connect` 对同一主机是幂等的：已有活动会话时返回既有 `SessionInfo`，不新建传输连接；同一主机正在连接时返回 `sessionBusy`。每个主机最多一条 SSH 传输连接，AI 工具、PTY 和 SFTP 共用它。
- `session_resolve_host_key` 只处理当前挑战，不能跳过主机密钥校验。
- `session_close` 幂等：会话不存在时也返回成功。
- `terminal_attach` 在已连接的 SSH 会话上打开 PTY，终端类型 `xterm-256color`。一个会话同时只能有一个 PTY attachment。
- `terminal_attach` 的 `output` 是本次 attachment 专用的通道。通道断开或 `terminal_detach` 后，后端停止读取并关闭 shell，但保留 SSH 会话供 AI 工具使用。
- `terminal_write` 只接受人类键入或粘贴的文本，不做命令解析，不执行命令。后端按 UTF-8 字节数校验 64 KiB 上限。
- 前端在转发 xterm `onData` 前，对含换行或超过 4 KiB 的单次输入要求二次确认；确认前不写入 PTY。这是人工输入路径的防误触，不是命令策略，也不改变后端只做长度校验的边界。
- `terminal_resize` 只调整 PTY 尺寸；后端对 cols/rows 做下限和上限 clamp。
- `terminal_ack` 的 `bytes` 是累计确认字节数。后端把大于已发送量的值截断到已发送量；旧 ack 不报错。
- 终端输出不重放。重新 attach 后只显示新输出，前端负责提示“终端已重新连接”。
- 前端不订阅 xterm 标题事件、不加载链接 addon、不实现 OSC 52；终端输出不能改变应用 UI、打开链接或写入剪贴板。
- 终端复制只响应用户快捷键（Ctrl+Shift+C、Cmd+C 或 Ctrl+Insert）和 xterm 中的人工选择；Ctrl+C 保持为远端 SIGINT。剪贴板写入失败不影响终端输入。

### 6.4 AI 命令语义

- 一个会话同一时间只能有一个 AI run。重复发送返回 `runBusy`。
- `ai_send_message` 先校验会话、模型配置和文本长度，再返回 `AiRunHandle`；模型请求在后台运行，事件通过 `onEvent` 通道发送。
- 会话的对话只存在内存里，`session_close` 后删除。MVP 不做跨会话历史。
- 后端从脱敏后的系统信息、工具结果和对话消息组装上下文。前端不得上传终端滚动缓冲或原始输出。
- `ai_cancel_run` 立即标记 run 为取消，停止读取模型流，拒绝所有待决提议；已完成或已拒绝的提议不变。待决提议的取消由 run loop 统一收口，命令层不直接解决提议。
- 工具调用串行执行，单 run 最多 4 轮模型请求、8 次工具调用。模型请求的每个工具都必须先变成后端提议并等待审批；没有“只读自动放行”例外。
- 工具执行只走 `ssh::exec` 的独立 exec channel，不写入 PTY，不经过前端。命令最长 8 KiB，输出最多 64 KiB，超时 60 秒。
- 执行前后端重新校验提议状态、命令哈希、策略、会话代际和 120 秒窗口；执行后把脱敏结果回填模型。工具失败是模型可见的结果，不是前端可执行路径。

### 6.5 审批命令语义

- `approval_decide` 只处理当前后端保存的待决提议。提议不属于当前会话、会话已断开、已过期、已决策都返回错误。
- 授予执行的决策必须先经过 Rust 侧原生确认。`allowConversationScope` 还要经过范围授权确认。
- 同一个提议重复提交同一决策是幂等的，返回已有结果；提交不同决策返回 `approvalAlreadyDecided`。
- 拒绝不需要原生确认，立即生效。
- 批准路径的审批审计写入失败时返回 `auditKeyUnavailable` / `auditUnavailable`，提议标记 `blocked`，run 收到拒绝结果，不执行。
- 命中 §9.3 已有范围授权时，`approval_decide` 不是必需步骤；后端在提议创建时完成全量复算并直接批准。前端不能请求创建、扩展或撤销范围授权。

### 6.6 审计与设置语义

- `audit_list` 按 `seq` 倒序，`cursor` 是后端生成的不透明字符串。前端不得解析或构造 cursor。
- `audit_get` 只返回脱敏命令和哈希，不返回命令密文。
- `audit_verify` 全量校验，MVP 不提供分页校验。数据量大时 UI 显示进度态并允许取消界面等待，但不能取消后端校验。
- `settings_update_llm` 的 `baseUrl` 只接受 `http://` 或 `https://`。非本机地址必须用 HTTPS；URL 里不能带用户名、密码或查询串中的密钥。
- `settings_set_api_key` 只写钥匙串，返回的 `AppSettings` 只带 `apiKeyConfigured: true`。任何日志、错误、事件都不能回显 key。
- `settings_clear_api_key` 幂等。
- `settings_test_llm` 使用**已保存**的模型配置，不读取前端表单值；未保存的修改必须先保存再自检。后端只发一次最小请求（固定系统提示、无工具、无对话上下文），不创建会话、不写对话、不写审计；API Key 只在 Rust 侧从钥匙串取出并放入请求头，返回值不含密钥、地址或提示词。`replyPreview` 经后端脱敏并截断到 200 字节。总超时 15 秒，超时返回 `timeout`；模型或 Key 未配置时失败关闭返回 `providerNotConfigured`，不发请求。

## 7. 全局事件

| 事件名 | 载荷 | 触发时机 |
|---|---|---|
| `session-status` | `SessionStatusEvent` | 连接、重连、断线、关闭、失败时。发送完整状态，不发增量。 |
| `terminal-closed` | `TerminalClosedEvent` | PTY 因远端 EOF、用户 detach、连接丢失、被替换、ack 超时或后端错误关闭时。 |
| `audit-appended` | `AuditAppendedEvent` | 审计事务提交后。只带 `entryId`、`seq`、`at`，不带命令内容。 |

事件是 fire-and-forget，没有重放。前端挂载时通过 `sessions_list`、`ai_conversation_get`、`audit_list` 自行同步。错过事件不应导致错误状态，因为状态事件携带完整状态而不是差值。

v1.2 起，`src/bindings.ts` 的 `events.*.listen` 由生成器提供，回调签名是 Tauri 的 `EventCallback<T>`，也就是收到 `{ event, id, payload }`。`payload` 的解包必须集中在 `src/lib/runtime/real.ts`；组件、store 和 mock 之外的地方不得直接 `listen`，也不得假设回调参数就是载荷。

事件载荷字段使用 camelCase，事件名使用 kebab-case。事件里不得出现密码、私钥、API Key、原始终端输出或未脱敏工具结果。

## 8. 流式通道

### 8.1 终端通道

- `terminal_attach` 传入 `Channel<ArrayBuffer>`，后端发送原始字节，不做 JSON 包装或 base64。
- 后端按 8–16 ms 或 32 KiB 合并读取结果，单块不超过 32 KiB。
- 通道保证同一 attachment 内有序。前端必须按到达顺序写入 xterm，不能并行重排。
- 背压窗口 1 MiB：后端维护 `sentBytes - ackedBytes`，超过窗口就暂停 SSH 读取。
- 前端在 xterm 的 `write` 回调里累计已消费字节，调用 `terminal_ack(sessionId, bytes)`。
- 30 秒没有收到任何 ack，后端关闭 PTY，发送 `terminal-closed`，原因是 `ackTimeout`。
- 通道发送失败时，后端停止读取并关闭 PTY；SSH 会话保留，等待用户重连或关闭。
- 终端输出可能包含控制字符和恶意转义序列。前端只交给 xterm 渲染，不写入 DOM 文本、日志或 storage。

### 8.2 AI 通道

`ai_send_message` 传入 `Channel<AiEvent>`。后端返回 `AiRunHandle` 后开始发送事件。

事件类型：

| type | 关键字段 | 说明 |
|---|---|---|
| `runStarted` | `conversationId` | 每个 run 的第一条，`seq` 从 1 开始。 |
| `assistantDelta` | `text` | 增量文本，后端按 30 ms 或 2 KiB 合并。 |
| `assistantMessage` | `text` | 完整消息，用于校正前端累积文本。 |
| `toolCallStarted` | `callId`, `tool`, `title`, `argumentPreview` | 参数预览已脱敏。 |
| `toolCallFinished` | `callId`, `status`, `durationMs`, `resultPreview`, `exitCode` | 结果预览已脱敏，最多 2 KiB。 |
| `proposalCreated` | `proposal` | 新的命令提议或策略自动放行的只读提议。 |
| `approvalResolved` | `proposalId`, `result` | 人工审批结束。策略自动放行不发这条。 |
| `runFinished` | `status`, `error` | 每个 run 最后一条，必须且只能出现一次。 |

规则：

- 同一 run 的 `seq` 连续递增。前端忽略 `seq <= lastSeq` 的重复或乱序事件。
- `runFinished` 之后不再发送该 run 的事件。
- 通道发送失败、前端取消、会话关闭都会取消 run。取消时待决提议按拒绝处理，不能继续执行。
- AI 通道只传文本和元数据，不传终端原始字节，不传秘密。
- 后端必须在流式输出前做脱敏；`assistantDelta` 本身不写入持久化存储。
- 前端渲染 AI 文本时只能当纯文本。不能把模型输出塞进 `innerHTML`，不能自动加载图片或打开链接。
- 工具调用串行执行：每次 `toolCallStarted` 之后才可能出现该调用的 `proposalCreated`、`approvalResolved` 和 `toolCallFinished`。
- 单个 run 最多 4 轮模型请求、8 次工具调用。达到任一上限时以 `runFinished(failed)` 结束，不伪造最终答复。
- 工具调用前的 `assistantDelta` 只是该轮叙述；`assistantMessage` 只承载最后一轮（无工具调用）的文本，不拼接前几轮。
- `proposalCreated` 的 `proposal.status` 可能是 `pending` 或 `approved`。后者表示命中 §9.3 范围授权，不再发送 `approvalResolved`。
- `approvalResolved` 在人工批准、人工拒绝、过期或取消时发送。取消的 `result.status` 是 `denied`，`proposal.status` 是 `cancelled`，两者含义不同：前者是审批结果，后者是提议生命周期。
- 执行前后端必须重新校验提议状态、命令哈希、策略、会话代际和 120 秒窗口；任一项失败时发 `toolCallFinished(error)`，不拉起进程。
- 工具结果最多 64 KiB，超出截断并标注；回填模型和事件预览前都先脱敏，`resultPreview` 最多 2 KiB。

## 9. 审批协议

### 9.1 状态机

```text
proposalCreated(pending) + proposal 审计
  ├─ deny
  │    └─ denied（不弹原生框）→ 写 approval 审计 → commit → 通知模型
  ├─ allowOnce / allowConversationScope
  │    ├─ 重新校验：提议状态、120 秒有效期、策略、命令哈希
  │    ├─ 决策不在 allowedDecisions → decisionNotAllowed
  │    ├─ 高危/严重请求范围授权 → decisionNotAllowed 或 scopeNotAllowed
  │    ├─ Rust 原生确认框（同一时间只允许一个）
  │    │    ├─ 确认 → approved → 写 approval 审计 → commit → 执行前复算
  │    │    └─ 取消 → denied（nativeConfirmation: denied）→ 写审计
  │    ├─ 批准审计失败 → blocked → 以拒绝结果唤醒 run，不执行
  │    └─ 原生框打不开 → unavailable，提议保持待决，不执行
  ├─ 120 秒超时
  │    └─ expired → 写审计 → 通知模型
  └─ run 取消 / 会话关闭
       └─ cancelled → 写 approval 审计（best effort）→ 通知模型
```

- 命中 §9.3 范围授权时跳过人工决策：写 `approval` 审计，`confirmed_by` 为 `conversationScope`，直接进入执行前复算。
- `approval_decide` 用 `claim_audit` 保证同一提议只写一条审批审计；重复同一决策返回已存结果，不同决策返回 `approvalAlreadyDecided`。
- 批准后到执行前还有一次 `recheck_execution`：状态、命令哈希、策略、120 秒窗口和会话代际必须全部通过。失败标记 `blocked`，不执行。
- 执行前必须先写 `execution/started` 审计；写不进去就不拉起进程。进程结束后 `executed` / `failed` 审计是 best effort，但失败不会把已执行结果改写成成功。

### 9.2 原生确认

- 所有 `exec_command` 的首次执行授权（`allowOnce`）和范围授权的创建，都必须经过 Rust 侧原生确认，即使风险等级是 low。
- 命中 §9.3 已有范围授权时不得弹出确认框；这是唯一不需要确认框的批准路径，但后端必须先按 §9.3 完成全量复算与校验。
- 原生框内容由 Rust 从提议生成：主机、命令、目的、风险、能力标签、影响范围、回滚方式、授权范围。不能使用 webview 传入的说明文本。
- 高危和严重命令的原生框只提供“仅本次”和“拒绝”。中低危可以同时提供“本对话同类”。
- 同一时间只允许一个原生确认框。并发请求返回 `conflict`，避免弹窗轰炸。
- 原生框结果绑定 `proposalId` 和一次性 nonce，不能复用到其他提议。
- 用户在原生框取消，等同于拒绝，不抛错；`ApprovalResult.nativeConfirmation` 为 `denied`。

### 9.3 本对话同类授权

- 授权由后端保存，键由 `sessionId + conversationId + tool + 排序后的 capabilities + targetFamily` 派生。前端不接触这个键。
- 默认有效期 15 分钟，从原生确认时刻算起；会话关闭、重连、对话删除立即清除。
- 只覆盖同一工具、同一能力集合、同一目标类别，且风险等级不高于授权时的等级。永远不覆盖 high 或 critical。
- 每个对话最多保留 10 条活动授权，超出时最早的一条失效。
- 命中授权时，后端必须重新算策略和命令哈希，并校验能力集合、目标类别、风险等级上限、会话代际和 15 分钟有效期全部满足，然后才直接标记 approved。提议事件里 `approval.mode` 为 `conversationScope`，`confirmedBy` 为 `conversationScope`；`ApprovalResult.confirmedBy` 与审计的 `confirmed_by` 一致，前端显示“本对话已授权”标记。
- 命中授权不触发原生确认框，也不能由前端请求创建或扩展授权；解除授权的路径只有关闭会话、重连、删除对话和 15 分钟过期。
- MVP 不提供单独撤销某条授权的命令。关闭会话或重连即可清除；后续可以增加只读授权列表和撤销命令。

### 9.4 UI 被绕过时的语义

- 直接调用 `approval_decide({ kind: "allowOnce" })` 仍会触发原生确认，不能静默执行。
- 直接对高危提议调用 `allowConversationScope` 会返回 `decisionNotAllowed`，因为该决策不在 `allowedDecisions` 里。
- 直接调用 `approval_decide` 拒绝是安全的，不会触发执行。
- 前端不缓存“已批准”状态。每次执行都由后端重新校验，不能靠 React state 自动放行。
- 前端没有“全部自动批准”开关；设置页也不提供关闭审批的选项。
- Webview 可以直接向交互式终端写字符，这是 SSH 客户端的固有风险。缓解措施见 §11，不能声称完全消除。

## 10. 审计日志

### 10.1 记录点

每条 AI 执行至少产生以下记录：

1. `proposal`：AI 提议，记录脱敏命令、命令哈希、命令密文、风险、能力标签。写入失败时提议标记 `blocked`，不进入审批。
2. `approval`：审批结果，记录请求决策、最终决策、授权范围、确认方式。批准路径必须写入成功才能唤醒执行；拒绝、过期和取消路径失败只记录日志，不改变拒绝结果。
3. `execution` / `started`：实际拉起进程前写入。写入失败时标记 `blocked`，不执行。
4. `execution` / `executed` 或 `failed`：进程退出后写入返回码和耗时。

当前所有工具（包括只读工具）都要求人工审批，因此不产生 `toolCall` 免审批记录；`toolCall` 类型保留给后续只读自动放行策略。连接和断开写 `connection` 记录；策略拒绝写 `policy` 记录。审计只追加，不更新、不删除。

### 10.2 存储字段

内部表字段：

| 字段 | 说明 |
|---|---|
| `entry_id` | UUID v4 |
| `seq` | 单调递增整数，从 1 开始 |
| `at` | UTC RFC3339 毫秒 |
| `kind` | `proposal` / `approval` / `execution` / `toolCall` / `connection` / `policy` |
| `actor` | `human` / `agent` / `system` |
| `session_id`, `host_id`, `conversation_id`, `proposal_id` | 可空外键 |
| `command_redacted` | 脱敏后的命令文本，用于展示 |
| `command_ciphertext` | 原始命令的 AES-256-GCM 密文 |
| `command_nonce` | 12 字节随机 nonce |
| `command_sha256` | 原始命令 UTF-8 字节的 SHA-256 |
| `command_ciphertext_sha256` | 密文的 SHA-256，参与哈希链 |
| `risk_level`, `capabilities` | 风险快照 |
| `policy_version` | 策略版本快照，参与哈希链；`AuditEntry` 不返回 |
| `decision`, `effective_scope`, `confirmed_by` | 审批快照 |
| `exit_code`, `duration_ms`, `outcome` | 执行结果 |
| `hash_version` | 固定为 1 |
| `prev_hash` | 上一条的 `hash`；第一条为 64 个 `0` |
| `hash` | 本条 HMAC |

`AuditEntry` 只返回 `command_redacted`、`command_sha256`、`hash`、`prev_hash` 等字段，不返回密文和 nonce。

### 10.3 密钥与加密

- 首次启动生成 32 字节审计主密钥，存入系统钥匙串，服务名 `com.sshai.app`，账户名 `audit-master-v1`。
- 用 HKDF-SHA256 从主密钥派生两个 32 字节密钥：`chain_key` 和 `command_key`，info 分别为 `sshai-audit-chain-v1` 和 `sshai-audit-command-v1`。
- 命令用 AES-256-GCM 加密，nonce 12 字节，AAD 为 `entry_id + ":" + seq + ":1"`。密文包含认证标签。
- `hash = HMAC-SHA256(chain_key, "sshai-audit-v1\n" + prev_hash + "\n" + canonical_json(payload))`。
- `payload` 包含除 `hash` 外的所有审计字段，其中命令以 `command_redacted`、`command_sha256`、`command_ciphertext_sha256` 参与，不直接放密文字节。
- 规范化 JSON 使用 RFC 8785：键排序、UTF-8、无多余空白、数字用整数表示。
- 主密钥不可用时，AI 执行和审批放行直接失败，返回 `auditKeyUnavailable`；手动终端仍可用，但 UI 必须显示审计不可用警告。

### 10.4 防篡改与权限

- SQLite 对审计表建 `BEFORE UPDATE` 和 `BEFORE DELETE` 触发器，直接 `RAISE(ABORT)`。
- 应用层不提供更新或删除审计的 command。
- Unix 上数据库、WAL、SHM 文件和导出文件权限为 `0600`，目录为 `0700`。Windows 上用当前用户专属 ACL 达到同等效果；不能把 `0o600` 当成跨平台保证。
- `audit_verify` 从头扫描，检查 `seq` 连续、`prev_hash` 链接、HMAC、密文哈希，并在密钥可用时验证 AES-GCM 认证标签。返回第一个断链的 `seq`，不尝试修复。
- 哈希链发现不了「删除末尾若干条」。因此维护内部锚点文件 `audit.head`（与数据库同目录、`0600`）：`{ seq, hash, hmac }`，每次追加后原子替换。校验时若锚点 `seq` 大于数据库最大 `seq`，判定为尾部截断，`valid: false`，`firstBrokenSeq` 取数据库最大 `seq + 1`。锚点缺失时同样不得返回 `valid: true`。
- 崩溃可能造成数据库已提交而锚点未更新。启动时数据库领先锚点视为合法崩溃窗口并重写锚点；反向（锚点领先数据库）才判定截断。
- 锚点是内部实现，不新增 IPC 字段；`audit.head` 只含序号与哈希，不含命令内容。
- 检测到断链时 UI 显示红色警告，但审计记录仍然只读可见。不能提供“重建哈希链”按钮。
- 崩溃可能留下 `started` 但没有结束记录。启动时标记为可疑执行并在审计页显示；清理策略在 Phase 4 定义。

### 10.5 脱敏

- 命令明文只在内存和加密审计记录里存在。展示、日志、错误、事件统一使用脱敏文本。
- 脱敏覆盖常见密钥、token、Authorization 头、URL 中的凭据、内网地址和长随机串。
- 脱敏不是安全边界，只是降低泄漏面。真正的高危值不应进入命令；审批 UI 要在命令里高亮可疑片段。
- AI 工具结果送进 LLM 前必须脱敏，并移除 NUL、非法 UTF-8 和除 `\n`、`\t` 外的控制字符。单次工具结果最多 64 KiB，超出截断并标注。

## 11. 安全不变量

1. 不存在前端可调用的通用命令执行 command。`exec_command` 只是 Rust 内部 Agent 工具。
2. 审批决策是枚举，不接受布尔值、`approved` 字段或前端自造的授权范围。
3. 执行前必须重新算策略、重新校验命令哈希、重新检查提议状态和有效期。
4. 所有 `exec_command` 的首次授权与范围授权创建必须经过 Rust 原生确认；高危只允许本次或拒绝。命中已有范围授权时跳过确认框，但必须完成 §9.3 的全量复算。
5. “本对话同类”授权由后端保存和清除，前端不能扩展范围、延长有效期或撤销后继续使用。
6. 密码、口令、私钥内容和 API Key 不得出现在响应、事件、日志、URL、localStorage、sessionStorage、IndexedDB 或控制台。
7. 终端输出和 AI 文本只按不可信文本处理，不拼 HTML，不自动打开链接，不写入持久化存储。
8. AI 上下文由后端从脱敏数据组装，前端不上传终端滚动缓冲。
9. 审计只追加，使用 HMAC 链和 AES-GCM 密文；没有编辑或删除入口。
10. 主机密钥变化硬拒绝，不提供忽略按钮。
11. 所有输入在后端重新校验和 clamp，不能信任前端已经校验过。
12. Mock adapter 不执行任何真实命令，不保存任何真实秘密。

## 12. Mock 对齐

- Mock 必须实现同一套 `BackendClient` 接口，覆盖全部 30 个命令和 3 个事件。
- Mock 的错误码、状态机、审批限制、审计字段必须和本契约一致；可以简化耗时，但不能放宽安全规则。
- Mock 的原生确认用明确标注“模拟系统确认”的独立对话框表示，不能直接自动批准。
- Mock 收到密码、口令或 API Key 时只校验非空，立即丢弃，只保留 `configured` 布尔值。
- Mock 不写 localStorage、sessionStorage、IndexedDB 或 Cookie；刷新后回到种子数据。
- Mock 的故障场景开关只在开发构建出现：断线、慢网、未知主机、密钥变化、高危提议、模型限流、审计断链。
- 用类型检查保证 mock 和 real 实现同一接口；用清单测试保证 bindings 里的每个 command 都有 mock handler。

## 13. 契约测试清单

- 命令清单测试：`contract.md`、`bindings.ts`、Rust `collect_commands!` 三方的命令名和参数名一致。
- 生成产物测试：`src/bindings.ts` 首行必须是生成器标记；契约测试直接解析该文件，不允许手写形状混入。
- 命令面测试：30 个命令全部注册；`real.ts` 的 `DELIVERED_COMMANDS` 与 bindings 命令清单一致；审批 stub 已被真实状态机替换，但任何批准都必须经过原生确认和审批审计。
- 裸调用扫描：`src` 下除 `bindings.ts` 和 `runtime/real.ts` 外没有 `invoke("...")`；遗留 `api.ts` 已删除，没有迁移债豁免。
- 事件清单测试：三个事件名和载荷类型一致，AI 通道事件是判别联合。
- 高危拦截：critical 提议的 `allowedDecisions` 不含 scope；UI 不渲染该按钮；直接请求 scope 返回 `decisionNotAllowed`。
- 原生确认：allowOnce 在没有原生确认时不能执行；原生取消返回 denied；第二个并发确认返回 `conflict`。
- 拒绝路径：deny 后没有执行记录，审计有 proposal 和 approval 两条。
- 工具循环：拒绝结果回填模型；批准审计或执行启动审计失败时不执行；4 轮或 8 次调用上限以 `runFinished(failed)` 结束；`assistantMessage` 只包含最后一轮文本。
- 范围授权：命中范围时命令哈希仍校验；重连后旧范围失效；高危不命中。
- 终端背压：1 MiB 窗口、ack 累计、30 秒超时、通道断开停止读取。
- AI 顺序：seq 连续，重复和乱序被忽略，runFinished 只出现一次。
- 审计链：篡改任意字段、密文或 prev_hash 都能被 `audit_verify` 发现；删除尾部条目由 `audit.head` 锚点发现。
- 脱敏：密钥、token、内网地址、二进制和控制字符不会进入 LLM 上下文或前端事件。
- 生成物时效：重新生成 `src/bindings.ts` 后 `pnpm typecheck` 与契约清单测试必须同时通过；生成文件不得手改。
- Mock 对齐：每个 command 有 handler，mock 不执行真实命令，不写 storage。

## 14. 实现状态

| 能力 | 当前 | 目标阶段 |
|---|---|---|
| IPC 契约与 bindings 生成 | tauri-specta 已接入，`src/bindings.ts` 为生成产物（30 命令 / 3 事件 / 42 错误码） | 完成 |
| 命令注册与错误模型 | 30 命令全部注册并交付；42 码闭集 + `retryable` 派生 | 完成 |
| SSH 连接、密码/私钥认证、known_hosts | P1c 完成：russh 传输层、密码/私钥认证、未知主机挑战、密钥变化硬拒绝；`known_hosts` 表为权威存储并 best-effort 镜像到 `~/.ssh/known_hosts`。原型 `ssh_*` 与 `src-tauri/src/legacy/` 已删除 | 完成 |
| PTY、resize、ack、背压、detach | P1d 完成：真实 PTY、`terminal-*` 5 个命令、1 MiB 窗口与 30 秒 ack 超时；`terminal-closed` 事件已交付 | 完成 |
| 主机 CRUD、凭据 | P1b 完成主机 CRUD 与 SQLite 持久化；凭据默认只放内存，用户显式选择 `persist: true` 时写入系统钥匙串。`CredentialStatus.persisted` 如实反映，读取失败返回 `credentialStoreUnavailable`，不静默降级。修改认证方式/私钥路径、清除凭据和删除主机会尝试移除钥匙串条目 | 完成 |
| 会话列表、重连 | P2b 完成：`session_reconnect` 先退役旧会话与 PTY，再以钉死指纹重连；密钥变化硬拒绝。`session-status` 事件已交付（连接/断开/关闭/重连/失败），传输断开由后台观察 `Handle::is_closed` 检测。重连、关闭和断线都会清除审批提议与范围授权 | 完成 |
| AI 对话、流式、工具调用 | P3 完成：文本对话 + 多轮工具调用。`ai_conversation_get` / `ai_send_message` / `ai_cancel_run` 接真实 LLM（Ollama NDJSON 与 OpenAI 兼容 SSE），工具调用串行、每轮提议都需审批，执行走独立 SSH exec channel；`seq` 连续、`runFinished` 唯一 | 完成 |
| 审批、Rust 原生确认 | P3 完成：`ApprovalService` 状态机、120 秒 TTL、15 分钟范围授权、幂等决策、`claim_audit` 去重、`recheck_execution` 复算；`rfd` 系统确认框，同一时间只允许一个；批准审计失败时失败关闭 | 完成 |
| 审计、哈希链、加密命令 | P2a + P3 完成：追加-only 表（SQLite 触发器）+ HMAC-SHA256 链 + AES-256-GCM 命令密文 + 脱敏 + `audit.head` 锚点；`audit_list` / `audit_get` / `audit_verify` 与 `audit-appended` 事件已实现；连接、提议、审批、执行写真实记录，提议/批准/执行启动失败关闭 | 完成 |
| 设置、BYOK、Ollama | 设置后端完成：5 个 `settings_*` 命令真实实现。非秘密配置（provider / baseUrl / model）存 SQLite `settings` 表（schema v3），API Key 只写系统钥匙串、只回读 `apiKeyConfigured`；`auditKeyStatus` 由审计密钥实际可用性派生。`settings_test_llm` 用已保存配置发一次最小自检请求，不写对话或审计。LLM 调用由 P3 消费这些配置 | 完成 |

| 前端 real 门禁与发布安全 | `DELIVERED_COMMANDS` 覆盖全部 30 命令，`REAL_CONTRACT_READY = true`；`tauri.conf.json` 已配置生产 CSP 与独立 `devCsp`；遗留 `api.ts` / `AppPrototype.tsx` / `ConnectPanel.tsx` / `components/TerminalView.tsx` 已删除，裸 `invoke` 扫描无豁免 | 完成 |

契约变更时同步更新这张表和 `AGENTS.md` 的当前状态表。

### 14.1 Runtime 基础模块限制（2026-11-25）

- 本次只增加消费当前目标契约的前端 runtime / mock，没有新增 IPC 字段、command、event 或错误码，没有修改 Rust 或 bindings。
- `runtime/real.ts` 保持失败关闭。P1a 后 Rust 已注册 29 个契约 command，但业务实现仍是 stub；不能据此宣称 29 个目标接口已可真实调用。`REAL_CONTRACT_READY` 仍为 `false`。
- v1.1 已澄清范围授权：首次授权和范围授权创建需原生确认；命中既有范围不弹框但必须全量复算。当前 mock 不复用范围，每个新提议仍显式确认；范围命中 / TTL / 目标类别匹配只能在 Rust 实现后验收。
- mock 的审计哈希是固定格式演示值，校验由故障 fixture 控制。没有实现密文、HMAC 或真实审计写入；模拟结果不等于真实完整性证明。
- 终端流控测试验证 mock 的累计 ack、1 MiB 窗口和 30 秒未推进关闭；尚未完成 xterm 与真实 SSH 的端到端 burst 验收。
- 清单测试已覆盖 bindings / mock / Rust 注册表的三方命令名对齐；全项目无裸 invoke 与正式业务页 mock 全流程仍受原型迁移阻断。
- 2026-11-26 新增审批纯展示卡片与 runtime 容器，接入 mock 全流程。卡片只渲染后端 `allowedDecisions`，本地结果只读；验证入口不再自动调用 `approval_decide`。真实审批、原生确认和 `approval_decide` 执行语义仍未实现。

### 14.2 应用外壳与主机元数据页（2026-11-26）

- 本次只改前端：新增应用外壳、导航、主机元数据页、主机 store 和对应测试；没有新增 command、event、字段或错误码，没有修改 Rust 与 bindings。
- 主机页只消费 `hosts_list`、`hosts_get`、`hosts_create`、`hosts_update`、`hosts_delete` 与 `HostSummary` / `HostInput` / `HostDetail` 类型。表单只收集 label、host、port、username、authKind、keyPath（路径字符串），不含密码、口令或私钥内容输入。
- 删除确认、冲突、`hostInUse` 与字段校验错误都来自 mock 后端；页面不提供强制删除，不缓存主机数据到 storage。
- 连接、主机指纹挑战、凭据输入、终端、AI、审计和设置仍是明确的“未实现”占位页。真实模式继续失败关闭，不因新增页面而开放 `REAL_CONTRACT_READY`。
- 旧 `AppPrototype.tsx` / `ConnectPanel.tsx` / `TerminalView.tsx` / `lib/api.ts` 保留在磁盘但未挂载；全项目“无裸 invoke”与 `csp: null` 阻断项仍未关闭。

### 14.3 阶段 1 后端交付约定（2026-11-25）

- 29 个命令一次性注册。未实现阶段的命令集中在 `src-tauri/src/commands.rs`，只返回 `unavailable`；`approval_decide` 的 stub 不可能返回 `approved`，也不触碰 SSH、审计或任何状态。
- 原型 `ssh_*` 5 个命令不再注册。`src-tauri/src/legacy/` 仅作为迁移参考留在磁盘上，不在模块树内、不参与编译，随 P1c 删除。`trustUnknownHost` 永久废弃：未知主机只能通过 `session_resolve_host_key` 挑战流程信任，且只信任挑战内钉死的指纹。
- 凭据在阶段 1 只有内存后端，`persist: true` 返回 `credentialStoreUnavailable`；钥匙串后端接入前，任何文档、日志或 UI 都不得声称凭据已持久化。
- 阶段 1 不实现 `session_reconnect`（返回 `unavailable`）。原因：重连的核心语义是作废旧范围授权、待决提议和终端 attachment，这些对象在阶段 2 才存在。`terminal_detach` 在阶段 1 实现，因为 PTY 生命周期验收需要它。
- `audit_*` 命令在阶段 2 前返回 `auditUnavailable`；`settings_get.auditKeyStatus` 如实为 `unavailable`，不伪造密钥状态。
- 阶段 1 生成 `src/bindings.ts` 后，`REAL_CONTRACT_READY` 仍由前端保持 `false`，直到阶段 3 全部命令可用。

### 14.4 生成器落地状态（2026-11-25）

- tauri-specta 已接入：`tauri-specta = "=2.0.0-rc.29"`、`specta = "=2.0.0-rc.28"`、`specta-typescript = "=0.0.15"`。
- `Channel<ArrayBuffer>` 与 `Channel<AiEvent>` 均由生成器原生导出，**不需要**手写 Channel 封装。终端原始字节通过 `RawTerminalChunk`（手动 `IpcResponse` → `InvokeResponseBody::Raw`，手动 `Type` → `ArrayBuffer`）实现，避免被 JSON 编码成数字数组。
- 生成入口：`cargo run --bin export_bindings`（工作目录 `src-tauri`）；debug 构建启动时也会重新生成。
- `[lib] crate-type` 暂改为 `["rlib"]`（桌面专用）。恢复移动端构建时再加回 `staticlib` / `cdylib`。
- Windows 上 `cargo test` 曾因测试可执行文件缺少 Common Controls 6.0 清单而在加载阶段报 `0xc0000139`（Tauri GUI 栈引用 `comctl32!TaskDialogIndirect`，该导出只在 v6 side-by-side assembly 中存在）。已在 `src-tauri/build.rs` 用 `cargo:rustc-link-arg=/MANIFESTDEPENDENCY:...` 为库单测链接同样的清单，`cargo test --lib` 现已可运行。这不影响发布产物，也不改变任何 IPC 行为。

### 14.5 阶段 1a 交付结果（2026-11-25）

已完成：

- 契约 v1.2：`contract.md` 记录 7 条 v1.1 语义修订与 6 条 v1.2 生成器修订；`ApprovalResult.confirmedBy` 增加 `conversationScope`。
- Rust：`error.rs` 重写为 42 码闭集枚举 + `{code,message,retryable,details}`；`types/` 八个模块覆盖全部契约类型；`commands.rs` 注册全部 29 个命令，未实现者只返回 `unavailable` / `auditUnavailable`；`lib.rs` 装配 specta builder、事件挂载与 bindings 导出。
- 原型 `ssh_*` 5 个命令已从注册表移除，`src-tauri/src/legacy/` 仅作迁移参考留在磁盘上、不参与编译（P1c 删除）。
- 生成物：`src/bindings.ts` 由生成器覆盖（29 命令 / 3 事件 / 42 错误码）。
- 前端适配（契约 v1.2 要求，非新增功能）：`src/lib/runtime/types.ts` 从生成 bindings 派生命令与事件接口并在编译期校验事件名；`real.ts` 解包 `Event<T>.payload`；`mock.ts` 与 5 个 mock 子模块对无返回值命令返回 `null`；`contract.test.ts` 改为校验生成器产物与 Rust 注册表一致。

验证：`cargo test --lib` 8 项通过、`cargo check`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check`、`cargo run --bin export_bindings`、`pnpm typecheck`、`pnpm test`（45 项）全部通过。

未完成（后续子模块）：主机存储、凭据内存后端、SSH 传输层与挑战、PTY 流控、重连、策略、审批、原生确认、审计链、AI 与脱敏。

### 14.6 主机存储层接入模块树（2026-11-26）

本次只把 P1b 的存储层接入编译与启动路径，**没有**实现 `hosts_*` 命令，因此主机页仍只在 mock 模式可用。

- `src-tauri/src/storage/` 进入模块树（`lib.rs` 增加 `mod storage;`）。此前该目录只是留在磁盘上、不参与编译。
- 新增 `storage/hosts.rs`：`hosts` 表参数化 CRUD（`list` / `get` / `create` / `update` / `delete`），不持有 `Connection`、不依赖 async 与 Tauri。
- 新增 `AppState`，在 Tauri `setup` 中打开数据库并 `manage` 注入。数据库路径为 `app_data_dir()/sshai.db`（Windows 上 `%APPDATA%\com.sshai.app\sshai.db`）。打开失败会中止启动，**不会**让主机命令在无存储的情况下运行。
- 建库已验证：首次启动后 `PRAGMA user_version = 1`，`hosts` 与 `known_hosts` 两表及三个唯一索引均存在，`hosts` 行数为 0。
- 错误映射保持向内收敛：新增 `StorageError::InvalidField` / `Conflict`，分别对应契约的 `invalidArgument` / `conflict` 并通过 `field` 定位；SQLite 索引名与 SQL 原文不进入 IPC。
- `CredentialStatus` 不由存储层派生：凭据存于进程内，元数据表中任何一列都不含密码、口令或私钥内容。改 `authKind` / `keyPath` 后清除已存凭据的责任在命令层，尚未实现。
- `updatedAt` / `createdAt` 为 UTC RFC3339 带毫秒（§3）。时间为元数据，不涉及秘密。

验证：`cargo test --lib` 25 项通过（新增 17 项存储层测试）、`cargo check`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check`、`cargo run --bin export_bindings`（bindings **无 diff**）、`pnpm typecheck`、`pnpm test`（89 项）全部通过；真实启动一次并确认数据库落盘。

未完成：8 个 `hosts_*` 命令实现、凭据内存后端、`hostInUse` 判定（需会话表）、known_hosts 写入（P1c）、`REAL_CONTRACT_READY` 仍为 `false`。

### 14.7 P1b 主机持久化与凭据后端（2026-11-27）

P1b 交付完成，8 个 `hosts_*` 命令从 `unavailable` stub 变为真实实现。

- **持久化**：`hosts` 表落盘到 `app_data_dir()/sshai.db`（Windows: `%APPDATA%\com.sshai.app\sshai.db`）。参数化 CRUD，`label`（大小写不敏感）与 `host+port+username` 各有唯一约束。文件权限在 Unix 收紧为 `0o600`。
- **凭据**：新增 `src-tauri/src/credentials/`，进程内 `HashMap<hostId, Zeroizing<String>>`。`persist: true` 一律返回 `credentialStoreUnavailable`（钥匙串尚未接入，不得谎称已保存）。覆盖、清除、删除主机时旧的 `Zeroizing` 值被擦除。
- **凭据失效联动**（契约 §5.1 规则）：`hosts_update` 检测到 `authKind` 或 `keyPath` 变化时清除该主机凭据；`hosts_delete` 同时清除内存凭据。
- **`hostInUse` 未实现**：需要活动会话表，属 P1c。当前删除主机不会因会话被拒。
- **`HostConnection` 恒为 `idle`**：会话层尚不存在，不得伪造连接状态。
- **错误映射**：`StorageError::Conflict` → `conflict` + `field`，`InvalidField` → `invalidArgument` + `field`；SQLite 原文、SQL 文本、文件路径一律不进入 IPC message。
- **前端按能力开放**：`src/lib/runtime/real.ts` 的 `DELIVERED_COMMANDS` 只放行这 8 个命令。其余命令、事件订阅、`channels.terminal` / `channels.ai` 继续返回 `unavailable`。`REAL_CONTRACT_READY` 仍为 `false`，因为完整流程还需要 `session_*` / `terminal_*`。
- **验证**：通过 WebView2 CDP 驱动真实 Tauri 窗口（`VITE_BACKEND_MODE=real`），新增 / 读取 / 编辑主机，并在 SQLite 中核对到正确 UTF-8 与 `updated > created` 的时间戳。`cargo test --lib` 44 项、`pnpm test` 96 项、clippy/fmt 全部通过，`export_bindings` 无 diff。

未完成：`hostInUse`、钥匙串持久化、`session_*`、`terminal_*`。

### 14.8 P1c SSH 传输层与会话（2026-11-27）

P1c 交付完成，`sessions_list`、`session_connect`、`session_resolve_host_key`、`session_close` 从 `unavailable` stub 变为真实实现。没有新增 command、event、错误码或字段，`export_bindings` 无 diff。

- **传输层**：新增 `src-tauri/src/ssh/`。核心是两步握手——先用 `probe` 只读观察服务端主机密钥，再由调用方决定信任与否；`connect_authenticated` 只接受调用方钉死的指纹，握手期间换成另一把密钥一律按 `hostKeyChanged` 拒绝。连接与认证各 20 秒超时，超时映射为 `hostUnreachable` / `authFailed`，`russh` 原始错误文本不进入 IPC。
- **known_hosts**：新增 `src-tauri/src/storage/known_hosts.rs`，按 `host + port + keyType` 建唯一约束，应用数据库为权威存储；`trustAndSave` 成功认证后 best-effort 追加到 `~/.ssh/known_hosts`，镜像失败只记录 warning，不影响信任结果（契约 §5.2）。删除主机时一并删除其指纹，重新添加必须重新确认。挑战 120 秒 TTL、单次使用，同一主机的新挑战取代旧挑战。
- **挑战决策**：`Unknown` 只提供 `trustAndSave` / `reject`，`Changed` 只提供 `reject`（无“仍然连接”路径）。解析时区分 `challengeExpired`（存在但过期）与 `challengeNotFound`（不存在或已使用）。决策必须在该挑战的 `allowedDecisions` 内，否则 `decisionNotAllowed`。
- **单连接约束**：会话注册表加 `connecting` 集合，同一主机的并发连接返回 `sessionBusy`；连接结束（成功、失败或提前返回）通过 RAII 释放，不会把主机永久卡在“连接中”。已有会话时 `session_connect` 幂等返回既有 `SessionInfo`（契约 §6.3）。
- **凭据**：只在连接尝试期间从内存凭据后端复制一份 `Zeroizing<String>`，用完即擦除；密码主机在联网前先检查是否已配置，缺失返回 `credentialRequired`。私钥只传路径，口令一次性传入，私钥内容永不进入 webview。
- **主机视图**：`HostSummary.connection` 由活动会话派生（有会话即 `connected` 且带 `sessionId`），不再恒为 `idle`；成功连接写回 `lastConnectedAt`，`updatedAt` 不变。`hostInUse` 生效：有活动会话时删除返回 `hostInUse`，不提供强制删除。
- **前端**：新增 `components/hosts/CredentialDialog`，密码 / 私钥口令用非受控输入 + ref，提交、取消、卸载都清空 DOM；`WorkspacePanel` 增加 `needs-credential` 阶段并在凭据保存后重试连接。real 模式终端固定显示「终端尚未接入」占位，避免 `channels.terminal` 抛错把整个应用打白。事件订阅在 real 模式仍是 `unavailable`，但不再被当成连接错误展示。
- **原型清理**：`src-tauri/src/legacy/`（原型 `ssh_*`）按 §14.3 的约定在 P1c 删除。

验证：`cargo test --lib` 62 项、`pnpm test` 109 项、`pnpm typecheck`、`cargo check`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check` 全部通过，`export_bindings` 无 diff。真实桌面验收（本地 russh 测试 SSH 服务，`VITE_BACKEND_MODE=real`）：主机页 → 一次性密码 → 未知主机挑战（显示 `SHA256` 指纹）→ 信任 → 工作区显示「终端尚未接入」占位且无白屏；断开后主机卡显示已保存指纹，再次连接直接建立会话、不再要求指纹确认；新会话 ID 与首次不同。数据库核对到 `known_hosts` 行与指纹。

未完成：`session_reconnect`、`session-status` 事件、真实断线检测、PTY（P1d）、钥匙串持久化。加密私钥缺口令时目前按 `credentialInvalid` 失败，不单独弹出一次口令输入重试。

### 14.9 P1d PTY 与终端事件（2026-11-27）

P1d 交付完成：`terminal_attach`、`terminal_write`、`terminal_resize`、`terminal_ack`、`terminal_detach` 从 `unavailable` stub 变为真实实现，`terminal-closed` 事件首次真正发出。没有新增 command、event、错误码或字段，`export_bindings` 无 diff。

- **PTY**：在已认证的 SSH 会话上 `channel_open_session` → `request_pty("xterm-256color", cols, rows)` → `request_shell`，拆分读写半边后把读半边交给输出任务。一个会话同时只有一个 attachment；并发 `terminal_attach` 由 attach 预留位挡住，返回 `terminalAlreadyAttached`。
- **通道**：`terminal_attach(..., output: Channel<ArrayBuffer>)` 只发原始字节（`RawTerminalChunk`），不做 JSON 或 base64 包装；stderr 的 ExtendedData 同样进入终端。前端把字节直接写进 xterm，字节流不经过 Zustand。
- **背压**（契约 §8.1）：后端维护 `sent - acked`，达到 1 MiB 窗口就停止读取 SSH，直到收到累计 ack；`terminal_ack` 把大于已发送量的值截断，重复或回退的 ack 忽略不报错。窗口占满且 30 秒没有任何 ack 时关闭 PTY 并以 `ackTimeout` 发出 `terminal-closed`；无未确认字节时不启动计时。
- **关闭语义**：远端 EOF / Close → `remoteEof`；`terminal_detach` 与会话关闭 → `userDetach`；向 webview 通道写入失败 → `backendError`；写入 SSH 失败 → `connectionLost` 并关闭 attachment。SSH 会话本身在 detach 后保留，供后续 AI 工具复用（契约 §6.3）。移除 attachment 的一方负责发事件，因此读任务与 ack 看门狗竞争也不会重复发。
- **命令校验**：`terminal_write` 只接受人类输入，按 UTF-8 字节数校验 64 KiB 上限，不解析、不执行、不记录内容；`terminal_resize` 对 cols/rows clamp 到 20–1000 / 5–500；`terminal_ack` 对未知会话静默返回成功。会话不存在返回 `notConnected`，没有 attachment 返回 `terminalNotAttached`。
- **错误修正**：`channel_open_session` 被服务器拒绝时映射为 `ptyUnavailable` 而不是 `notConnected`——前者是服务端策略，后者会误导用户去重连。
- **前端**：`real.ts` 交付 `channels.terminal`（包一层 `Channel<ArrayBuffer>`，只把原始 channel 交给 bindings）与 `terminalClosed` 事件；`WorkspacePanel` 在 real 模式挂载真实 `TerminalView`，收到 `remoteEof` / `ackTimeout` / `backendError` 时显示「终端已关闭」并禁用输入，收到 `connectionLost` 时进入断线态；连接视图之外的错误现在也有可见横幅，不再静默。

验证：`cargo test --lib` 71 项、`pnpm test` 109 项、`pnpm typecheck`、`cargo check`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check` 全部通过，`export_bindings` 无 diff。真实桌面验收（本地 russh 测试 SSH 服务，`VITE_BACKEND_MODE=real`）：主机页 → 一次性密码 → 指纹信任 → 工作区终端出现 `[test-sshd] pty granted xterm-256color 76x35` 与 `test$ ` 提示符；键入 `hello` 由服务器回显；输入 `exit` 后服务器关闭，终端显示 `bye`、面板提示切换为「终端已关闭 · 不自动重连」、输入禁用且无白屏。

未完成：`session-status` 事件（断线只能通过 `terminal-closed` 间接感知）、`session_reconnect`、窗口占满前的提前 ack 超时（当前在窗口占满后才计时）、SFTP。

### 14.10 P2a 审计存储与哈希链（2026-11-28）

P2a 交付完成：`audit_list`、`audit_get`、`audit_verify` 从 `auditUnavailable` stub 变为真实实现，`audit-appended` 事件首次真正发出，连接/断开开始写入 `connection` 记录。没有新增 command、event、错误码或字段，`export_bindings` 无 diff。

- **存储**：schema v2 新增 `audit_entries` 表（字段同 §10.2），并用 `BEFORE UPDATE` / `BEFORE DELETE` 触发器 `RAISE(ABORT)`。迁移是增量的：已有 v1 数据库（hosts / known_hosts）直接升级，不重建。
- **密钥**：新增 `keyring = 4` 依赖，首次启动在系统钥匙串生成 32 字节主密钥（服务 `com.sshai.app`，账户 `audit-master-v1`，base64 文本存储）。HKDF-SHA256 派生 `chain_key` / `command_key`，info 与契约一致。钥匙串不可用时 `AppState.audit_keys = None`：连接审计跳过并记录 warn，手工终端照常可用；`audit_verify` 返回 `keyAvailable: false` 且 `valid: false`。
- **密文**：命令用 AES-256-GCM 加密，nonce 12 字节，AAD 为 `entryId:seq:hashVersion`，只存密文与 nonce；`AuditEntry` 只返回脱敏命令与两个 SHA-256。
- **哈希链**：`hash = HMAC-SHA256(chain_key, "sshai-audit-v1\n" + prev_hash + "\n" + canonical_json(payload))`，payload 覆盖除 `hash` 外的全部字段，`capabilities` 写为排序后的 JSON 数组并在校验时要求等于其规范化序列化。空账本第一条的 `prev_hash` 为 64 个 `0`。
- **锚点**：`audit.head` 与数据库同目录，内容 `{seq, hash, hmac}`，HMAC 输入为 `sshai-audit-head-v1\n{seq}\n{hash}`（契约只规定字段，内部输入串在此定稿）。每次追加在事务提交后原子替换（tmp + rename）。启动时 `reconcile_head`：数据库领先锚点视为崩溃窗口并重写；锚点领先数据库视为截断、保留给 `audit_verify` 报告；空库首启写 `seq 0` 种子锚点，使空账本可校验为 `valid: true` 而不是“锚点缺失”。
- **校验**：`audit_verify` 从头扫描 `seq` 连续性、`prev_hash` 链接、HMAC、密文 SHA-256 与 AES-GCM 认证标签，再比对锚点；尾部删除时 `firstBrokenSeq = 最大 seq + 1`。不提供任何修复入口。
- **脱敏**：新增 `audit/redact.rs`，覆盖私钥块、`password=` / `token:` 赋值、`Authorization` / `Bearer` / `Basic`、URL 内嵌凭据、内网 IPv4、≥32 字符的 base64/hex 随机串，并移除除 `\n` / `\t` 外的控制字符。脱敏不是安全边界。
- **查询**：`audit_list` 按 `seq` 倒序，`limit` 1–200（默认 50），`cursor` 是不透明的 `base64("seq:N")`，非法 cursor / limit 返回 `invalidArgument` 并带 `field`；`audit_get` 不存在返回 `notFound`。
- **前端**：`real.ts` 交付上述 3 个命令与 `auditAppended` 事件；新增「审计」页（替换原占位页）：类型筛选、分页、详情面板、`校验哈希链` 按钮。命令以 `<pre>` 纯文本渲染，不解析 HTML；断链只显示红色警告，记录仍只读可见，没有“重建”按钮。
- **记录点**：`session_connect` 成功写 `connection/connected`，`session_close`（仅当确实关闭了会话）写 `connection/disconnected`。审计写入失败只记录 warn，绝不因为审计故障而中断手工 SSH 会话（§10.3 的失败关闭只针对 AI 执行与审批，待 P2b 实现）。

验证：`cargo test --lib` 100 项（新增 29 项：链、篡改、截断、锚点缺失、密钥缺失、脱敏、分页、游标、密文）、`pnpm test` 114 项、`pnpm typecheck`、`cargo check`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check` 全部通过，`export_bindings` 无 diff。真实桌面验收（`VITE_BACKEND_MODE=real`）：连接 → 断开写入 4 条 `connection` 记录；审计页显示 `连接 · 已连接 / 已断开`、哈希前缀与详情；「校验哈希链」返回「哈希链完整 / 已校验 4 条 / 链路、命令密文与锚点一致」；钥匙串可用，无 `审计密钥不可用` 提示。

未完成：`proposal` / `approval` / `execution` / `policy` 记录（P2b）、`auditKeyUnavailable` 对 AI 执行与审批的失败关闭（P2b/P3）、崩溃遗留 `started` 无结束的启动标记、审计导出、`settings_get.auditKeyStatus` 仍为 stub。

### 14.11 P2b 会话状态与重连（2026-11-28）

`session_reconnect` 与 `session-status` 事件交付，会话状态不再恒为 `connected`。

- **断线检测**：连接成功后为每个会话启动观察任务，每秒检查 russh `Handle::is_closed()`（传输任务是否已退出），而不是只依赖 PTY。检测到断开时：会话状态置 `disconnected`（条目保留以便重连）、PTY 以 `connectionLost` 关闭、发出 `session-status`（reason `network`）、写一条 `connection/disconnected`（actor `system`）。
- **事件**：`session-status` 在连接成功（`connected`）、关闭（`closed`, reason `user`）、重连开始（`reconnecting`）与传输断开（`disconnected`）时发出，载荷是完整状态。`sessions_list` 现在返回真实状态而不是一律 `connected`。
- **重连语义**（契约 §6.3 / §7）：`session_reconnect` 先发出 `reconnecting`、以 `replaced` 关闭旧 PTY、移除旧会话，然后重新探测主机密钥：
  - 未信任的主机 → `reconnectFailed`（必须走挑战流程建立信任）；
  - 指纹与已存记录不同 → `hostKeyChanged`，不弹信任框、不建立会话；
  - 指纹一致 → 用钉死指纹重新认证，成功则创建**新** `sessionId`；
  - 旧会话仍处于连接态时才写一条 `connection/disconnected`（已被观察任务记录过的不重复写）。
  `session_reconnect` 不接受挑战、不返回 `rejected`：它只有成功或错误。
- **主机状态**：`hostInUse` 与 `HostSummary.connection` 只看 `connected`；僵尸会话不再阻止删除主机。删除主机会同时清理该主机的会话条目。
- **前端**：`real.ts` 交付 `sessionReconnect` 与 `sessionStatus`。`WorkspacePanel` 收到 `disconnected` 时进入断线态并提供「手动重连」；`replaced` 的终端关闭不再当作错误；重连成功后重置终端状态。

验证：真实桌面验收（本地测试 SSH 服务，宿主密钥落盘以便重启保持指纹）：
1) 连接并信任 → 杀掉服务进程 → 约 1 秒内工作区显示「会话已断开…」与「手动重连」；
2) 用同一密钥重启服务 → 点击「手动重连」→ 无错误、终端恢复、生成新会话；
3) 审计表核对到 `system/disconnected`（观察任务）与 `human/connected`（新会话），旧会话未重复记录；
4) 用**不同**密钥重启 → 点击「手动重连」→ 显示「主机密钥已变化，连接被拒绝」，没有信任提示、没有新会话。

未完成：崩溃/失败时的状态事件细分（`failed` 目前只在命令返回错误时由前端呈现）、`attempt` 恒为 0、AI 执行失败与审批结果事件。

### 14.12 设置后端（2026-11-28）

`settings_get` / `settings_update_llm` / `settings_set_api_key` / `settings_clear_api_key` 从 `unavailable` stub 变为真实实现。没有新增 command、event、错误码或字段，`export_bindings` 只带出 `session_reconnect` 的文档注释，签名无漂移。

- **存储**：schema v3 新增 `settings(key, value, updated_at)`，沿用增量迁移（`PRAGMA user_version`）。键为 `llm.provider` / `llm.base_url` / `llm.model`；缺行时返回默认值（Ollama、`http://127.0.0.1:11434`、空模型名）。**不给模型默认值**：替用户宣称一个可能没拉取的模型，等于伪造可用状态。
- **写入**：`settings_update_llm` 先校验再在一个事务里写三行，校验失败时一行都不落盘（有单测覆盖「非法更新不改动已存值」）。
- **校验**（§6.6，纯函数 + 单测）：`baseUrl` 仅接受 `http://` / `https://`；非本机地址（非 `localhost` / `127.0.0.1` / `::1` / `0.0.0.0`）必须 HTTPS；拒绝 URL 内嵌用户名或密码、拒绝带 `key` / `token` / `secret` / `password` / `auth` 的查询串、拒绝空白与控制字符、长度上限 2048。模型名必填、≤128 字符、无控制字符。失败返回 `invalidArgument` 且带 `field`（`baseUrl` / `model`）。
- **API Key**：`settings_set_api_key` 直接写系统钥匙串（service `com.sshai.app`，account `llm-api-key-v1`），长度与空值校验失败返回 `invalidArgument`（`field: apiKey`），钥匙串不可用返回 `credentialStoreUnavailable`；`settings_clear_api_key` 幂等。命令层不记录、不回显、不缓存 key，返回值只有 `apiKeyConfigured`。
- **审计密钥状态**：`AppSettings.auditKeyStatus` 由 `AppState.audit_keys` 实际是否存在派生（`available` / `unavailable`），不再是固定值。`policyVersion` 取审计模块的 `POLICY_VERSION`。
- **前端**：`real.ts` 交付 4 个 `settings_*` 命令；设置页在 real 模式可用，加载 / 错误 / 未配置三态齐备。API Key 输入为非受控 `<input type="password">` + ref，提交后无论成败都清空 DOM 值，卸载时再清一次；页面只保留 `apiKeyConfigured`。切换提供方会把 Base URL 重置为该提供方默认值并清空模型，避免把 OpenAI 地址留给 Ollama。

验证：`cargo test --lib` 112 项（新增设置 8 项：URL 规则、模型必填、默认值、trim 持久化、非法更新不落盘、snapshot 字段）、`pnpm test` 18 文件 / 114 项、`pnpm typecheck`、`cargo clippy --all-targets -D warnings` 全部通过。真实桌面验收（`VITE_BACKEND_MODE=real`）：
1) Base URL 填 `http://remote.example.test/v1` → 保存被拒，报 `invalidArgument` 且 `field: baseUrl`，未出现「已保存」；
2) 改为 `https://api.example.test/v1` + 模型 `gpt-4o-mini` → 「模型设置已保存。」，切换页面再回来三项仍在（持久化）；
3) 提交 dummy API Key → 状态变「已配置」，输入框立即清空；
4) 「清除已保存密钥」→ 回到「未配置」。

未完成：无。原列两项已补齐：LLM 实际调用与自检在 P3 / §14.17 完成；设置页在 2026-12-03 增加只读「安全状态」区块，展示 `policyVersion` 与 `auditKeyStatus`，不可用状态下明确说明 AI 工具会被阻止、手工终端仍可用。

### 14.13 P3 AI 流式对话（2026-11-29）

`ai_conversation_get` / `ai_send_message` / `ai_cancel_run` 从 `unavailable` stub 变为真实实现。本次**只交付文本对话**：没有工具调用、命令提议、审批或执行，因此 `approval_decide` 仍失败关闭，`REAL_CONTRACT_READY` 仍为 `false`。没有新增 command、event、错误码或字段，`export_bindings` 无漂移。

- **传输**：新增 `reqwest`（默认 rustls + 平台信任库）与 `futures-util`。Ollama 走 `POST {base}/api/chat` 的 NDJSON，OpenAI 兼容走 `POST {base}/chat/completions` 的 SSE `data:` 帧。两者共用同一个把增量交给回调的流解析器。
- **边界**：不跟随重定向（30x 视为不可用），避免把 `Authorization` 交给另一台主机；连接超时 15 秒、两次读取之间 120 秒；错误体最多读 8 KiB 且只用于分类，原文不进入错误、日志或 UI。
- **错误映射**：401/403 → `providerAuthFailed`；429 → `providerRateLimited`（`Retry-After` 秒转 `retryAfterMs`）；上下文超限 → `contextTooLarge`；其余 4xx 与模型缺失 → `modelRefused`；网络/5xx/畸形帧 → `providerUnavailable`；通道不可写 → 取消该 run。
- **运行循环**（`src-tauri/src/ai/`）：每个会话一个内存对话，最多 200 条消息；同一会话同时只允许一个 run，重复发送返回 `runBusy`。用户消息最多 16 KiB；上下文取最近 40 条、总计不超过 48 KiB。`seq` 从 1 连续递增，`runStarted` 首条、`runFinished` 恰好一条且之后无事件。
- **合并与脱敏**：增量按 30 ms 或 2 KiB 合并；每个增量与最终 `assistantMessage` 都先经 `audit::redact` 再发送。模型回复超过 512 KiB 时停止读取并以 `providerUnavailable` 结束。
- **取消**：`ai_cancel_run` 只用协作式取消（`Notify`），run 任务停止读取、丢弃未合并的增量、发出 `runFinished(cancelled)`；被取消的运行不写入 assistant 消息。运行结束后再取消返回 `runNotFound`。
- **生命周期**：`session_close`、`session_reconnect`（退役旧会话）、`hosts_delete` 都会删除该会话的对话并取消活动 run；断线后 `ai_conversation_get` 仍可读历史，`ai_send_message` 返回 `notConnected`。
- **系统提示**：由 Rust 固定生成，只含 `username@host:port`，明确告知模型「工具调用与命令执行尚未接入、不能读终端输出、不能声称已执行」，不接受前端传入的说明文本。
- **前端**：`real.ts` 交付 3 个命令与 `channels.ai`；工作区面板新增 `assistantMessage` 全文校正、流式期间的「停止」按钮、取消提示，以及 real 模式的输入提示。`REAL_CONTRACT_READY` 不变。

验证：`cargo test --lib` 131 项（新增 19 项：SSE/NDJSON 解析、401/429/上下文错误分类、sink 取消、完整 run 事件序列与消息落库、协作取消、鉴权失败 run）、`pnpm test` 18 文件 / 114 项、`pnpm typecheck`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check` 全部通过，`export_bindings` 无 diff。`ai::tests` 用真实 HTTP 服务与真实 `tauri::ipc::Channel` 跑通端到端事件序列。

未完成：工具调用与命令提议（需要 P2b 策略/审批）、原生确认、跨会话历史、模型连通性自检按钮、`ai_conversation_get` 的前端恢复（面板仍只靠事件累积，刷新后需重新拉取，尚未接入）。

### 14.14 P3 工具调用、审批与原生确认（2026-12-02）

`approval_decide` 从失败关闭 stub 变为真实状态机；AI run loop 现在能把模型工具调用变成“提议 → 人工审批 → 原生确认 → 复算 → SSH 执行 → 审计 → 结果回填”的完整链路。`REAL_CONTRACT_READY` 改为 `true`，`DELIVERED_COMMANDS` 覆盖全部 29 个命令。没有新增 command、event、错误码或字段，`export_bindings` 只更新了 `approval_decide` 的文档注释。

- **策略**（`src-tauri/src/policy/`）：静态分词 + 能力标签 + 风险等级 + `allowedDecisions` + 命令哈希 + `targetFamily`。未知命令、命令替换、`eval`、heredoc 一律 high；`rm -rf` 系统路径 critical；high/critical 永远不提供 `allowConversationScope`。所有工具当前都 `requires_approval: true`，没有只读自动放行。
- **审批**（`src-tauri/src/approval/`）：120 秒 TTL、15 分钟范围授权（每对话最多 10 条）、同一时间只允许一个原生框、幂等决策、`claim_audit` 防重复审计、`recheck_execution` 执行前全量复算。批准审计失败时 `block_after_audit_failure` 以拒绝结果唤醒 run，不执行；提议审计或执行启动审计失败时标记 `blocked`。
- **原生确认**：`rfd 0.18` 系统消息框，`build.rs` 为 app/test 嵌入 Common Controls 6 manifest；按钮文案由 Rust 生成，webview 不能提供说明文本。关闭窗口、取消或未知按钮一律视为拒绝。
- **执行**（`src-tauri/src/ssh/exec.rs`）：独立 exec channel，不写 PTY；60 秒超时、64 KiB 输出上限、控制字符清理、退出码回传。执行前必须先写 `execution/started` 审计。
- **run loop**（`src-tauri/src/ai/mod.rs`）：工具调用串行；单 run 最多 4 轮模型请求、8 次工具调用；工具结果脱敏后回填模型。`assistantMessage` 只承载最后一轮无工具调用的文本，不拼接前几轮。达到轮次或调用上限时以 `runFinished(failed)` 结束。
- **生命周期**：`session_close`、`session_reconnect`、`hosts_delete` 和传输断开都会清除待决提议与范围授权；旧会话代际不能复用。`ai_cancel_run` 只设置协作式取消标志，由 run loop 统一解决待决提议并发 `approvalResolved`，避免命令层与 run loop 双重解决导致事件和审计丢失。
- **前端**：`real.ts` 交付 `approvalDecide`；工作区在连接后调用 `ai_conversation_get` 恢复消息、工具卡片和提议，处理 `approvalResolved` 使卡片失效，`toolCallStarted` 后开启新的助手气泡，run 结束刷新审计。real 模式文案改为“工具调用需人工审批 · 不自动执行”。
- **发布门禁**：`tauri.conf.json` 的 `csp: null` 已替换为生产 CSP（`default-src 'self'`、`script-src 'self'`、`connect-src ipc: http://ipc.localhost`、`object-src 'none'` 等）和独立的 `devCsp`。旧的 `AppPrototype.tsx` / `ConnectPanel.tsx` / `components/TerminalView.tsx` / `lib/api.ts` 已删除，裸 `invoke` 扫描不再有迁移债豁免。

验证：`cargo test --lib` 167 项（新增审批状态机、原生选择、策略、工具调用 run loop、拒绝路径审计等）、`pnpm test` 18 文件 / 114 项、`pnpm typecheck`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check` 全部通过。`ai::tests` 用真实 HTTP 服务、真实 `tauri::ipc::Channel` 和内存 SQLite 跑通“提议 → 拒绝 → 审计 → 回填”的端到端路径。

未完成：真实桌面全流程手工验收（连接 → 终端 → 提议 → 原生确认 → 执行 → 审计）尚未在本机重新跑完；执行结束审计仍是 best effort，崩溃可能留下 `started` 而无结束记录；跨会话历史、模型连通性自检、SFTP、只读自动放行和单独撤销范围授权的命令仍未实现。

### 14.15 P3 审批执行链路补测与真机回归（2026-12-02）

本次是 §14.14 的收尾，不新增 command、event、错误码或字段；`export_bindings` 无新增 diff。目标是补上 §14.14 承认的空白：审批通过后的执行路径此前没有自动化测试。

- **可测性改造（内部类型，不是 IPC）**：`ai::ToolRuntime` 不再直接持有 `SessionRegistry` 并调用 `ssh::exec::run`，而是持有两个注入点：
  - `SessionConnectedCheck`（`Arc<dyn Fn(sessionId, hostId) -> bool>`）：生产实现读取实时会话注册表，校验 `connected` 与 `hostId`；测试注入返回 `true` 的桩。
  - `CommandExecutor` trait + `SshCommandExecutor`：生产实现调用 `ssh::exec::run`（独立 exec channel）；测试注入记录调用、返回固定 `ExecOutput` 的脚本执行器。
  生产语义不变：执行前仍然依次经过 `recheck_execution`（状态、120 秒 TTL、策略、命令哈希）、会话连通性检查、`execution/started` 必写审计。
- **新增测试**（`ai::tests`）：
  1. `an_approved_tool_call_is_audited_executed_and_fed_back`：真实 HTTP 模型服务 + 真实 `Channel` + 内存 SQLite。流程为提议 → `ApprovalService::decide(AllowOnce)`（假原生确认器返回允许）→ 审批审计行 → `commit` 释放 run loop → 复算 → `execution/started` → 执行器收到 `uptime` → `execution/executed` → 工具卡片 `ok`/退出码 0 → 最终 assistant 文本回填；断言审计里恰好两条 `execution`（started + executed）和一条 `approval`。
  2. `an_unavailable_audit_key_blocks_the_proposal_and_execution`：审计密钥为 `None` 时提议即被标记 `blocked`，运行以 `runFinished(failed, auditKeyUnavailable)` 结束，执行器零调用且审计表为空。
  3. 修正测试服务器时序：只请求一轮的用例不再等待第二连接，避免测试挂起。
- **真实传输测试**（`ssh::exec::tests`）：在进程内启动一个最小 russh 服务端（接受任意密码、实现 `exec`、stdout/stderr/非零退出码），用真实 `probe` + `connect_authenticated`（钉死指纹）建立会话并注册到 `SessionRegistry`，再调用 `ssh::exec::run`。断言 stdout 含 `executed: <command>`、stderr 被单独捕获、退出码 7 原样返回。
- **完整链路测试**（`ai::tests::an_approved_tool_call_executes_over_the_real_ssh_transport`）：模型工具调用 → `AllowOnce`（假原生确认器）→ 审批审计 → `recheck_execution` → `SshCommandExecutor` → 真实 russh exec 通道 → 执行审计 → 工具结果（含真实 stdout）回填模型。这覆盖了 §14.15 前面提到的“注入执行器”之外的最后一跳：真实 SSH 传输。
- **真机回归（real 模式，本机 mock 模型 + 独立测试 SSH 服务）**：
  - 设置页改为 Ollama 本地 + `http://127.0.0.1:11435` + 模型名，保存后持久化；
  - 新增 2223 端口测试主机 → 一次性密码 → 未知主机指纹挑战 → 信任 → 工作区终端可用；
  - 发送消息后模型产生 `exec_command` 工具调用，审批卡片显示低风险、命令、目的、能力、影响、回滚与 120 秒有效期；
  - 点击「仅本次」后出现 **Rust 原生确认框**，内容为后端生成的主机、工具、命令、目的（标注“未经验证”）、风险、能力、影响、回滚与授权范围；关闭/取消等同拒绝；
  - 拒绝路径端到端成立：工具卡片 `已拒绝`、审计出现 `proposal/proposed` 与 `approval/denied`、无 `execution` 记录，模型收到的工具结果是「未执行」。
  - 限制：自动化工具无法在该系统消息框上完成“允许”按钮的点击（任何合成输入都会被 rfd 视为取消并失败关闭）。因此**人工点击允许**这一步仍留给真实桌面验收；“允许 → 真实 SSH 执行 → 执行审计”已由上述真实 russh 传输测试覆盖。

验证：`cargo test --lib` 171 项、`pnpm test` 18 文件 / 115 项、`pnpm typecheck`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check` 全部通过；`export_bindings` 仅保留 `approval_decide` 的文档注释 diff。

未完成/风险：原生确认框的“允许”按钮仍需人工在真实桌面上点一次；`rfd` 对话框在合成输入下会被当作取消（失败关闭方向正确，但也意味着不能用脚本冒充批准）；执行结束审计仍是 best effort。

### 14.16 打包构建与生产 CSP 验收（2026-12-02）

用 `pnpm tauri build --debug --no-bundle` 生成内嵌前端的桌面产物（`target/debug/sshai.exe`），并以 `http://tauri.localhost/` 加载，此时生效的是 `csp` 而不是 `devCsp`。

- **已验证**：应用外壳与样式正常渲染（`script-src 'self'` / `style-src 'self' 'unsafe-inline'` 未阻断）；`hosts_list` / `audit_list` 等 IPC 调用成功；一次性密码连接 → 真实 SSH PTY → 终端键入 `hello` 后测试服务端收到 6 个 DATA 字节（5 字符 + 回车）；AI 文本流与 `proposalCreated` 经 `Channel<AiEvent>` 正常到达并渲染审批卡片。未观察到 CSP 拦截。
- **未覆盖**：`--release` 安装包与升级路径；打包后 WebView2 的开发者工具控制台逐条告警审查；CSP 下的图片/字体边界场景（当前仅 `data:` 与自身资源）。
- **保留项**：`style-src` 仍允许 `'unsafe-inline'`，因为 xterm 与若干运行时面板会写内联样式；这不引入脚本执行能力，但发布前应记录为已知放宽。

验证：`pnpm build` + `cargo build`（tauri debug 产物）成功；真实桌面按上述步骤手工走查通过。

未完成：release 安装包验收、原生确认框“允许”的人工点击、跨会话历史与模型连通性自检。

### 14.17 模型连通性自检（2026-12-02）

按 §6.1 / §5.5 / §6.6 的 v1.3 修订新增 `settings_test_llm`（第 30 个命令，无入参，返回 `LlmTestResult`）。这是兼容变更：没有新增事件、错误码或已有类型的字段，`export_bindings` 只新增该命令与 `LlmTestResult` 类型。

- **后端**：复用 `ai_send_message` 的配置解析（`llm_request_config`），因此只使用已保存的 provider / baseUrl / model；模型名为空、地址不合法、OpenAI 兼容缺 Key 都在发请求前失败关闭为 `providerNotConfigured`。`ai::provider::probe` 复用同一个流式客户端，发送固定的 system + user 提示，不提供工具，不创建会话、不写对话、不写审计。回复在 sink 中累计，超过 2 KiB 立即停止读取（不会缓冲无界输出），再经 `audit::redact::redact_command` 脱敏并截断到 200 字节（含省略号）。总超时 15 秒，超时映射为 `timeout`；其余失败复用 `ai::provider_error` 的契约映射。
- **前端**：设置页新增「测试连接」按钮，仅在配置未修改时可用（自检使用已保存配置）；进行中禁用重复提交，成功显示往返耗时与回复预览（纯文本 `<pre>`），失败显示错误码与恢复建议。`real.ts` 的 `DELIVERED_COMMANDS` 加入 `settingsTestLlm`；mock 复用同一套模型故障 fixture，返回本地假延迟与假预览，不联网。
- **真机验收**（real 模式，生产 CSP 的 debug 产物 + 本地 Ollama 兼容 mock 服务）：保存 `http://127.0.0.1:11435` + `demo` 后点「测试连接」→「自检成功：往返 318 ms」与预览；把 Base URL 改为不可达的 `127.0.0.1:11499` 并保存后测试 → 「模型服务不可达 / 错误码：providerUnavailable」；改回原地址后再次成功（317 ms）。两次自检前后审计表没有新增记录，设置表仍为改回后的地址。

验证：`cargo test --lib` 174 项（新增 probe 成功、超长回复截断、401 映射三个用例）、`pnpm test` 18 文件 / 118 项（新增测试成功、providerUnavailable、未保存阻止自检三个用例）、`pnpm typecheck`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check` 全部通过；重复运行 `export_bindings` 后 `src/bindings.ts` 哈希不变。

未完成/风险：自检不会验证模型是否真的按提示回复（只看连通与可解码输出），也不覆盖 OpenAI 兼容的远端 TLS 场景；预览仍是模型原文，已脱敏但可能包含与用户问题无关的内容；`replyPreview` 为空时前端显示占位说明，不视为失败。

### 14.18 主机凭据系统钥匙串（2026-12-03）

`hosts_credentials_set` 的 `persist: true` 从失败关闭变为真实持久化。没有新增 command、event、错误码或类型字段；`export_bindings` 无 diff。API Key 与审计主密钥继续使用同一钥匙串服务下的不同账户。

- **存储分层**：`CredentialStore` 同时支持内存与钥匙串。`persist: false`（默认）只写入进程内 `Zeroizing<String>`；`persist: true` 写入系统钥匙串并删除内存副本，`CredentialStatus.persisted` 为 `true`。钥匙串账户名为 `host-credential-v1-{hostId}`，服务名 `com.sshai.app`；hostId 是 UUID，不是秘密。
- **读取边界**：`status` 先看内存再看钥匙串，但只返回布尔值；`copy_secret` 是唯一返回秘密字节的路径，返回值用 `Zeroizing` 包裹，只用于一次连接尝试，绝不进入 IPC、错误、日志或事件。钥匙串读取失败时 `status` 退化为未配置，连接路径返回 `credentialStoreUnavailable`；前端工作区会把该错误当作凭据提示，允许改用「仅本次」。
- **失效联动**：修改 `authKind` 或 `keyPath`、`hosts_credentials_clear`、`hosts_delete` 都会尝试删除钥匙串条目；删除是 best effort，钥匙串后端不可用时内存值仍会清除，但无法保证已落盘的条目同时消失。删除主机后 hostId 不会复用，遗留条目无法再被应用读取。
- **前端**：凭据对话框增加默认未勾选的「保存到系统钥匙串」复选框；它只保存非秘密偏好，秘密仍只存在于 `ref` + 非受控输入。提交后无论成败都清空 DOM 值与 ref。认证失败或钥匙串读取失败时对话框保持打开，用户可直接覆盖旧凭据；不会让用户反复重试同一个错误秘密。主机卡片对已配置凭据提供「清除凭据」，经确认后调用 `hosts_credentials_clear`；卡片只显示 `configured` / `persisted` 布尔值。mock 不保存秘密，只按 `persist` 返回 `configured` / `persisted` 布尔值。
- **错误语义**：`credentialStoreUnavailable` 现在表示真实的钥匙串读写失败，不再表示功能未实现；恢复方式是改用「仅本次」内存凭据，或在系统凭据管理器恢复后重试。

验证：`cargo test --lib` 179 项（含 16 项凭据单测：持久化重启、写入/读取失败、内存覆盖持久值、清除、`Debug` 不含秘密）、`pnpm test` 19 文件 / 121 项（含 mock 持久标志、对话框勾选透传、认证失败后保持凭据提示、提交后清空 DOM）、`pnpm typecheck`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check` 全部通过；`export_bindings` 无 diff。真实桌面验收待人工执行：勾选持久化后连接成功 → 退出并重启应用 → 主机显示「已保存到系统钥匙串」→ 直接连接无需再次输入 → 取消勾选并输入新值 → 重启后不再使用旧持久值 → 删除主机后重启，凭据不再出现。

未完成/风险：钥匙串删除失败不会阻断主机删除或认证方式修改（避免钥匙串故障让主机无法管理），因此极端情况下可能留下应用不再读取的孤立条目；没有“列出/清除全部已保存主机凭据”的维护入口；`hosts_list` 会为每个主机读取一次钥匙串状态，钥匙串服务异常时会退化为未配置。持久化发生在认证成功之前，输错凭据会先写入钥匙串；前端在认证失败后保持对话框以便覆盖，但若用户直接退出应用，错误值会留到下次启动。






