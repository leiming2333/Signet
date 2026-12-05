# SSHAI

Tauri 2 + Rust + React 19 的桌面 SSH 工作区。当前仓库已打通真实后端主流程：

- 前端已有应用外壳、主机页、连接后工作区（真实终端 + AI 对话 + 工具提议 + 审批 + 审计）、审计页与设置页，mock 与 real 均可用
- Rust 侧 35 个契约命令全部交付：SQLite 主机存储、russh 传输层、PTY 背压、HMAC 审计链、断线检测/重连、设置与钥匙串、LLM 流式对话、多轮工具调用、审批状态机、Rust 原生确认与模型连通性自检
- AI 只能提议，不能直接执行：每个工具调用都由 Rust 生成提议，经人工审批与系统确认框，再由后端复算、执行并写审计；前端没有执行路径

页面包括 **应用外壳 + 主机元数据页**、**Runtime / Mock 基础模块 + 审批子模块**（独立入口 `/runtime.html`）、**连接后工作区**（主机页点「连接」进入）与**审计页**（只读、哈希链校验）。主机页只管理名称、地址、端口和认证方式，不收集密码、私钥内容或口令。真实模式下主机数据与审计链落盘到本地 SQLite，连接工作区可完成凭据输入（默认仅本次，可保存到系统钥匙串）、未知主机指纹确认、真实 SSH 会话、真实交互终端与 AI 工具提议的逐项审批；传输断开后进入断线态，可手动重连（密钥变化会被硬拒绝，旧提议与范围授权同时作废）。

目标行为和安全约束以 `PRD.md`、`contract.md`、`AGENTS.md` 为准。`src/bindings.ts` 是由 tauri-specta 生成的契约文件，不能手改；生成物存在不代表对应 Rust 业务能力已实现。

## 技术栈

| 层 | 选择 |
|---|---|
| 桌面壳 | Tauri 2.12 |
| 前端 | React 19 + TypeScript + Vite 7 |
| 终端 | xterm.js 6 |
| SSH | russh 0.65（tokio，纯 Rust 协议栈） |
| SFTP 上传 | russh-sftp 4（已有） |
| AI | Ollama NDJSON / OpenAI 兼容 SSE，工具调用经后端审批与原生确认 |

## 环境要求

1. **Rust** 1.90+（`rustup default stable`）
2. **Node.js** 22+ 和 **pnpm**
3. **Windows**：Visual Studio 2022 的“使用 C++ 的桌面开发”工作负载
   - 必须包含 MSVC v143 x64/x86 生成工具和 Windows SDK
   - 只装 Visual Studio 主程序、不装 C++ 工作负载会报 `linker link.exe not found`
4. **WebView2 Runtime**（Windows 11 自带）
5. russh 默认使用 `aws-lc-rs`：Windows 需要 NASM，或者使用项目内已配置的
   `AWS_LC_SYS_PREBUILT_NASM=1`（见 `src-tauri/.cargo/config.toml`）

### Windows 补 C++ 工具链

如果 `pnpm exec tauri info` 显示
`Couldn't detect any Visual Studio or VS Build Tools instance with MSVC and SDK components`：

1. 打开 Visual Studio Installer
2. 找到 Visual Studio Community 2022 → **修改**
3. 勾选 **使用 C++ 的桌面开发**
4. 确认包含 **MSVC v143 x64/x86 生成工具** 和 **Windows 10/11 SDK**
5. 安装完成后重开终端，再执行 `pnpm exec tauri info`

也可以用管理员 PowerShell 安装独立的 Build Tools：

```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```


## 开发

```bash
pnpm install
pnpm tauri dev
```

运行主应用（开发构建默认 mock，无需 Rust 业务实现）：

```bash
pnpm dev
```

打开 `http://localhost:1420/`：默认进入主机元数据页，可新增、编辑、删除模拟主机。点主机卡片上的「连接」会先要求确认主机指纹，然后进入**工作区**（左侧 xterm 模拟终端，右侧 AI 对话、审批卡片和只读审计）。AI 面板标题栏的模型选择器分两个动作：「选择」只改本会话（不写设置），「设为默认」才写回全局模型设置；模型列表来自提供方查询（`settings_list_models`），查不到时回退为自由输入，缺少 API Key 时面板会提示。「设置」页可切换模型提供方（Ollama 本地 / OpenAI 兼容）、从提供方获取真实模型列表、手动输入模型名、一次性提交 API Key（提交后输入框立即清空，页面只显示「已配置/未配置」）。「审计」页读取审计记录，可按类型、决策、主机、会话 ID 和起止时间过滤，并可校验哈希链；mock 数据是演示值，不代表真实完整性证明。

