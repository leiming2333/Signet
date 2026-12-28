# AGENTS.md

[English](AGENTS.md) · 本文为英文版译文，如有出入以英文版为准。

本文件写给在 Signet 仓库里工作的编码代理。目标不是描述理想架构，而是规定哪些事不能做、接口从哪里来、做完什么才算完成。

## 1. 开始前

按顺序读：

1. `PRD.zh-CN.md`：产品行为、安全要求、验收标准
2. `contract.zh-CN.md`：Tauri command、事件、错误码、审批和审计语义
3. `src/bindings.ts`：TypeScript 类型和调用入口
4. `README.zh-CN.md`：当前环境、构建命令、已知限制

冲突处理：

1. 安全约束优先于功能便利。
2. `contract.zh-CN.md` 和 Rust 类型优先于前端假设。
3. PRD 与契约冲突时，以契约为准处理 IPC，同时把 PRD 的意图反馈给维护者。
4. 不确定时停下来列问题，不要自行发明 command、事件、字段或错误码。

## 2. 当前状态

这份表必须随代码更新。不要假设表里写“未实现”的东西已经能用。

| 能力 | 现状 |
|---|---|
| IPC 契约与 bindings 生成 | 已接入 tauri-specta；`src/bindings.ts` 是生成文件（46 命令 / 3 事件 / 45 错误码），用 `cargo run --bin export_bindings --features export-bindings` 更新 |
| Tauri 命令面 | 46 个契约命令全部注册并交付；`real.ts` 的 `DELIVERED_COMMANDS` 与 bindings 清单一致。审批、原生确认、AI 工具执行、模型自检、模型发现、多供应商与模型清单、SFTP 上传/浏览/下载、软件更新检查均已接真实实现，不再有失败关闭 stub |
| SSH 连接、密码/私钥认证、known_hosts | P1c 完成：russh 传输层、密码与私钥认证、未知主机挑战、密钥变化硬拒绝；已知主机库为权威存储并 best-effort 镜像到 `~/.ssh/known_hosts`。原型 `ssh_*` 与 `src-tauri/src/legacy/` 已在 P1c 删除 |
| PTY、输入、resize、ack、背压、detach | P1d 完成：`terminal_attach` / `terminal_write` / `terminal_resize` / `terminal_ack` / `terminal_detach` 已接真实 SSH 通道；1 MiB 未确认窗口、累计 ack、30 秒无 ack 关闭并发出 `terminal-closed`（`ackTimeout`）；远端 EOF 为 `remoteEof`，会话关闭 / detach 为 `userDetach`。前端对含换行或超过 4 KiB 的粘贴先二次确认，确认前不写入 PTY；复制只响应用户快捷键和人工选择（Ctrl+Shift+C / Cmd+C / Ctrl+Insert），Ctrl+C 仍是 SIGINT，不启用 OSC 52 |
| 主机 CRUD、凭据 | P1b 完成主机 CRUD 与 SQLite 持久化；凭据默认只放内存，用户显式选择 `persist: true` 时写入系统钥匙串（与 API Key、审计主密钥同服务），`CredentialStatus.persisted` 如实反映。主机卡片对已配置凭据提供「清除凭据」；修改认证方式或私钥路径、清除凭据、删除主机都会尝试删除钥匙串条目；钥匙串读写失败返回 `credentialStoreUnavailable`，不静默降级。卡片对活动会话提供「断开 / 关闭会话」，调用 `session_close` 后连接状态回到 `idle`，主机与凭据保留，不在主机页自动重连。列表支持按名称 / 地址 / 用户名本地过滤，连接状态随 `session-status` 实时更新（HOST-01）。主机页支持「从 SSH 配置导入」（契约 v2.1）：`hosts_import_ssh_config` 只读预览固定路径 `~/.ssh/config`，勾选候选后逐条走既有 `hosts_create`，不读取私钥内容、不收集凭据。前端主机页在 real 模式下已可用 |
| 会话列表、重连 | P2b 完成 `session_reconnect` 与 `session-status`：旧会话与 PTY 先以 `replaced` 退役，指纹变化硬拒绝，成功则生成新 `sessionId`；传输断开由后台任务每秒检查 `Handle::is_closed` 发现并置 `disconnected`。`sessions_list` 返回真实状态 |
| AI 对话、流式、工具调用 | P3 完成：`ai_conversation_get` / `ai_send_message` / `ai_cancel_run` 接真实 LLM（Ollama NDJSON / OpenAI 兼容 SSE），`channels.ai` 已交付；`seq` 连续、`runFinished` 唯一、取消为协作式。工具调用串行，单 run 最多 4 轮模型请求 / 8 次工具调用；每个工具都先生成提议并等待审批，执行走独立 SSH exec channel |
| 审批、原生确认 | P3 完成：`ApprovalService` 状态机、120 秒 TTL、15 分钟范围授权、幂等决策、`claim_audit` 去重、执行前 `recheck_execution`；`rfd 0.18` 系统消息框，同一时间只允许一个；批准审计或执行启动审计失败时失败关闭 |
| 文件传输（SFTP） | P4 + P5 完成：`russh-sftp 4` 在现有 SSH 传输上打开 `sftp` 子系统，支持单文件上传、目录浏览（平铺列表 + 树形视图）与单文件下载。上传用 `Channel<UploadEvent>`，远端已存在且未勾选覆盖时返回 `conflict`，写入用 `CREATE|EXCLUDE`；下载用 `Channel<DownloadEvent>`，先写目标同目录隐藏临时文件，成功后才替换目标，取消/失败不改动目标。目录浏览最多 2000 项、目录优先排序、不返回 `.` / `..`、不占传输槽位也不写审计；树形视图对同一个 `remote_list_dir` 逐层懒加载，每节点独立 `loading`/`error`（分支失败只影响该分支），加载中的重复点击被忽略以免双击把节点展开后立刻折叠。上传与下载共用 `TransferRegistry` 的每会话一个槽位（`transferBusy`）；会话关闭、重连、断线、旧会话替换或主机删除会先取消该会话的传输。本地绝对路径只留在 Rust 侧：上传用 `LocalFiles` + `localToken`，下载用 `LocalSaveTargets` + `saveToken`，均为 10 分钟、单次消费；`upload_start` / `download_start` 都不接受本地路径。写 `fileTransfer` 审计（上传 `writeFile`、下载 `readFile`，best effort，不阻断人工传输）；不产生提议或审批记录 |
| 审计、哈希链、命令加密 | P2a + P3 完成：追加-only 表（触发器）+ HMAC-SHA256 链 + AES-256-GCM 命令密文 + 脱敏 + `audit.head` 锚点；`audit_list` / `audit_get` / `audit_verify` 与 `audit-appended` 已实现；连接、提议、审批、执行写真实记录，提议/批准/执行启动失败关闭，执行结束记录为 best effort。审计页支持按类型、决策（outcome）、主机、会话 ID、起止时间过滤（契约 v1.4 `AuditQuery` 字段），筛选在 mock 与 real 下一致。**锚点不可回退**：`append` 在写之前比对锚点，锚点 seq 高于库内 max（尾部被删）或非空账本却缺少锚点时返回 `AuditError::Truncated` 并停止写入，`reconcile_head` 也不再为「有行无锚点」重建 —— 否则下一次正常追加会把锚点改写成更小的 seq，让截断证据永久消失 |
| 设置、BYOK、Ollama | 设置后端完成（契约 v2.0）：10 个 `settings_*` 命令真实实现。供应商与模型清单落 SQLite `llm_providers` / `llm_provider_models`（schema v4），API Key 按供应商写入系统钥匙串、只回读 `apiKeyConfigured`；密钥与保存时的 `baseUrl` 绑定，改协议或地址即失效。默认选择由 `settings_update_llm` 单独维护；`settings_test_llm` 的显式候选只做模型名格式校验（v2.2，用于导入前验证），运行仍只能使用已保存清单中的模型；`settings_list_models` 的发现结果必须显式保存后才能运行。旧 v3 单组设置一次性迁移为一个供应商 + 单模型清单，旧钥匙串账户 `llm-api-key-v1` 由迁移出的供应商继续使用。前端设置页在 real 模式可显示只读的 `policyVersion` / `auditKeyStatus`，并说明审计密钥不可用时 AI 工具被阻止、手工终端仍可用。LLM 调用已由 P3 接入 |
| 软件更新检查（v2.3） | `app_check_update` 查询固定 GitHub 仓库 `leiming2333/Signet` 的最新正式发布并比较版本号，只返回元数据（`AppUpdateInfo`），不下载、不安装、不写设置或审计；`app_open_release_page` 用系统浏览器打开固定发布页，不接受 URL 参数。仓库、API 地址与发布页地址都是 Rust 常量；请求不带凭据、不跟随重定向、10 秒超时、响应体上限 512 KiB；草稿/预发布返回 `noRelease`；失败返回 `unavailable` / `timeout`，不伪造「已是最新」。设置页新增「软件更新」面板：检查更新、展示当前/最新版本与纯文本发布说明、打开发布页；mock 故障开关 `update: "none" | "available" | "unavailable"` |
| 窗口外观 | 窗口无原生装饰（`tauri.conf.json` 的 `decorations: false`），由 `src/components/layout/TitleBar.tsx` 自绘标题栏：`data-tauri-drag-region` 负责拖拽与双击最大化，右侧是最小化、最大化/还原、关闭。非 Tauri 环境（浏览器 dev）不渲染该栏，由系统提供窗口框 |
| CSP / capability | 生产 CSP 与 `devCsp` 分离（`default-src 'self'`、`script-src 'self'`、`connect-src ipc: http://ipc.localhost`、`object-src 'none'`）。**capability 已收窄到最小集合**：只给 `core:event:allow-listen` / `allow-unlisten`，加上无边框标题栏必需的 5 个窗口命令权限（`core:window:allow-start-dragging` / `allow-minimize` / `allow-toggle-maximize` / `allow-close` / `allow-is-maximized`），不再使用 `core:default`（它会带 `allow-emit` / `allow-emit-to` 与 `allow-internal-toggle-devtools`）。契约清单测试用精确集合钉住；真实桌面窗口已通过 WebView2 CDP 复核 `listen` / `unlisten` 与 `session-status` 投递 |
| 前端 runtime | `src/lib/runtime/` 从生成 bindings 派生命令与事件接口；主应用默认 mock；real 按能力开放：`DELIVERED_COMMANDS` 覆盖全部 46 个命令（含 `approvalDecide`、六个供应商命令、`settingsTestLlm`、`settingsListModels`、`hostsPickKeyFile`、三个上传命令与 `remoteListDir` / `transferPickSavePath` / `downloadStart` / `downloadCancel`、`appCheckUpdate` / `appOpenReleasePage`），`channels.ai` / `channels.upload` / `channels.download` 与 `terminalClosed` / `auditAppended` / `sessionStatus` 已交付；`REAL_CONTRACT_READY` 为 `true`，门禁保留用于未来新增命令 |
| 前端状态管理 | Zustand 已有 runtime / hosts / workspaces store 和模拟确认；工作区按标签持有 `host` / `status` / `sessionId`，连接与对话状态仍留在各自 `WorkspacePanel`；审计页用页面局部状态 + runtime；文件传输出入用工作区局部 hook（`useTransfer`），终端、AI、审批、设置领域 store 未实现 |
| 连接后工作区 | 已并入主应用导航（主机页点「连接」→ 凭据输入 → 指纹确认 → 工作区）。real 模式可完成凭据输入（默认仅本次，可保存到系统钥匙串）、未知主机挑战、真实 SSH 会话、真实 PTY、AI 文本对话、工具提议、逐项审批、原生确认、执行与审计；文件传输抽屉提供「浏览与下载」和「上传」两个标签，浏览可在「列表 / 树」两种视图间切换，目录树按需展开、分支错误隔离，显示目录、下载进度与取消，加载 / 空 / 错误 / 断线四态齐全，浏览不因传输进行中而禁用。终端字节直通 xterm，输入只走人工通道，远端 EOF / ack 超时后面板显示「终端已关闭」并禁用输入；传输断开时进入断线态并提供「手动重连」，重连不弹信任框且密钥变化会硬拒绝，同时清除旧提议和范围授权。AI 面板标题栏的模型选择器只列出「已保存的供应商 × 已保存模型」，按供应商分组；选择只改**本会话**（`ai_send_message.providerId` + `model`，不写设置），「设为默认」才走 `settings_update_llm`；面板显示「缺 API Key」；流式运行中禁用。模型清单只在设置页管理，对话面板不提供自由文本或列表刷新。工作区支持多标签：一台主机一个标签（上限 8 个），重复连接同一主机只聚焦已有标签；标签面板保持挂载，切换标签或页面不丢终端缓冲、AI 流与待决提议，关闭标签调用 `session_close`，最后一个关闭回主机页。mock 可跑通终端 + AI 对话 + 审批卡片 + 只读审计 + 目录浏览 + 上传/下载 |
| 测试框架 | 已接入 Vitest + Testing Library；`pnpm test` 运行 runtime / mock / 审批 / 主机页 / 工作区凭据恢复与对话模型切换 / 文件传输浏览与下载 / 多标签保活与关闭 / 契约清单测试 |
| 产品改名与数据迁移 | 产品由 `SSHAI` 更名为 **Signet**，identifier 由 `com.sshai.app` 改为 `com.signet.app`，crate 名 `signet` / `signet_lib`，数据库 `signet.db`。`src-tauri/src/migration.rs` 在 `AppState::open` 打开数据库**之前**执行一次性迁移：复制旧目录的 `sshai.db` 与 `audit.head`、把旧钥匙串服务名下的条目（审计主密钥 / LLM API Key / 主机凭据）复制到新服务名。只复制不删除、已存在则跳过、数据库迁移失败中止启动、钥匙串迁移失败只记录并让审计失败关闭。**冻结不得改**：HKDF info、哈希链域分隔符、锚点 HMAC 域分隔符，以及 `POLICY_VERSION` 的 `sshai` 前缀 —— 它们参与存量审计哈希，改了就全部无法校验。`POLICY_VERSION` 的版本号本身随规则表 bump（当前 `sshai-policy-p2b-2`，见契约 §14.29），这是它作为「规则时代标签」的用途，不是格式常量 |
| Rust 测试 | `cargo test --lib` 可运行（`build.rs` 为测试目标补 Common Controls 清单，修复 0xc0000139） |
| CSP | 生产 CSP 与 `devCsp` 分离（`default-src 'self'`、`script-src 'self'`、`connect-src ipc: http://ipc.localhost`、`object-src 'none'` 等）；capability 见「CSP / capability」行，已收窄到最小集合。`pnpm tauri build --debug --no-bundle` 的内嵌产物已手工验证脚本、样式、IPC、终端通道与 AI 通道均正常；release 安装包仍未验证 |

