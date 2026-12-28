# Signet

[English](README.md) · 本文为英文版译文，如有出入以英文版为准。

[![CI](https://github.com/leiming2333/Signet/actions/workflows/ci.yml/badge.svg)](https://github.com/leiming2333/Signet/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

> 一个本地桌面 SSH 工作区：**AI 能提议，但不能执行。** 每一次命令执行都必须由人批准。

Tauri 2 + Rust + React 19 的桌面 SSH 工作区。当前仓库已打通真实后端主流程：

- 前端已有应用外壳、主机页、连接后工作区（真实终端 + AI 对话 + 工具提议 + 审批 + 审计 + 文件传输）、审计页与设置页，mock 与 real 均可用
- 工作区支持多标签：一台主机一个标签（上限 8 个），切换标签或页面不丢终端缓冲与 AI 流；关闭标签只关闭该会话
- Rust 侧 46 个契约命令全部交付：SQLite 主机存储、SSH 配置导入、russh 传输层、PTY 背压、HMAC 审计链、断线检测/重连、多供应商设置与钥匙串、LLM 流式对话、多轮工具调用、审批状态机、Rust 原生确认、模型连通性自检、SFTP 上传/浏览/下载与软件更新检查
- AI 只能提议，不能直接执行：每个工具调用都由 Rust 生成提议，经人工审批与系统确认框，再由后端复算、执行并写审计；前端没有执行路径

页面包括 **应用外壳 + 主机元数据页**、**Runtime / Mock 基础模块 + 审批子模块**（独立入口 `/runtime.html`）、**连接后工作区**（主机页点「连接」进入）与**审计页**（只读、哈希链校验）。主机页只管理名称、地址、端口和认证方式，不收集密码、私钥内容或口令。真实模式下主机数据与审计链落盘到本地 SQLite，连接工作区可完成凭据输入（默认仅本次，可保存到系统钥匙串）、未知主机指纹确认、真实 SSH 会话、真实交互终端、SFTP 目录浏览 / 上传 / 下载与 AI 工具提议的逐项审批；传输断开后进入断线态，可手动重连（密钥变化会被硬拒绝，旧提议与范围授权同时作废）。

目标行为和安全约束以 `PRD.zh-CN.md`、`contract.zh-CN.md`、`AGENTS.zh-CN.md` 为准。`src/bindings.ts` 是由 tauri-specta 生成的契约文件，不能手改；生成物存在不代表对应 Rust 业务能力已实现。

## 项目截图

> 截图来自 mock 运行时：界面、审批与审计都是真实前端状态，但不会连接真实主机或执行真实命令。

![连接后工作区：终端、AI 对话与逐条审批](docs/screenshots/04-approval.png)

| 主机与连接资产 | 首次连接确认主机指纹 |
|---|---|
| ![主机页](docs/screenshots/01-hosts.png) | ![指纹确认](docs/screenshots/02-fingerprint.png) |

| 只读审计与哈希链校验 | 多供应商、默认模型与 API Key |
|---|---|
| ![审计页](docs/screenshots/05-audit.png) | ![设置页](docs/screenshots/06-settings.png) |

**模型清单**：手动增删、从提供方导入、逐模型自检；只有清单中的模型可以被发送或自检。

![模型清单](docs/screenshots/07-settings-models.png)

## 为什么值得一看

这个项目的主线不是「让 AI 接管 SSH」，而是反过来：**把 AI 关进提议通道，把执行权留在人手里**。如果这正好是你在找的取舍，下面三点是它最实的部分：

- **审批不可绕过**。策略复算、命令哈希校验、120 秒窗口、Rust 原生确认、执行与审计全部在后端；即使前端跳过审批 UI 直接调 command，仍会触发原生确认。高危命令只给「仅本次」和「拒绝」。
- **秘密不落在前端**。私钥内容永不进入 webview，API Key 只写系统钥匙串、只回读布尔值，凭据默认仅内存。
- **审计不可静默篡改**。追加-only 表 + HMAC-SHA256 链 + AES-256-GCM 命令密文 + 锚点文件，断链只报警不提供「修复」。

完整边界与已知残余风险见 [`docs/security-model.zh-CN.md`](docs/security-model.zh-CN.md) 与 [`SECURITY.zh-CN.md`](SECURITY.zh-CN.md)。

## 技术栈

| 层 | 选择 |
|---|---|
| 桌面壳 | Tauri 2.12 |
| 前端 | React 19 + TypeScript + Vite 7 |
| 终端 | xterm.js 6 |
| SSH | russh 0.65（tokio，纯 Rust 协议栈） |
| SFTP 传输 | russh-sftp 4（上传、目录浏览、下载） |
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

当前 real 模式 46 个契约命令**全部交付**（`REAL_CONTRACT_READY = true`），数据真实写入 `%APPDATA%\com.signet.app\signet.db`（主机元数据、`known_hosts`、`audit_entries`、`llm_providers` / `llm_provider_models` 与 `settings` 表）与同目录的 `audit.head` 锚点，不会自动降级到 mock。连接工作区需要输入密码 / 私钥口令（默认只保留在本次进程内，可勾选保存到系统钥匙串），未知主机要核对指纹后才会信任，终端输出是真实 PTY 字节。传输断开后进入断线态并可手动重连，旧提议与范围授权同时作废。审计页显示真实的 connection / proposal / approval / execution 记录并可校验哈希链。

设置页管理多个模型供应商（最多 20 个）：每个供应商有自己的名称、协议、Base URL、API Key 和模型清单。API Key 只写该供应商的系统钥匙串账户、只回读「已配置/未配置」，并与保存时的 Base URL 绑定——改地址或协议后必须重新提交。模型清单可从提供方获取模型列表后逐个或全部导入，导入前会逐个自检，仅导入通过的模型；移除默认模型会被拒绝。保存后可对单个模型点「测试」发一次最小自检请求，页面显示往返耗时与脱敏预览，不写对话或审计。页面还显示只读的策略版本与审计主密钥状态，以及「软件更新」面板：检查 GitHub 上 `leiming2333/Signet` 的最新正式发布，显示当前/最新版本与发布说明，并可「打开发布页」在系统浏览器中手动下载安装（不自动下载或安装）。

配置好模型后 AI 面板可流式对话并支持「停止」。对话面板的模型选择器只列出已保存的「供应商 × 模型」组合，选择只作用于本会话，需要长期生效时用「设为默认」。模型可以发起工具调用，但每个调用都先变成审批卡片上的提议；点击批准后会弹出 **Rust 原生系统确认框**，确认后才由后端在独立 exec channel 上执行，并把脱敏结果回填给模型。高危与严重命令不提供「本对话同类」按钮；批准路径的审计写入失败时不会执行。结束后用 `Remove-Item Env:VITE_BACKEND_MODE` 清除配置。故障开关只在开发构建出现。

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
cargo test --lib     # 291 项单元测试
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo run --bin export_bindings --features export-bindings   # 重新生成 src/bindings.ts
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
    SettingsPage.tsx      多供应商 / 模型清单 / API Key / 默认模型
    audit/                审计列表、详情与哈希链校验
    runtime/              独立验证入口、审批容器与模拟确认容器
    workspace/            连接后工作区（终端 + AI + 审批 + 审计 + 多标签容器）
  stores/
    runtime.ts            runtime 初始化 / 释放
    hosts.ts              主机列表、CRUD、错误状态
    workspaces.ts         工作区标签：打开 / 聚焦 / 关闭 / 状态上报（上限 8）
  lib/
    errors.ts             错误码到用户文案
    redaction.ts          展示层兜底脱敏
    runtime/              BackendClient、real 适配层（按能力开放）、事件适配
    runtime/mock/         非持久化场景、流控、确认、审计演示
    settings/             供应商模板（仅填表，不联网）
  test/                   前端测试辅助
src-tauri/
  build.rs                tauri-build + 为测试目标补 Common Controls 清单
  src/lib.rs              Tauri builder、specta 装配、bindings 导出、AppState
  src/error.rs            45 码闭集 CommandError
  src/types/              契约类型（hosts/sessions/terminal/ai/approval/audit/settings/transfer）
  src/commands.rs         46 个契约命令的接线与校验
  src/bin/export_bindings.rs  绑定生成入口
  src/ssh/                russh 传输层、主机密钥挑战、会话注册表、PTY、exec channel 与 SFTP 上传 / 浏览 / 下载
  src/ai/                 LLM 流式客户端（Ollama NDJSON / OpenAI SSE）、对话与工具 run 循环
  src/policy/             策略引擎：分词、能力标签、风险等级、allowedDecisions、命令哈希
  src/approval/           审批状态机、范围授权、rfd 原生确认
  src/settings/           LLM 配置校验、供应商与模型清单解析（API Key 只进钥匙串）
  src/storage/            hosts / known_hosts / audit_entries / llm_providers / settings 表与 schema 迁移
  src/audit/              审计链：密钥派生、规范化 JSON、脱敏、存储与校验
  src/credentials/        主机凭据：内存（Zeroizing）或系统钥匙串，不回读秘密
  src/migration.rs        从 com.sshai.app 到 com.signet.app 的一次性数据与钥匙串迁移
```

## 从 SSHAI 升级

产品已从 `SSHAI` 更名为 **Signet**，包标识由 `com.sshai.app` 改为 `com.signet.app`。Tauri 用 identifier 决定数据目录与钥匙串服务名，所以首次以 Signet 启动时会执行一次性迁移（`src-tauri/src/migration.rs`）：

| 内容 | 旧位置 | 新位置 |
|---|---|---|
| 数据库（主机 / known_hosts / 审计 / 设置） | `%APPDATA%\com.sshai.app\sshai.db` | `%APPDATA%\com.signet.app\signet.db` |
| 审计锚点 | 同目录 `audit.head` | 同目录 `audit.head` |
| 审计主密钥、主机凭据、API Key | 钥匙串服务 `com.sshai.app` | 钥匙串服务 `com.signet.app` |

要点：

- **只复制，不删除。** 旧目录与旧钥匙串条目原样保留，随时可以装回旧版本；确认无误后可自行手动清理。
- **不会覆盖。** 新数据库已存在时迁移直接跳过，所以每次启动都安全；也不会覆盖新服务名下已有的钥匙串条目。
- **数据库迁移失败会中止启动**，不会在空库上继续（那看起来就像数据丢了）。钥匙串迁移失败只记录并继续，审计随之失败关闭。
- **审计链需要那把旧主密钥**。迁移会把 `audit-master-v1` 复制到新服务名；如果钥匙串复制失败，已有审计记录将无法校验，设置页会显示审计密钥不可用。
- **升级后 API Key 需要重新提交一次**：v1.9 起 API Key 与保存时的 `baseUrl` 绑定，旧数据库里没有这条绑定记录，所以即使 Key 已随迁移进入新钥匙串，设置页仍显示「未配置」。重新提交一次即可恢复，旧 Key 不会被删除。
- 以下常量**故意保留 `sshai` 前缀**，改名不得触碰，否则存量审计链立即失效：HKDF `info`、哈希链域分隔符、锚点 HMAC 域分隔符、`POLICY_VERSION`。它们是磁盘格式的一部分，不是品牌。

### 安装包断裂（0.2.0）

identifier 变了，Windows 安装器会把 Signet 视为**另一个产品**，因此：

- **旧 MSI 不能覆盖升级**：需要先卸载 SSHAI（`0.1.x`），再安装 Signet `0.2.0`。
- **卸载不会删除 `%APPDATA%\com.sshai.app`**，所以卸载后首次启动仍会正常迁移。
- 版本号从 `0.1.0` 升到 `0.2.0`，把这次断裂显式标出来；否则两个不同 identifier 的 `0.1.0` 会让后续升级语义变得含混。

### 清理旧数据

应用**不会自动删除**旧目录或旧钥匙串条目——它们正是能装回旧版本的保证。确认迁移结果无误（打开审计页点一次校验，看到 `valid: true`）后，可以手动清理：

```powershell
# 旧数据库与锚点
Remove-Item "$env:APPDATA\com.sshai.app" -Recurse -Force

# 旧钥匙串条目（凭据管理器 → Windows 凭据 → 删除 target 含 com.sshai.app 的项）
cmdkey /list | Select-String 'com.sshai.app'
```

启动日志会记录保留了哪些旧数据以及旧钥匙串条目数量，路径为 `%LOCALAPPDATA%\com.signet.app\startup.log`。

### 启动中止时怎么办

数据库迁移失败会**中止启动**（不会在空库上继续，否则看起来像数据丢失）。此时窗口不会出现，诊断信息在启动日志里：

```powershell
Get-Content "$env:LOCALAPPDATA\com.signet.app\startup.log" -Tail 20
```

数据始终完整保留在 `%APPDATA%\com.sshai.app`。确认该目录可读后重试即可；如果确实无法读取，把它临时移走后启动，应用会当作全新安装。

### 真机验收

迁移逻辑有两个层次的测试：

- `pnpm`/`cargo test --lib migration`：合成数据，覆盖复制、不覆盖、可重入、锚点顺序。
- 端到端：造一个带真实 schema 与审计链的旧库，迁移后用同一把主密钥校验，证明**冻结常量确实没被改坏**。
- 真机：设置 `SIGNET_LEGACY_ACCEPTANCE=1` 后运行 `cargo test --lib the_real_legacy_install`，会用你本机真实的 `com.sshai.app` 数据与真实钥匙串主密钥跑一遍。该测试对所有用户数据**只读**，只往临时目录写副本。

## 已知边界

- Rust 侧命令面 46 个全部注册并交付：主机存储、SSH 配置导入、SSH 会话、PTY、SFTP 上传/浏览/下载、审计链、多供应商与模型清单、AI 文本对话、工具调用、审批与原生确认、模型自检、软件更新检查都是真实实现。`REAL_CONTRACT_READY = true`，`DELIVERED_COMMANDS` 与 bindings 命令清单由契约测试锁定一致。
- 主应用的主机页在 real 模式可用（真实落盘）：已连接主机可在卡片上「断开」（走 `session_close`），会话关闭后回到未连接状态，不在主机页自动重连；主机列表支持按名称 / 地址 / 用户名本地过滤，连接状态随 `session-status` 实时更新。连接工作区在 real 模式可建立真实 SSH 会话与真实终端（原始字节直通 xterm，1 MiB 背压窗口）。含换行或超过 4 KiB 的粘贴会先要求确认，确认前不写入 PTY。远端 EOF、ack 超时或 detach 后终端关闭并禁用输入，不自动重连。旧原型文件（`AppPrototype.tsx` / `lib/api.ts` / `ConnectPanel.tsx` / 旧 `TerminalView.tsx`）已删除，裸 `invoke` 扫描没有豁免项。
- AI 工具调用链路：模型在流式回复里发起工具调用 → 后端策略引擎评估风险与能力标签并生成提议（高危/严重命令不提供范围授权）→ 审批卡片只渲染后端返回的 `allowedDecisions` → 批准后弹 Rust 原生系统确认框（同一时间只允许一个，取消即拒绝）→ 执行前复算提议状态、命令哈希、策略、会话代际与 120 秒窗口 → 独立 exec channel 执行（60 秒超时、64 KiB 输出上限）→ 脱敏结果回填模型。提议、审批、执行启动的审计写入失败都会失败关闭；执行结束审计是 best effort。增量按 30 ms / 2 KiB 合并并脱敏，取消后不写入 assistant 消息。
- 密码与私钥口令默认只保存在内存中；用户显式勾选「保存到系统钥匙串」后才写入操作系统凭据管理器，可通过主机卡片的「清除凭据」、`hosts_credentials_clear` 或删除主机清除。私钥内容永不进入 webview，只传路径与口令。认证失败或钥匙串读取失败时凭据对话框保持打开，可直接覆盖旧值；钥匙串读写失败按 `credentialStoreUnavailable` 失败关闭，不会静默降级并声称已保存。
- 审计链的**主密钥**在系统钥匙串（Windows 凭据管理器，服务 `com.signet.app` / 账户 `audit-master-v1`）；钥匙串不可用时审计写入停用、`audit_verify` 返回 `keyAvailable: false`，手工终端仍可用。审计只追加（SQLite 触发器拒绝 UPDATE/DELETE），没有编辑或删除入口。
- 文件传输只支持单文件上传、目录浏览与单文件下载；上传和下载共用每会话一个传输槽位，上传/下载都没有断点续传，也没有远端删除或目录递归下载。目录浏览一次最多 2000 项，不写审计；下载先写目标同目录的临时文件，成功后才替换目标。目前没有端口转发；AI 对话不跨会话保存；所有工具（包括只读）都需要人工审批，没有只读自动放行。设置页的「测试连接」只验证连通与可解码输出，不代表模型会按要求回答。
- 主机密钥的权威存储是应用库的 `known_hosts` 表，信任时 best-effort 追加到用户 `~/.ssh/known_hosts`；变更的密钥会硬拒绝，不提供“忽略并继续”，这是有意的安全选择。
- 断开后不自动重连：传输断开会在约 1 秒内进入断线态并提示「手动重连」；重连复用已信任指纹，密钥变化会硬拒绝（需删除主机后重新添加）。
- 工作区支持多标签：一台主机一个标签（上限 8 个），重复连接同一主机只聚焦已有标签；切换标签或切到审计 / 设置再回来，终端缓冲、AI 流与待决提议都保留。关闭标签调用 `session_close`，最后一个标签关闭后回到主机页。后端仍按 `session_id` 维护会话注册表，一主机一传输不变。

### Runtime 模块的安全与交付限制

- Mock 覆盖 46 个 command、3 个事件；不会 SSH、调用 LLM、执行输入、联网检查更新或写 storage。秘密参数只检验并丢弃，仅保留配置布尔值。
- 审批卡片只渲染后端返回的 `allowedDecisions`；本地不按风险等级增删决策。高危样例只有“仅本次”和“拒绝”，卡片结果只读，不缓存批准用于后续执行。
- 授权必须等待独立“模拟系统确认”；Esc、取消、卸载都失败关闭，过期和重连使旧请求失效。验证入口不会在生成提议后自动调用审批。
- 模拟确认是 webview UI，不是真实安全边界。生产拦截、策略复算、命令哈希和原生确认必须由 Rust 实现；UI 被绕过不能依赖本模块保护服务器。
- 审计记录与校验在 mock 里是假数据（固定格式哈希、故障开关控制）；真实实现见 `src-tauri/src/audit/`，两者不共用算法，mock 结果不代表真实完整性证明。
- 范围授权复用语义已定稿（契约 v1.1 §9.3），但 mock 不复用范围，因此“范围命中”只能在 Rust 侧验收。
- 主机页只渲染 mock 后端返回的元数据；新增/编辑/删除的校验、冲突和 `hostInUse` 拒绝都来自 mock。真实模式不会回退到 mock。
- `tauri.conf.json` 已配置生产 CSP（`default-src 'self'`、`script-src 'self'`、`connect-src ipc: http://ipc.localhost`、`object-src 'none'` 等）与开发用 `devCsp`。release 内嵌产物已用 WebView2 DevTools 协议验证：内联脚本不执行、外部 `fetch` 被 `connect-src` 拒绝、`index.html` / `workspace.html` / `runtime.html` 均可加载，且 `runtime.html` 在发布构建显示禁用页；MSI 安装后的桌面窗口与开发者工具逐条告警仍需人工验收。
- Rust 侧已可编译与测试。Windows 上 `cargo test` 曾报 `0xc0000139`，原因是 Tauri GUI 栈引用 `comctl32!TaskDialogIndirect`，而单测可执行文件没有 Common Controls 6.0 清单；`src-tauri/build.rs` 已为测试目标补上该清单。
- 启动阶段的 panic 和 Tauri 运行时错误会追加写入 `%LOCALAPPDATA%\com.signet.app\startup.log`（macOS / Linux 为对应数据目录）。GUI 进程脱离控制台后 stderr 不可靠，启动失败（例如 WebView2 用户数据目录被上次强杀残留的进程占用）先查这个文件。

## 下一步

1. 真实桌面全流程手工验收：已跑通连接 → 终端 → AI 提议 → 原生确认框 → 拒绝 → 审计；“允许 → 真实 SSH 执行 → 执行审计”已由进程内真实 russh 传输测试覆盖，只差人工在原生确认框里点一次“允许”。钥匙串持久化还需要真机走一次「保存 → 重启 → 直接连接 → 覆盖 → 清除」。
2. 发布门禁：MSI 已包含最新前端并通过内嵌产物 CSP 检查；剩余 MSI 安装/卸载、NSIS 打包（当前下载 `nsis-3.13.zip` 超时）与升级路径验收。
3. 体验补全：跨会话对话历史、单独撤销范围授权的命令、只读工具的自动放行策略。模型连通性自检已在设置页提供（`settings_test_llm`）。
4. P1e：`read_file` / `list_dir` 工具底座，接进现有策略、审批与审计链路（SFTP 的上传 / 浏览 / 下载已在 P4/P5 交付，但没有接进 AI 工具循环）。

## 参与贡献

| 文档 | 内容 |
|---|---|
| [`CONTRIBUTING.zh-CN.md`](CONTRIBUTING.zh-CN.md) | 环境准备、提交前必过的检查、契约变更流程、PR 要求 |
| [`CODE_OF_CONDUCT.zh-CN.md`](CODE_OF_CONDUCT.zh-CN.md) | 社区行为准则 |
| [`SECURITY.zh-CN.md`](SECURITY.zh-CN.md) | 漏洞上报渠道、支持范围、明确属于设计的选择 |
| [`docs/security-model.zh-CN.md`](docs/security-model.zh-CN.md) | 威胁模型、关键不变量、明确不防的事 |
| [`CHANGELOG.zh-CN.md`](CHANGELOG.zh-CN.md) | 版本变更记录 |
| [`AGENTS.zh-CN.md`](AGENTS.zh-CN.md) | 工程规则、角色边界、安全红线、测试门槛 |
| [`PRD.zh-CN.md`](PRD.zh-CN.md) / [`contract.zh-CN.md`](contract.zh-CN.md) | 产品行为与 IPC 契约（规范原文为英文版） |

以上文档的英文版与本文件同级：`README.md`、`PRD.md`、`contract.md`、`AGENTS.md`、`CHANGELOG.md`、`CONTRIBUTING.md`、`SECURITY.md`、`CODE_OF_CONDUCT.md` 与 `docs/security-model.md`。仓库以英文为规范语言；译文与英文不一致时，以英文为准。

开始编码前请先读 `AGENTS.zh-CN.md`——它规定了哪些事不能做，比 README 更严格。

## 许可证

[MIT](LICENSE) © 2026 Signet contributors

Signet 会保管你的 SSH 凭据并代理 AI 发起的命令提议。**请自行评估后使用**：软件按「现状」提供，不附带任何担保。在生产环境使用前，请至少走一遍 `PRD.zh-CN.md` §11.2 的手工验收清单。
