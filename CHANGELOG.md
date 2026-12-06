# 更新日志

[English](CHANGELOG.en.md)

本文件记录 Signet 的显著变更。格式参考 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循 [语义化版本](https://semver.org/lang/zh-CN/)。

> 当前仓库只有 `0.2.0` 一个版本线，且尚未发布正式 tag。`0.1.x` 是改名前的 **SSHAI**，identifier 为 `com.sshai.app`。

## [未发布]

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