`src/bindings.ts` 是唯一 IPC 协议入口；旧 `src/lib/api.ts` 与未挂载的 `AppPrototype.tsx` / `ConnectPanel.tsx` / `components/TerminalView.tsx` 已删除。新功能只通过 `src/lib/runtime/` 和生成 bindings 访问后端。

Runtime 基础模块的独立开发入口是 `/runtime.html`（`pnpm dev:runtime`）。主应用 `App.tsx` 现在使用同一 runtime 选择，默认页面是主机元数据页；它仍不是完整产品验收入口。

`src/lib/runtime/real.ts` 采用**按能力开放**，不是单一总开关：`DELIVERED_COMMANDS` 现在覆盖全部 46 个契约命令（含 `approvalDecide`、六个供应商命令、`settingsTestLlm`、`settingsListModels`、`hostsPickKeyFile`、`transferPickLocalFile` / `uploadStart` / `uploadCancel` 与 `remoteListDir` / `transferPickSavePath` / `downloadStart` / `downloadCancel`、`appCheckUpdate` / `appOpenReleasePage`），`DELIVERED_EVENTS` 放行 `terminalClosed` / `auditAppended` / `sessionStatus`，`channels.ai` / `channels.upload` / `channels.download` 已交付。门禁保留：未来新增 command 必须先在后端实现并加入清单，否则仍返回 `unavailable`。`REAL_CONTRACT_READY` 已改为 `true`，但不得用环境变量绕过清单。

