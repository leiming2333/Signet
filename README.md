# SSHAI

Tauri 2 + Rust + React 19 的桌面 SSH 工作区。当前仓库处于前后端分层交付阶段：

- 前端已有应用外壳、主机元数据页面（mock）和审批卡片 / runtime 验证入口
- Rust 已注册 29 个契约命令与 3 个事件；P1b 的 8 个 `hosts_*` 已真实实现（SQLite 落盘 + 内存凭据），其余仍是失败关闭的 stub
- 真实 SSH、PTY、审批、审计和 AI 尚未接入

新增 **应用外壳 + 主机元数据页**（mock 可运行）和 **Runtime / Mock 基础模块 + 审批子模块**（独立入口 `/runtime.html`），以及**连接后工作区**（主机页点「连接」进入）。主机页只管理名称、地址、端口和认证方式，不收集密码、私钥内容或口令。真实模式下主机数据已持久化到本地 SQLite；连接、终端、AI、审批、审计仍是 stub。

目标行为和安全约束以 `PRD.md`、`contract.md`、`AGENTS.md` 为准。`src/bindings.ts` 是由 tauri-specta 生成的契约文件，不能手改；生成物存在不代表对应 Rust 业务能力已实现。

## 技术栈

| 层 | 选择 |
|---|---|
| 桌面壳 | Tauri 2.12 |
| 前端 | React 19 + TypeScript + Vite 7 |
| 终端 | xterm.js 6 |
| SSH | russh 0.65（tokio，纯 Rust 协议栈） |
| SFTP（下一步） | russh-sftp 4 |
| AI（下一步） | 预留 provider 接口，尚未接入 |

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

打开 `http://localhost:1420/`：默认进入主机元数据页，可新增、编辑、删除模拟主机。点主机卡片上的「连接」会先要求确认主机指纹，然后进入**工作区**（左侧 xterm 模拟终端，右侧 AI 对话、审批卡片和只读审计）。「设置」页可切换模型提供方（Ollama 本地 / OpenAI 兼容）、选择或输入模型名、一次性提交 API Key（提交后输入框立即清空，页面只显示「已配置/未配置」）。「审计」导航项仍明确显示“本阶段未实现”，不会伪造数据。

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

当前 real 模式**按能力开放**：主机 CRUD 的 8 个命令已实现，数据会真实写入 `%APPDATA%\com.sshai.app\sshai.db`；其余命令（会话、终端、AI、审批、审计、设置）仍是 stub，调用返回 `unavailable`，不会自动降级到 mock。结束后用 `Remove-Item Env:VITE_BACKEND_MODE` 清除配置。故障开关只在开发构建出现。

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
cargo test --lib     # 8 项单元测试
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
  AppPrototype.tsx        旧 SSH 原型，未挂载，仅作迁移参考
  app.css                 外壳与主机页样式
  components/
    hosts/                主机卡片、主机表单对话框
    common/               通用确认对话框
    approval/             纯 props 审批卡片与动作按钮
    runtime/              纯 props 模拟确认对话框
    ConnectPanel.tsx      遗留受控密码表单，未挂载
    TerminalView.tsx      遗留 xterm 视图，未挂载
  pages/
    HostsPage.tsx         主机元数据页（mock）
    PlaceholderPage.tsx   未实现页面的明确占位
    runtime/              独立验证入口、审批容器与模拟确认容器
  stores/
    runtime.ts            runtime 初始化 / 释放
    hosts.ts              主机列表、CRUD、错误状态
  lib/api.ts              遗留 invoke 封装，未挂载，待删除
  bindings.ts             由 tauri-specta 生成，禁止手改
  lib/runtime/            BackendClient、mock、失败关闭的 real 适配层
  lib/runtime/mock/       非持久化场景、流控、确认、审计演示
  test/                   前端测试辅助
