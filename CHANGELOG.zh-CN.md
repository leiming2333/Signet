# 更新日志

[English](CHANGELOG.md) · 本文为英文版译文，如有出入以英文版为准。

本文件记录 Signet 的显著变更。格式参考 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循 [语义化版本](https://semver.org/lang/zh-CN/)。

> `0.1.x` 是改名前的 **SSHAI**（identifier 为 `com.sshai.app`）；`0.2.0` 起为 **Signet**。

## [Unreleased]

### 变更

- **文档默认语言改为英语**：`README.md`、`PRD.md`、`contract.md`、`AGENTS.md`、`CHANGELOG.md`、`CONTRIBUTING.md`、`SECURITY.md`、`CODE_OF_CONDUCT.md`、`docs/security-model.md` 与 `.github/PULL_REQUEST_TEMPLATE.md` 改以英文书写，中文译文移到对应的 `*.zh-CN.md`，并在每份译文顶部链接回英文原版。GitHub issue 模板与 `config.yml` 也改为英文，中文表单保留为 `.github/ISSUE_TEMPLATE/*.zh-CN.yml`。契约 §14.32（无边框窗口与自绘标题栏）与 §14.33（软件更新检查）已补入英文版，并补齐 v2.1 SSH 配置导入与 v2.2 模型自检的记录，默认契约不再缺少只存在于中文版的内容。

## [0.4.0] - 2026-12-22

### 新增

- **从 SSH 配置导入（契约 v2.1）**：主机页新增「从 SSH 配置导入」，只读预览 `~/.ssh/config` 中的候选主机（别名、地址、端口、用户名与私钥路径）。`hosts_import_ssh_config` 只读固定路径，`Include` 仅限 `~/.ssh` 子树（深度 ≤ 4、文件数 ≤ 16），不读取私钥内容、不写数据库、不建立连接；文件不存在返回 `found: false`。勾选候选后逐条调用既有 `hosts_create` 写入，标签冲突、字段校验与凭据规则不变；已存在的主机与缺用户名的候选不可导入，单项失败不阻断其余导入。
- **无边框窗口与自绘标题栏**：窗口去掉系统原生装饰，由 `TitleBar` 自绘标题栏（拖拽、双击最大化、最小化 / 最大化还原 / 关闭）；非 Tauri 环境不渲染该栏。capability 随之收窄到最小集合（事件监听 + 5 个窗口命令）。
- **软件更新检查（契约 v2.3）**：设置页新增「软件更新」面板，通过 `app_check_update` 读取 GitHub 上 `leiming2333/Signet` 的最新正式发布，显示当前版本、最新版本与发布说明，并提供「打开发布页」（`app_open_release_page`）由用户在系统浏览器中手动下载安装。本次只做检查与打开固定页面：仓库、API 地址与发布页地址都是 Rust 常量，请求不带凭据、不跟随重定向、10 秒超时、响应体上限 512 KiB；草稿/预发布返回 `noRelease`，检查失败返回 `unavailable` / `timeout`，不会伪造「已是最新」。不下载、不安装、不写设置或审计。命令数 44 → 46。
- **多标签工作区**：一台主机一个标签，上限 8 个；重复连接同一主机只聚焦已有标签。标签面板保持挂载，切换标签或切到审计 / 设置再回来，终端缓冲、AI 流与待决提议都不丢。关闭标签只关闭对应会话，最后一个标签关闭后回到主机页。标签状态（连接中 / 等待确认 / 已连接 / 已断线 / 失败）各自独立显示。
- 新增 `workspaces` store 与 `WorkspaceView` / `WorkspaceTabs` 容器；`WorkspacePanel` 增加 `active` 与 `onStatusChange`，不改变连接、审批或审计逻辑。
- 关闭标签时若连接仍在途中，`useConnectionFlow` 会回收迟到的会话或拒绝待确认的指纹挑战，避免孤儿会话。

### 变更

- **模型添加改为「先自检、通过才入库」（契约 v2.2）**：设置页不再提供手动输入模型名，也没有草稿清单和「保存模型清单」按钮。模型只能来自 `settings_list_models` 的发现结果，可多选或全部导入；导入前逐个用 `settings_test_llm` 自检，只有通过的才写入清单并立即生效，失败项在页面上列出原因；导入可中途停止，已通过自检的仍会保存。移除模型同样立即生效，当前默认模型仍不能移除。
- `settings_test_llm` 的显式候选不再要求已在已保存清单中，只做模型名格式校验（1–128 字符、无控制字符），因此发现结果可以在导入前验证；`ai_send_message` 不变，运行仍然只接受已保存清单中的模型。发现不可用（`source: "unavailable"`）时页面说明当前无法添加模型，不再声称「没有模型」。

### 文档

- PRD 将“多标签页”从非目标移入范围，新增 TERM-11 ~ TERM-14 与手工验收项；README / AGENTS 同步多标签行为与 store 结构。

## [0.3.2] - 2026-12-07

### 修复

- **macOS 打包**：`export_bindings` 是开发工具，不应装进应用。它在 `src/bin` 下被 Tauri 当作第二个应用二进制，macOS 打包时因该文件未构建而失败。现在通过 `required-features = ["export-bindings"]` 排除在默认构建之外；生成 bindings 改用 `cargo run --bin export_bindings --features export-bindings`。

## [0.3.1] - 2026-12-07

### 修复

- **Linux / macOS 发布构建**：`build.rs` 的 Windows Common Controls 链接参数现在只在 Windows 目标生效。此前它被无条件传给 `cc` / `clang`，Linux 与 macOS 链接器把它当作文件路径，发布构建在链接阶段失败。

## [0.3.0] - 2026-12-07

### 新增

- **多供应商与模型清单（契约 v2.0，破坏性变更）**：设置页最多可保存 20 个模型供应商，每个供应商有自己的名称、协议、Base URL、API Key 与模型清单；另有一个默认「供应商 + 模型」选择。模型清单可手动增删，也可从提供方查询后逐个或全部导入，只有清单中的模型能被发送或自检。
- 新增 6 个命令：`settings_create_provider` / `settings_update_provider` / `settings_delete_provider` / `settings_set_provider_api_key` / `settings_clear_provider_api_key` / `settings_update_provider_models`；移除 `settings_set_api_key` / `settings_clear_api_key`。`AppSettings.llm` 改为 `LlmSettings`（`providers` / `defaultProviderId` / `defaultModel`），`ai_send_message`、`settings_test_llm`、`settings_list_models` 增加 `providerId`。命令总数 39 → 43。
- 数据库 schema v4 新增 `llm_providers` 与 `llm_provider_models`；v3 的单组设置一次性迁移为一个供应商 + 单模型清单，旧钥匙串账户 `llm-api-key-v1` 由迁移出的供应商继续使用。schema 升级与数据搬移在同一事务内，失败会保留 v3 版本号与旧行以便重试；v4 库只有在某个供应商仍引用该账户时才复制旧密钥，删除迁移出的供应商后，下次启动不会把密钥重新复制回来。
- 每个供应商的 API Key 使用独立钥匙串账户，并与保存时的 `baseUrl` 绑定；改协议或地址后显示「未配置」，需重新提交。删除供应商会同时删除模型清单与钥匙串条目。
- 设置页新增供应商模板（Ollama / OpenAI / DeepSeek / OpenRouter / 自定义）、模型清单编辑、发现结果导入、逐模型自检与默认模型选择；工作区模型选择器改为按供应商分组的「已保存模型」列表，选择只作用于本会话，「设为默认」才写回设置。
- 新增 `src/lib/settings/provider-templates.ts` 取代 `model-presets.ts`；mock 同步实现供应商、模型清单、端点绑定与发现规则。

### 修复

- **API Key 与端点绑定（v1.9）**：修改 `baseUrl` 后不再把已保存的 Key 发给新主机。保存 Key 时记录当时的端点，`baseUrl` 变化即清除绑定，`apiKeyConfigured` 由「钥匙串有 Key」且「端点匹配」共同派生，用户必须重新提交。
- **capability 收窄到最小集合**：`core:default` 带有 `core:event:allow-emit` / `allow-emit-to` 与 `core:webview:allow-internal-toggle-devtools`，现改为只保留 `core:event:allow-listen` / `allow-unlisten`，并由契约测试钉住。
- **AI 事件顺序守卫接进 real 通道**：去重、丢弃乱序与 `runFinished` 唯一此前只在 mock 生效，real 通道是裸通道；重复帧会重复追加文本、第二个 `runFinished` 会关掉进行中的 run。
- **事件监听按当前会话过滤**：`session-status` / `terminal-closed` 不比对 `sessionId`，其他会话断线会清空当前工作区。
- **离开工作区不再遗留会话与运行**：卸载时取消进行中的 run 并释放通道；连接页「返回主机」改走与已连接视图相同的退出路径，不再跳过 `session_close`。
- **策略漏判命令替换**：双引号内的 `$(...)` / 反引号、`>(cmd)` / `< <(cmd)` 进程替换此前被当作普通文本，导致 `echo "$(rm -rf /home/user)"` 被评为低危并开放「本对话同类」授权。现在这类语法一律 fail-closed 到 high，且不提供范围授权。
- **重定向目标不参与风险与范围键**：`echo ok > ~/.ssh/authorized_keys`、`cp evil ~/.bashrc` 此前是「中危 + 可授权」，且 scope 键只由命令名派生，可在 `/tmp` 上批一次后复用于写入登录凭据。现在持久化路径（`~/.ssh`、shell 启动文件、crontab spool、systemd/autostart、`/root`、`~/.config`、`~/.local/bin`）一律 high 且不可授权，`targetFamily` 改由写目标派生。
- **`2>&1` 被误判为写文件**：`ls -l 2>&1` 此前会带上 `WriteFile` 并升到中危；现在 fd 复制与关闭不计为写入。
- **审计锚点可被下一次追加倒退**：`append` 无条件覆盖 `audit.head`，尾部被删后只要再写一条正常记录，锚点就被改写成更小的 `seq`，`verify` 恢复 `valid: true`，截断证据永久消失。现在 `append` 在写入前比对锚点，锚点超前或非空账本缺锚点时返回 `AuditError::Truncated` 并停止写入；`reconcile_head` 不再为「有行无锚点」重建。
- **启动日志静默失效**：`LOCALAPPDATA` 为空时 `startup_log_path` 返回 `None`，启动日志与 panic hook 随之失效（正是该代码要覆盖的场景），并使对应测试在缺少该变量的环境里 panic。现在回退到 `%USERPROFILE%\AppData\Local`，macOS / Linux 同样忽略空值。

### 其他

- `tsconfig.node.json` 通过 `references` 接入构建，`vite.config.ts` 首次参与类型检查（产物写入 `node_modules/.tmp`，不污染源码树）
- 契约中审计分页上限的两处矛盾统一为 1–200，mock 从 100 改为 200
- 设置页 API Key 输入 `maxLength` 从 8192 改为 4096，与后端上限一致

### 待完成

- 真实桌面「允许 → 真实 SSH 执行 → 执行审计」的人工点击验收（拒绝路径已跑通）
- 钥匙串持久化的真机流程：保存 → 重启 → 直接连接 → 覆盖 → 清除
- MSI 安装 / 卸载与升级路径验收；NSIS 打包（当前下载 `nsis-3.13.zip` 超时）
- 跨会话对话历史、远端删除、断点续传、目录递归下载、只读工具自动放行
- P1e：`read_file` / `list_dir` 工具底座接入现有策略、审批与审计链路

## [0.2.0]

产品由 **SSHAI** 更名为 **Signet**，identifier 从 `com.sshai.app` 变为 `com.signet.app`。

### 新增

- **主机管理**：CRUD、SQLite 持久化、按名称 / 地址 / 用户名本地过滤、连接状态随 `session-status` 实时更新
- **SSH 连接**：russh 传输层，密码与私钥认证，未知主机指纹挑战，密钥变化硬拒绝
- **交互终端**：真实 PTY、1 MiB 未确认窗口背压、累计 ack、30 秒无 ack 关闭；含换行或超过 4 KiB 的粘贴需二次确认
- **AI 对话**：Ollama NDJSON 与 OpenAI 兼容 SSE 流式输出，`seq` 连续、`runFinished` 唯一、协作式取消
- **AI 工具调用**：串行提议 → 逐项审批 → Rust 原生确认 → 独立 exec channel 执行 → 脱敏结果回填；单 run 最多 4 轮模型请求 / 8 次工具调用
- **审批体系**：`ApprovalService` 状态机、120 秒 TTL、15 分钟范围授权、幂等决策、执行前策略复算与命令哈希校验
- **审计链**：追加-only 表（SQLite 触发器）+ HMAC-SHA256 链 + AES-256-GCM 命令密文 + `audit.head` 锚点；支持按类型、决策、主机、会话 ID、起止时间过滤与哈希链校验
- **文件传输**：SFTP 单文件上传、目录浏览（平铺 + 树形懒加载）、单文件下载；每会话一个传输槽位，本地路径只留在 Rust 侧
- **设置**：Ollama / OpenAI 兼容提供方切换、真实模型列表查询、API Key 单次提交（只进系统钥匙串）、最小连通性自检
- **数据迁移**：首次以 Signet 启动时一次性复制旧数据库、审计锚点与钥匙串条目，只复制不删除、不覆盖

### 变更

- 契约升级至 v1.8，39 个命令 / 3 个事件 / 45 个错误码全部交付，`REAL_CONTRACT_READY = true`
- 主机页点「连接」后进入的工作区并入主应用导航；`/workspace.html` 与 `/runtime.html` 保留为独立调试入口
- AI 面板模型选择拆分为「选择（仅本会话）」与「设为默认（写设置）」两个动作
- `src/bindings.ts` 改为 tauri-specta 生成文件，禁止手改

### 安全

- 生产 CSP 生效（`default-src 'self'`、`script-src 'self'`、`connect-src ipc: http://ipc.localhost`、`object-src 'none'`），内嵌产物已验证内联脚本不执行、外部 `fetch` 被拒
- 未确认窗口超时会关闭终端并发出 `terminal-closed`（`ackTimeout`），不自动重连
- 审计主密钥不可用时 AI 工具执行失败关闭，手工终端仍可用并显示警告
- 确认框的「允许」按钮在合成输入下会被 rfd 视为取消，这不影响安全性（失败关闭），但需要人工点击

### 移除

- 旧原型 `AppPrototype.tsx`、`ConnectPanel.tsx`、`src/lib/api.ts` 与旧 `components/TerminalView.tsx`
- 原型 `ssh_*` 命令与 `src-tauri/src/legacy/`

### 已知问题

- 执行结束审计是 best effort，崩溃可能留下 `started` 而无结束记录
- Windows 覆盖已有下载目标存在契约允许的短暂非原子窗口
- 目录浏览单次最多 2000 项；无断点续传、无线程递归下载
- 所有工具（含只读）都需要人工审批，没有只读自动放行

## [0.1.0] — SSHAI

首个可运行基线：应用外壳、主机元数据页、Runtime / Mock 基础模块、连接后工作区、只读审计页，以及 PRD / 契约 / bindings 的初始框架。

[未发布]: https://github.com/leiming2333/Signet/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/leiming2333/Signet/releases/tag/v0.2.0
[0.1.0]: https://github.com/leiming2333/Signet/releases/tag/v0.1.0