AI 在 real 模式做**文本对话 + 工具调用**：`ai_send_message` 按 `providerId` + `model` 一对解析供应商与模型（省略则用保存的默认选择），每次都从 SQLite 与钥匙串重新读取地址和密钥，不缓存；模型回复按 30 ms / 2 KiB 合并、脱敏后经 `channels.ai` 发送，`seq` 连续且 `runFinished` 只出现一次。系统提示由 Rust 固定生成，明确告诉模型「工具只是提议，必须经用户批准；不能绕过审批；除非工具返回真实输出，不能声称已执行」。工具调用串行，每个调用先生成提议并等待审批；执行只发生在 Rust 的独立 SSH exec channel。`ai_cancel_run` 是协作式取消，待决提议由 run loop 统一取消并发 `approvalResolved`；被取消的 run 不写入 assistant 消息。`session_close` / `session_reconnect` / `hosts_delete` / 传输断开都会清除对话、待决提议和范围授权。

设置页在 real 模式已可用（契约 v2.0）：最多 20 个供应商，每个供应商的真实字段（`label` / `kind` / `baseUrl`）与模型清单落 SQLite（schema v4，`llm_providers` / `llm_provider_models`），API Key 只进该供应商的系统钥匙串账户、只回读 `apiKeyConfigured`。密钥与保存时的 `baseUrl` 绑定：修改协议或地址会清除绑定，界面显示「未配置」，必须重新提交。`baseUrl` 仅接受 http/https，非本机地址必须 HTTPS，且拒绝 URL 内嵌凭据与密钥类查询参数（契约 §6.6）。API Key 输入必须保持非受控 + ref，提交后无论成败清空 DOM 值。不要给模型名编造默认值：缺省即空，由用户填写；模型发现结果必须显式保存后才能发送；自检可以对尚未保存的候选名发起（v2.2）。删除供应商会同时删除其模型清单与钥匙串条目，钥匙串不可用时删除失败（失败关闭）。「测试连接」（`settings_test_llm`）只使用已保存的供应商；候选模型可以是尚未保存的模型名（v2.2），供应商表单有未保存修改时必须禁用；后端只发一次固定提示的最小请求，不写对话或审计，预览已脱敏并截断到 200 字节，总超时 15 秒。模型清单（v2.2）不提供自由输入的草稿列表：从提供方获取模型后，导入前会逐个用 `settings_test_llm` 自检，仅导入通过的模型；移除默认模型会被拒绝。