独立运行审批 / runtime 验证：

```bash
pnpm dev:runtime
```

打开 `http://localhost:1420/runtime.html`：连接模拟主机 → 确认模拟指纹 → 生成高危提议 → 在“命令审批”卡片中选择仅本次/拒绝（高危不显示范围授权）→ 在“模拟系统确认”中明确确认或取消 → 查看记录计数 → 模拟断线 → 手动重连。提议不会自动进入审批。

独立运行“连接后工作区”模块（终端 + AI 对话 + 审批 + 审计）：

```bash
pnpm dev:workspace
```

打开 `http://localhost:1420/workspace.html`：独立的工作区入口，自己去列主机。选择模拟主机 → 核对并确认指纹（未知主机不会自动信任）→ 进入工作区。发送一条消息会出现固定的模拟工具调用与命令提议，审批卡片只渲染后端返回的 `allowedDecisions`。

工作区已并入主应用导航；这个独立入口保留用于单独调试工作区模块，两者复用同一个 `WorkspacePanel`，各自持有自己的 runtime。

主应用、`/runtime.html` 与 `/workspace.html` 使用同一套 runtime 选择。显式选择 real 的 PowerShell 示例：
```powershell
$env:VITE_BACKEND_MODE = "real"
pnpm dev
```

当前 real 模式 35 个契约命令**全部交付**（`REAL_CONTRACT_READY = true`），数据真实写入 `%APPDATA%\com.sshai.app\sshai.db`（主机元数据、`known_hosts`、`audit_entries` 与 `settings` 表）与同目录的 `audit.head` 锚点，不会自动降级到 mock。real 模式下连接工作区需要输入密码 / 私钥口令（默认只保留在本次进程内，可勾选保存到系统钥匙串），未知主机要核对指纹后才会信任，终端输出是真实 PTY 字节；传输断开后进入断线态并可手动重连，旧提议与范围授权同时作废；审计页显示真实的 connection / proposal / approval / execution 记录并可校验哈希链；设置页的模型配置真实落盘，API Key 只写系统钥匙串、只回读「已配置/未配置」，保存后可点「测试连接」发一次最小自检请求并显示往返耗时与脱敏预览（不写对话或审计），也可点「从提供方获取模型列表」查询真实可用模型（失败时仍可手填），页面还显示只读的策略版本与审计主密钥状态。配置好模型后 AI 面板可流式对话并支持「停止」；对话面板的模型选择只作用于本会话，需要长期生效时用「设为默认」。模型可以发起工具调用，但每个调用都先变成审批卡片上的提议，点击批准后会弹出 **Rust 原生系统确认框**，确认后才由后端在独立 exec channel 上执行并把脱敏结果回填给模型。高危与严重命令不提供「本对话同类」按钮；批准路径的审计写入失败时不会执行。结束后用 `Remove-Item Env:VITE_BACKEND_MODE` 清除配置。故障开关只在开发构建出现。

前端验证：

```bash
pnpm typecheck
pnpm test
pnpm test:watch
```

只构建前端：

```bash
pnpm build
```

构建产物包含三个入口：`index.html`（主应用）、`workspace.html`（连接后工作区）、`runtime.html`（审批验证）。`vite.config.ts` 里显式声明了 `rollupOptions.input`；缺少它时 Vite 只输出 `index.html`，两个独立模块会在开发模式可用、生产构建缺失。

Rust 侧检查（在 `src-tauri/` 下，`AWS_LC_SYS_PREBUILT_NASM=1` 由 `.cargo/config.toml` 自动设置）：

```bash
cd src-tauri
cargo check
cargo test --lib     # 179 项单元测试
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo run --bin export_bindings   # 重新生成 src/bindings.ts
```

> 国内网络如果 crates.io 很慢，可以在 `~/.cargo/config.toml` 配置 rsproxy 镜像；
> 不要把镜像地址提交到项目里。

## 目录

