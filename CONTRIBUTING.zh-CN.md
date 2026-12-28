# 贡献指南

[English](CONTRIBUTING.md) · 本文为英文版译文，如有出入以英文版为准。

感谢你愿意花时间改进 Signet。这是一个**以安全为第一约束**的 SSH 客户端：AI 只能提议，执行权必须留在人手里。因此本仓库对贡献的要求比其他项目更严格一些，请先读完本文件再动手。

## 先读什么

按顺序读这四份，它们定义了什么能做、什么不能做：

1. [`PRD.zh-CN.md`](PRD.zh-CN.md) —— 产品行为、安全需求（SEC-01 到 SEC-15）、验收标准
2. [`contract.zh-CN.md`](contract.zh-CN.md) —— Tauri command、事件、错误码、审批与审计语义
3. [`AGENTS.zh-CN.md`](AGENTS.zh-CN.md) —— 工程规则、角色边界、安全红线、测试门槛
4. [`src/bindings.ts`](src/bindings.ts) —— 生成的 IPC 类型，**禁止手改**

冲突时按 `AGENTS.zh-CN.md` §1 的顺序裁决：安全约束 > `contract.zh-CN.md` 与 Rust 类型 > 前端假设。

## 环境准备

| 依赖 | 版本 | 说明 |
|---|---|---|
| Rust | 1.90+ | `rustup default stable` |
| Node.js | 22+ | 仓库使用 ESM |
| pnpm | 10+ | 不要用 npm / yarn 提交 lock 文件 |
| Visual Studio 2022 | — | 需勾选「使用 C++ 的桌面开发」+ MSVC v143 + Windows SDK |
| WebView2 Runtime | — | Windows 11 自带 |

russh 默认使用 `aws-lc-rs`。项目已在 `src-tauri/.cargo/config.toml` 里设置 `AWS_LC_SYS_PREBUILT_NASM=1`，**不要提交** crates.io 镜像地址等本机配置。

```bash
pnpm install
pnpm dev          # 纯前端，默认 mock，不需要 Rust 业务实现
pnpm tauri dev    # 完整桌面应用
```

## 提交前必须通过

```bash
pnpm typecheck                    # tsc --noEmit
pnpm test                         # Vitest
cd src-tauri && cargo test --lib  # 260 项单元测试
cd src-tauri && cargo clippy --all-targets -- -D warnings
cd src-tauri && cargo fmt --check
```

CI 会跑其中可在 Linux 上执行的子集（见 [`.github/workflows/ci.yml`](.github/workflows/ci.yml)）。**CI 通过不代表可以合并**：涉及审批、凭据、审计的改动还需要人工验收记录。

## 改动契约的流程

`src/bindings.ts` 是 tauri-specta 生成的产物。任何协议面变化都必须按以下顺序，**不允许前端先写死命令名等后端**：

1. 在 `contract.zh-CN.md` 写清新增或修改的 command / 入参 / 返回 / 错误 / 事件
2. 在 Rust 侧定义类型与命令，加参数校验、权限检查和测试
3. `cargo run --bin export_bindings --features export-bindings` 重新生成 `src/bindings.ts`，确认 diff 只含预期变化
4. 更新 mock adapter（`src/lib/runtime/mock.ts` 与 `src/lib/runtime/mock/`）与契约清单测试（`src/lib/runtime/contract.test.ts`）
5. 前端消费新 bindings

破坏性变更要提升契约版本，并同步更新 PRD、`AGENTS.zh-CN.md` 状态表与迁移说明。

## 安全红线（违反即不接受）

完整清单见 `AGENTS.zh-CN.md` §4。最容易踩的几条：

- 不允许裸 `invoke("...")`。只能经过 `src/bindings.ts` 和 `src/lib/runtime/real.ts`
- 不允许任何形式的前端命令执行，包括叫「预览」「试运行」「只读执行」的
- 不允许缓存「已批准」状态用于后续自动执行，每次执行由后端重新校验
- 密码 / 口令 / API Key 必须用非受控输入或 ref，不进入 React state、Zustand 或任何持久化存储
- 不允许 `dangerouslySetInnerHTML` 渲染 AI 文本、工具结果或终端输出
- 不允许削弱 CSP、Tauri capability 或 release 构建的 devtools 限制
- 不允许新增「全部自动批准」「关闭审批」「信任所有命令」类设置

范围授权语义（契约 §9.3）已定稿：命中范围**不弹**原生确认框，但后端仍要全量复算能力集合、目标类别、风险上限、会话代际与 15 分钟 TTL。不要为了体验缩短这条路径。

## 代码风格

- 前端严格 TypeScript，不加 `any` 逃逸；组件只读 store 与 props，不直接 `invoke` 或 `listen`
- 终端字节流不进 Zustand；xterm 自己维护缓冲
- 展示组件不调用 runtime、不读全局 store，只收 props 与回调
- Rust 遵循 `cargo fmt`，`clippy -D warnings` 零告警
- 界面文案中文，代码标识与协议字段英文
- 每个新模块必须实现加载 / 空 / 错误 / 断线四态，不能只做 happy path

## 测试要求

没有对应测试的功能不算完成。至少覆盖行为本身与失败路径，具体清单见 `AGENTS.zh-CN.md` §7。以下场景改动必须补测试：

- 审批决策与 `allowedDecisions` 渲染（高危不出现范围授权按钮）
- 凭据输入提交后 DOM 值清空，storage 与 console 无秘密
- 断线、重连、旧 session 与旧授权失效
- 审计哈希链、密文、篡改检测

## 提交信息

使用 Conventional Commits 前缀，与现有历史一致：

```
feat(hosts): close a live session from the host card
fix(transfer): cancel uploads when a session is retired
docs: record release CSP verification
```

scope 取值参考：`hosts` `terminal` `ai` `approval` `audit` `transfer` `settings` `storage` `ui` `docs` `test` `chore`。

## Pull Request

PR 模板会要求你说明：改了什么、没做什么、怎么验证、剩余风险。请如实填写——**不要用「已完成」「没问题」代替**。

- 一个 PR 只做一件事，不顺带重构无关文件
- 涉及安全语义的改动请在描述里单独标注，方便维护者重点审阅
- 尚未实现的验收项要写进「剩余风险」，不要留空

## 报告问题

- 普通缺陷与功能建议：[新建 Issue](https://github.com/leiming2333/Signet/issues/new/choose)（请选用对应模板）
- 安全漏洞：**不要**开公开 Issue，按 [`SECURITY.zh-CN.md`](SECURITY.zh-CN.md) 走私下上报

## 许可证

提交贡献即表示你同意以 [MIT](LICENSE) 许可证授权你的贡献，并确认你有权这样做。