设置页「软件更新」面板（契约 v2.3）只做检查与打开发布页：`app_check_update` 从固定 GitHub 仓库读取最新正式发布，展示当前版本、最新版本、纯文本发布说明，失败显示错误而不是「已是最新」；`app_open_release_page` 在系统浏览器打开固定发布页。不下载安装包、不自动安装；mock 用 `update` 故障开关覆盖已是最新、有新版本、不可用三种状态。

主机页只管理 `HostSummary` / `HostInput` 元数据，不收集密码、口令或私钥内容。real 模式下主机 CRUD 已真实落盘到 `app_data_dir/signet.db`；mock 模式仍只存内存。`HostSummary.connection` 由活动会话派生（有会话即 `connected` 并带 `sessionId`），成功连接后写回 `lastConnectedAt`。凭据输入与主机指纹挑战只在连接工作区发生：密码 / 私钥口令用非受控输入提交，默认仅本次，用户显式勾选后才写系统钥匙串；输入不进入 store。旧 `AppPrototype.tsx`、`ConnectPanel.tsx`、`components/TerminalView.tsx` 和 `src/lib/api.ts` 已删除，不要再恢复这些路径。

范围授权复用语义已定稿（契约 v1.1 §9.3）：范围命中不弹原生确认框，但后端必须完成全量复算（能力集合、目标类别、风险上限、会话代际、15 分钟 TTL）。Rust 侧已实现并通过单元测试；mock 仍不复用范围，因此“范围命中”场景只能在 Rust 侧验收，前端不得据此声称通过。