```
src/
  App.tsx                 应用外壳、导航、runtime 初始化（默认主机页）
  app.css                 外壳与主机页样式
  bindings.ts             由 tauri-specta 生成，禁止手改
  components/
    hosts/                主机卡片、主机表单、凭据对话框
    common/               通用确认对话框、分段控件
    approval/             纯 props 审批卡片与动作按钮
    runtime/              纯 props 模拟确认对话框
    workspace/            xterm 终端视图、AI 对话面板、对话模型选择器
  pages/
    HostsPage.tsx         主机元数据页
    PlaceholderPage.tsx   未实现页面的明确占位
    SettingsPage.tsx      模型提供方 / Base URL / 模型 / API Key
    audit/                审计列表、详情与哈希链校验
    runtime/              独立验证入口、审批容器与模拟确认容器
    workspace/            连接后工作区（终端 + AI + 审批 + 审计）
  stores/
    runtime.ts            runtime 初始化 / 释放
    hosts.ts              主机列表、CRUD、错误状态
  lib/
    errors.ts             错误码到用户文案
    redaction.ts          展示层兜底脱敏
    runtime/              BackendClient、real 适配层（按能力开放）、事件适配
    runtime/mock/         非持久化场景、流控、确认、审计演示
    settings/             模型预设
  test/                   前端测试辅助
src-tauri/
  build.rs                tauri-build + 为测试目标补 Common Controls 清单
  src/lib.rs              Tauri builder、specta 装配、bindings 导出、AppState
  src/error.rs            45 码闭集 CommandError
  src/types/              契约类型（hosts/sessions/terminal/ai/approval/audit/settings/transfer）
  src/commands.rs         35 个契约命令的接线与校验
  src/bin/export_bindings.rs  绑定生成入口
  src/ssh/                russh 传输层、主机密钥挑战、会话注册表、PTY、exec channel 与 SFTP 上传
  src/ai/                 LLM 流式客户端（Ollama NDJSON / OpenAI SSE）、对话与工具 run 循环
  src/policy/             策略引擎：分词、能力标签、风险等级、allowedDecisions、命令哈希
  src/approval/           审批状态机、范围授权、rfd 原生确认
  src/settings/           LLM 配置校验与持久化（API Key 只进钥匙串）
  src/storage/            hosts / known_hosts / audit_entries / settings 表与 schema 迁移
  src/audit/              审计链：密钥派生、规范化 JSON、脱敏、存储与校验
  src/credentials/        主机凭据：内存（Zeroizing）或系统钥匙串，不回读秘密
```

## 已知边界

- Rust 侧命令面 35 个全部注册并交付：主机存储、SSH 会话、PTY、SFTP 上传、审计链、设置、AI 文本对话、工具调用、审批与原生确认、模型自检都是真实实现。`REAL_CONTRACT_READY = true`，`DELIVERED_COMMANDS` 与 bindings 命令清单由契约测试锁定一致。
- 主应用的主机页在 real 模式可用（真实落盘）：已连接主机可在卡片上「断开」（走 `session_close`），会话关闭后回到未连接状态，不在主机页自动重连；主机列表支持按名称 / 地址 / 用户名本地过滤，连接状态随 `session-status` 实时更新。连接工作区在 real 模式可建立真实 SSH 会话与真实终端（原始字节直通 xterm，1 MiB 背压窗口）。含换行或超过 4 KiB 的粘贴会先要求确认，确认前不写入 PTY。远端 EOF、ack 超时或 detach 后终端关闭并禁用输入，不自动重连。旧原型文件（`AppPrototype.tsx` / `lib/api.ts` / `ConnectPanel.tsx` / 旧 `TerminalView.tsx`）已删除，裸 `invoke` 扫描没有豁免项。
- AI 工具调用链路：模型在流式回复里发起工具调用 → 后端策略引擎评估风险与能力标签并生成提议（高危/严重命令不提供范围授权）→ 审批卡片只渲染后端返回的 `allowedDecisions` → 批准后弹 Rust 原生系统确认框（同一时间只允许一个，取消即拒绝）→ 执行前复算提议状态、命令哈希、策略、会话代际与 120 秒窗口 → 独立 exec channel 执行（60 秒超时、64 KiB 输出上限）→ 脱敏结果回填模型。提议、审批、执行启动的审计写入失败都会失败关闭；执行结束审计是 best effort。增量按 30 ms / 2 KiB 合并并脱敏，取消后不写入 assistant 消息。
- 密码与私钥口令默认只保存在内存中；用户显式勾选「保存到系统钥匙串」后才写入操作系统凭据管理器，可通过主机卡片的「清除凭据」、`hosts_credentials_clear` 或删除主机清除。私钥内容永不进入 webview，只传路径与口令。认证失败或钥匙串读取失败时凭据对话框保持打开，可直接覆盖旧值；钥匙串读写失败按 `credentialStoreUnavailable` 失败关闭，不会静默降级并声称已保存。
- 审计链的**主密钥**在系统钥匙串（Windows 凭据管理器，服务 `com.sshai.app` / 账户 `audit-master-v1`）；钥匙串不可用时审计写入停用、`audit_verify` 返回 `keyAvailable: false`，手工终端仍可用。审计只追加（SQLite 触发器拒绝 UPDATE/DELETE），没有编辑或删除入口。
- 目前没有 SFTP 下载 / 目录浏览、端口转发、多标签页；上传只支持单文件、无断点续传；AI 对话不跨会话保存；所有工具（包括只读）都需要人工审批，没有只读自动放行。设置页的「测试连接」只验证连通与可解码输出，不代表模型会按要求回答。
- 主机密钥的权威存储是应用库的 `known_hosts` 表，信任时 best-effort 追加到用户 `~/.ssh/known_hosts`；变更的密钥会硬拒绝，不提供“忽略并继续”，这是有意的安全选择。
- 断开后不自动重连：传输断开会在约 1 秒内进入断线态并提示「手动重连」；重连复用已信任指纹，密钥变化会硬拒绝（需删除主机后重新添加）。
- 前端目前按单会话设计；后端按 `session_id` 维护会话注册表与 PTY attachment，扩多标签页不需要改协议。