src-tauri/
  build.rs                tauri-build + 为测试目标补 Common Controls 清单
  src/lib.rs              Tauri builder、specta 装配、bindings 导出
  src/error.rs            42 码闭集 CommandError
  src/types/              契约类型（hosts/sessions/terminal/ai/approval/audit/settings）
  src/commands.rs         29 个契约命令；未实现模块返回 unavailable
  src/bin/export_bindings.rs  绑定生成入口
  src/legacy/             原型 ssh_* 代码，不参与编译，P1c 删除
```

## 已知边界

- Rust 侧目前只有命令面：29 个命令已注册，但主机存储、SSH、终端、审批、审计、AI 的实现尚未交付，调用会返回 `unavailable`。`REAL_CONTRACT_READY` 保持 `false`。
- 主应用的主机页只在 mock 模式可用。旧原型 `AppPrototype.tsx` / `lib/api.ts` / `ConnectPanel.tsx` / `TerminalView.tsx` 已不再挂载，但仍依赖已移出注册表的历史 `ssh_*` 命令，不能作为可用功能。
- 密码只保存在内存中，不落盘；钥匙串后端排到阶段 4。
- 目前没有 SFTP、端口转发、多标签页、真实 SSH 连接或 AI 对话。
- `known_hosts` 变更会硬拒绝，不提供“忽略并继续”，这是有意的安全选择。
- 前端目前按单会话设计；后端 `AppState` 已经按 `session_id` 建表，扩多标签页不需要改协议。

### Runtime 模块的安全与交付限制

- Mock 覆盖 29 个 command、3 个事件；不会 SSH、调用 LLM、执行输入或写 storage。秘密参数只检验并丢弃，仅保留配置布尔值。
- 审批卡片只渲染后端返回的 `allowedDecisions`；本地不按风险等级增删决策。高危样例只有“仅本次”和“拒绝”，卡片结果只读，不缓存批准用于后续执行。
- 授权必须等待独立“模拟系统确认”；Esc、取消、卸载都失败关闭，过期和重连使旧请求失效。验证入口不会在生成提议后自动调用审批。
- 模拟确认是 webview UI，不是真实安全边界。生产拦截、策略复算、命令哈希和原生确认必须由 Rust 实现；UI 被绕过不能依赖本模块保护服务器。
- 审计记录与校验是假数据演示，不实现密文或 HMAC，不提供编辑/删除入口。
- 范围授权复用语义已定稿（契约 v1.1 §9.3），但 mock 不复用范围，因此“范围命中”只能在 Rust 侧验收。
- 主机页只渲染 mock 后端返回的元数据；新增/编辑/删除的校验、冲突和 `hostInUse` 拒绝都来自 mock。真实模式不会回退到 mock。
- `AppPrototype.tsx` / `ConnectPanel.tsx` / `TerminalView.tsx` / `lib/api.ts` 的遗留受控密码与裸 IPC 路径仍未删除，但已不在主入口挂载；`csp: null` 仍阻断发布。此次模块交付不等于全项目安全验收。
- Rust 侧已可编译与测试。Windows 上 `cargo test` 曾报 `0xc0000139`，原因是 Tauri GUI 栈引用 `comctl32!TaskDialogIndirect`，而单测可执行文件没有 Common Controls 6.0 清单；`src-tauri/build.rs` 已为测试目标补上该清单。

## 下一步

1. 前端：凭据输入与连接流程（mock），使用非受控密码 / 口令输入，提交、取消、卸载时清空；不把秘密放进 store。
2. P1b：主机元数据 SQLite 存储 + 内存凭据后端 + `hosts_*` 8 个命令。
3. P1c：russh 传输层、连接池、known_hosts 挑战（钉死指纹）、`session_*` 命令。
4. P1d：PTY attach/ack/背压/detach 与 `terminal-closed` 事件。
5. P1e：`russh-sftp` 与 `read_file` / `list_dir` 工具底座；阶段 2 起接策略、审批、审计。