审批卡片只接收 `CommandProposal` / `HostSummary` 和 runtime client。它只显示后端返回的 `RiskAssessment` 与 `allowedDecisions`，提交枚举决策；本地结果仅用于展示，不缓存为执行授权。real 模式通过 `approval_decide` 触发 Rust 原生确认；运行时验证入口 `/runtime.html` 仍只演示 mock 审批卡片和“模拟系统确认”，不能代表真实确认路径。

剩余风险：真实桌面全流程已验证到「提议 → 原生确认框 → 拒绝 → 审计」；原生确认框的“允许”按钮在任何合成输入下都会被 rfd 当作取消，需人工在真实桌面点一次。「允许 → 真实 SSH 执行 → 执行审计」已由进程内真实 russh 传输覆盖（真实握手、密码认证、exec 通道、stdout/stderr/退出码、审计两端）。生产 CSP 已用 WebView2 DevTools 协议在 release 内嵌产物上验证：内联脚本不执行、外部 fetch 被 connect-src 拒绝、三个入口均可加载，`runtime.html` 在发布构建显示禁用页；MSI 安装后的桌面窗口、开发者工具控制台逐条告警与钥匙串真机流程仍未验收。NSIS 打包仍因下载 `nsis-3.13.zip` 超时失败，当前发布产物只有 MSI。设置页「测试连接」已在 real 模式验收成功与 providerUnavailable 两条路径（自检不写审计）；多供应商与模型清单是 v2.0 新增，尚未在真实桌面做完整人工验收（真实钥匙串 + 真实 OpenAI 兼容端点、发现导入、逐模型自检、删除供应商）。执行结束审计是 best effort，崩溃可能留下 `started` 而无结束记录；原生保存框、真实 SSH 主机上的下载与断线取消仍需人工验收；Windows 覆盖已有目标存在契约允许的短暂非原子窗口。跨会话历史、远端删除/断点续传/目录递归下载和只读自动放行仍未实现。