### Runtime 模块的安全与交付限制

- Mock 覆盖 35 个 command、3 个事件；不会 SSH、调用 LLM、执行输入或写 storage。秘密参数只检验并丢弃，仅保留配置布尔值。
- 审批卡片只渲染后端返回的 `allowedDecisions`；本地不按风险等级增删决策。高危样例只有“仅本次”和“拒绝”，卡片结果只读，不缓存批准用于后续执行。
- 授权必须等待独立“模拟系统确认”；Esc、取消、卸载都失败关闭，过期和重连使旧请求失效。验证入口不会在生成提议后自动调用审批。
- 模拟确认是 webview UI，不是真实安全边界。生产拦截、策略复算、命令哈希和原生确认必须由 Rust 实现；UI 被绕过不能依赖本模块保护服务器。
- 审计记录与校验在 mock 里是假数据（固定格式哈希、故障开关控制）；真实实现见 `src-tauri/src/audit/`，两者不共用算法，mock 结果不代表真实完整性证明。
- 范围授权复用语义已定稿（契约 v1.1 §9.3），但 mock 不复用范围，因此“范围命中”只能在 Rust 侧验收。
- 主机页只渲染 mock 后端返回的元数据；新增/编辑/删除的校验、冲突和 `hostInUse` 拒绝都来自 mock。真实模式不会回退到 mock。
- `tauri.conf.json` 已配置生产 CSP（`default-src 'self'`、`script-src 'self'`、`connect-src ipc: http://ipc.localhost`、`object-src 'none'` 等）与开发用 `devCsp`。release 内嵌产物已用 WebView2 DevTools 协议验证：内联脚本不执行、外部 `fetch` 被 `connect-src` 拒绝、`index.html` / `workspace.html` / `runtime.html` 均可加载，且 `runtime.html` 在发布构建显示禁用页；MSI 安装后的桌面窗口与开发者工具逐条告警仍需人工验收。
- Rust 侧已可编译与测试。Windows 上 `cargo test` 曾报 `0xc0000139`，原因是 Tauri GUI 栈引用 `comctl32!TaskDialogIndirect`，而单测可执行文件没有 Common Controls 6.0 清单；`src-tauri/build.rs` 已为测试目标补上该清单。
- 启动阶段的 panic 和 Tauri 运行时错误会追加写入 `%LOCALAPPDATA%\com.sshai.app\startup.log`（macOS / Linux 为对应数据目录）。GUI 进程脱离控制台后 stderr 不可靠，启动失败（例如 WebView2 用户数据目录被上次强杀残留的进程占用）先查这个文件。

## 下一步

1. 真实桌面全流程手工验收：已跑通连接 → 终端 → AI 提议 → 原生确认框 → 拒绝 → 审计；“允许 → 真实 SSH 执行 → 执行审计”已由进程内真实 russh 传输测试覆盖，只差人工在原生确认框里点一次“允许”。钥匙串持久化还需要真机走一次「保存 → 重启 → 直接连接 → 覆盖 → 清除」。
2. 发布门禁：MSI 已包含最新前端并通过内嵌产物 CSP 检查；剩余 MSI 安装/卸载、NSIS 打包（当前下载 `nsis-3.13.zip` 超时）与升级路径验收。
3. 体验补全：跨会话对话历史、单独撤销范围授权的命令、只读工具的自动放行策略。模型连通性自检已在设置页提供（`settings_test_llm`）。
4. P1e：`read_file` / `list_dir` 工具底座，接进现有策略、审批与审计链路（`russh-sftp` 的单向上传已在 P4 交付）。