## 3. 角色边界

### 前端代理

负责：

- React 组件、页面视图、Zustand 状态
- 终端渲染、输入、resize、复制粘贴、背压
- AI 对话展示、工具调用卡片、审批交互
- 主机列表和表单
- 加载、空、错误、断线四态
- mock adapter 和前端测试

不负责：

- SSH、命令执行、策略、凭据存储、审计写入、LLM 调用
- 任何“前端预览执行”
- 修改 Rust 命令或生成 bindings

### 后端代理

负责：

- russh 连接池、PTY、命令执行、Agent 工具循环
- 策略引擎、审批拦截、原生确认
- 审计存储、哈希链、命令加密、脱敏
- 钥匙串、Tauri command、事件、tauri-specta
- Rust 单元测试和集成测试

不负责：

- React 组件和前端状态
- 在 webview 里做最终安全判断

## 4. 安全红线

违反以下任一条，功能算未完成。

1. 不把终端原始输出、AI 流式内容、密码、口令、私钥、API Key 写入 localStorage、sessionStorage、IndexedDB、Cookie、URL、窗口标题、日志或控制台。
2. 密码、口令、API Key 输入使用非受控组件或 ref，不进入 React state 和 Zustand。提交、取消、卸载时清空。
3. 私钥内容永远不进入 webview。前端只传路径；口令只作为一次性 `CredentialInput` 传给 Rust。
4. 组件、store、测试里不允许出现裸 `invoke("...")`。只能通过 `src/bindings.ts` 和 `src/lib/runtime/real.ts`。
5. 不实现任何前端命令执行，即使叫“预览”“试运行”“只读执行”也不行。
6. 不缓存“已批准”状态用于自动执行。每次执行由后端重新校验。
7. 审批 UI 只渲染后端返回的 `allowedDecisions`。前端不自行添加或隐藏安全相关按钮之外的决策。
8. 高危和严重命令不提供“本对话同类”按钮。原生确认只由 Rust 发起。
9. 不提供“全部自动批准”“关闭审批”“信任所有命令”之类设置。
10. 不把 AI 文本、工具结果或终端输出塞进 `innerHTML` 或 `dangerouslySetInnerHTML`。不自动打开链接、加载图片或 iframe。
11. 不把终端标题、OSC 52 剪贴板请求或超链接点击当作可信 UI 动作。粘贴多行内容要确认。
12. 不手改 `src/bindings.ts` 的生成部分。契约变更先改 Rust 和 `contract.zh-CN.md`。
13. 不新增 command、event、错误码或字段而不更新契约。缺接口时先列需求。
14. 不削弱 CSP、Tauri capability 或 release 构建的 devtools 限制。
15. 不默认开启遥测、崩溃上报或把上下文发到第三方。远程模型的使用必须在设置页说明。
16. Mock 不得执行真实命令、保存真实秘密或写持久化 storage。

## 5. 契约变更流程

1. 在 `contract.zh-CN.md` 写清新增或修改的 command、入参、返回、错误、事件和阶段。
2. Rust 侧定义类型和命令，加参数校验、权限检查和测试。
3. 用 tauri-specta 导出 `src/bindings.ts`；确认 diff 只包含预期变化。
4. 更新 mock adapter 和契约清单测试。
5. 前端消费新 bindings。禁止在前端先写死 command 名字等后端。
6. 破坏性变更提升契约版本，更新 PRD、AGENTS 状态表和迁移说明。
7. 如果当前任务只需要前端，而契约缺接口：提交一份“需要的接口”清单，不要用假数据绕过安全路径。

生成 bindings 后，文件头保留“自动生成，不要手改”。如果生成器和 Channel 支持不兼容，手写的薄封装只能放在 `src/lib/runtime/`，并在契约测试里覆盖，不要混进生成文件。

## 6. 前端结构约定

### 6.1 分层

```text
src/
  bindings.ts              生成的 IPC 类型和调用（唯一协议入口）
  lib/
    runtime/
      types.ts               BackendClient 接口，命令 + 事件订阅
      real.ts                调用 bindings 的 Tauri 实现
      mock.ts                内存 mock 实现
      index.ts               按环境选择 real 或 mock
    errors.ts                错误码到用户文案的映射
    redaction.ts             仅用于展示层兜底，不替代后端脱敏
  stores/                    Zustand store，按领域拆分
  components/                可复用展示组件，不直接调用 runtime
  pages/                     页面级组件，组合 store 和展示组件
  App.tsx                    路由和全局布局
```

规则：

- 组件只读 store 和 props，不直接 `invoke`，也不直接 `listen`。
- 事件订阅集中在 store 初始化或 `lib/runtime`，组件不各自注册全局事件。
- 终端是例外：xterm 实例可以持有 terminal channel，但通道创建和 ack 通过 runtime。
- mock 和 real 实现同一个 `BackendClient` 接口。接口变化时两边一起改，类型检查必须失败在编译期而不是运行期。

### 6.2 状态管理

- 用 Zustand，不用 Redux，也不把服务端数据复制成第二份全局状态。
- 每个领域一个 store：`hosts`、`sessions`、`terminal`、`chat`、`approvals`、`audit`、`settings`。
- 终端字节流不进 Zustand。xterm 自己维护缓冲，store 只存 attachment 元数据和连接状态。
- AI 流式文本按帧合并后写入 store，避免每个 delta 触发一次全局渲染。
- 秘密永不进入 store。凭据只以 `configured`、`persisted` 布尔值出现。
- 审批状态以后端事件为准。store 里的 `pending` 只是展示副本，不构成执行授权。

### 6.3 组件交付顺序

一次只交付一个页面或模块。先给结构，再给代码。

每次交付前先说明：

1. 页面或模块名，以及它属于哪个阶段。
2. 组件树，标出容器组件和展示组件。
3. 依赖的 command、event、store 字段和类型。
4. 加载、空、错误、断线四态怎么表现。
5. 本次不做什么，避免范围蔓延。

推荐顺序：

1. 应用外壳、导航、runtime 选择、错误提示
2. 主机列表和主机表单
3. 凭据输入和连接流程
4. 终端视图和背压
5. AI 对话和工具调用
6. 审批卡片和原生确认结果展示
7. 审计列表、详情、校验
8. 设置页
9. 断线重连和全局状态打磨

### 6.4 组件规则

- 展示组件不调用 runtime，不读全局 store，只接收 props 和回调。
- 容器组件负责取数、订阅和错误映射。
- 审批按钮只根据 `risk.allowedDecisions` 渲染。不要写 `if (risk.level !== "critical")` 之类的本地推断。
- 命令和结果预览用 `<pre>` 或等宽文本渲染，保留换行，不解析 HTML。
- 密码、口令、API Key 输入用非受控组件；提交后清空 DOM 值和 ref。
- 对话框使用原生 `<dialog>` 或可访问性合格的自建组件，带焦点陷阱和 Esc 行为。
- 所有异步操作有进行中状态，防止重复提交。
- 不在渲染函数里创建 channel 或订阅事件。

## 7. 测试门槛

新功能没有对应测试，不算完成。

### 7.1 前端必须覆盖

- 高危提议：不渲染范围授权按钮；直接调用 scope 得到 `decisionNotAllowed`。
- 拒绝路径：拒绝后不出现执行中状态，审计视图出现提议和审批记录。
- 原生确认：allowOnce 在确认前不显示“执行中”；取消后显示已拒绝。
- 断线重连：断线横幅出现、输入禁用、重连后新 session、旧审批和待决提议失效。
- Mock 全流程：新增主机、连接、未知主机确认、终端输入、AI 提议、审批、审计。
- 秘密处理：凭据输入提交后 DOM 值清空；storage 和 console 断言没有秘密。
- 终端背压：ack 累计、1 MiB 窗口、超时关闭。
- AI 事件顺序：重复 seq 忽略、乱序忽略、`runFinished` 只处理一次。
- 契约清单：bindings 里每个 command 在 mock 中有 handler；`src` 下没有裸 `invoke`。

### 7.2 后端必须覆盖

- 策略：高危和未知命令的 `allowedDecisions` 不含 scope；拒绝路径不执行。
- 审批：过期、重复决策、不同决策、命令哈希变化、原生确认取消。
- 范围授权：键派生、TTL、重连清除、高危不命中。
- 终端：背压窗口、ack 超时、通道断开、PTY 替换。
- 审计：哈希链、密文、篡改检测、密钥不可用。
- 脱敏：密钥、token、控制字符、超长结果。
- 主机密钥：未知主机挑战、变化硬拒绝。

### 7.3 手工验收

每个阶段结束至少手工走一遍 `PRD.zh-CN.md` §11.2 的对应条目。Mock 全流程必须在真实后端未启动时也能跑通。

## 8. 常用命令

以 `README.zh-CN.md` 和 `package.json` 为准。当前仓库：

```bash
pnpm install
pnpm dev            # Vite 前端
pnpm dev:runtime    # 独立 runtime / mock 验证入口，仅开发构建
pnpm dev:workspace  # 连接后工作区（终端 + AI + 审批）独立入口
pnpm typecheck      # 前端严格类型检查
pnpm test           # runtime / mock / 模拟确认测试
pnpm test:watch     # 交互式测试
pnpm tauri dev      # 桌面应用
pnpm build          # 前端类型检查与构建
pnpm tauri build    # 桌面打包
```

Rust 侧在 `src-tauri/`：

```bash
cargo check
cargo test
cargo clippy -- -D warnings
cargo fmt --check
```

新增脚本时同步更新本节和 README。不要假设 CI 已经存在。

## 9. 完成定义

一个任务算完成，需要同时满足：

1. 行为符合 `PRD.zh-CN.md` 和 `contract.zh-CN.md`，没有新增未记录的协议面。
2. 安全红线全部满足，审批、秘密、终端输出、AI 文本四类检查有测试或明确的手工验证记录。
3. 加载、空、错误、断线四态有实现，不只是 happy path。
4. 类型检查通过：`pnpm exec tsc --noEmit`，Rust 侧 `cargo check`。
5. 相关测试通过，新增测试覆盖本次行为。
6. 没有把秘密、终端原文或 AI 原文写进 storage、日志、URL 或控制台。
7. 没有修改与任务无关的文件；没有顺手重构。
8. 更新了受影响的文档：契约、状态表、README、迁移说明。
9. 交付说明写清：改了什么、没做什么、怎么验证、剩余风险。

## 10. 交付说明模板

```text
模块：
阶段：
组件结构：
依赖的 command / event / store：
本次实现：
本次未实现：
验证方式：
剩余风险：
```

不要用“已完成”“没问题”代替上面的内容。

## 11. 常见错误

- 先写 UI 再补接口，导致前端出现不存在的 command。
- 把 `approval_decide` 写成 `approve: boolean`。
- 在组件里缓存 `approved` 后直接执行，绕过后端复算。
- 用子串黑名单判断危险命令。
- 把终端输出拼进错误消息或日志。
- 把 API Key 存在 Zustand 里方便“重试”。
- Mock 里直接 `setTimeout` 模拟批准，跳过原生确认。
- 断线后复用旧 `sessionId` 和旧授权范围。
- 为了“体验流畅”加自动重连和自动重试执行。
- 把生成文件 `src/bindings.ts` 当手写文件改。
- 用 `tauri::async_runtime::spawn_blocking(|| rfd::FileDialog::new().pick_file())` 弹原生文件选择框。Windows 上这会踩两个坑：rfd 每次都 `CoInitializeEx`/`CoUninitialize`，而阻塞池复用线程会让 COM 单元失衡；不传 parent 时对话框无主窗口，可能开在应用窗口**后面**。正确做法见 `commands.rs::pick_file_owned`：每次弹框起**专用线程**、`set_parent` 绑定主窗口、并按耗时把「对话框没打开」与「用户取消」区分开——`pick_file()` 把两者都折叠成 `None`，不区分就会一直静默失败。
