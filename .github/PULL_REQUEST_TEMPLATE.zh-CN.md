<!-- 英文版：.github/PULL_REQUEST_TEMPLATE.md -->
<!--
谢谢你的贡献。请如实填写下面每一项。
不要用「已完成」「没问题」代替说明。详见 CONTRIBUTING.zh-CN.md。
-->

## 这个 PR 做了什么

<!-- 一句话概括，必要时补充动机 -->

## 模块与阶段

- 模块：
- 阶段（P1b / P2a / P3 / P4 / P5 …）：

## 改动类型

- [ ] 缺陷修复
- [ ] 新功能
- [ ] 契约变更（已同步修改 `contract.zh-CN.md` 并重新生成 `src/bindings.ts`）
- [ ] 重构（无行为变化）
- [ ] 文档
- [ ] 测试

## 依赖的 command / event / store

<!-- 列出新增或改动的 IPC 面；没有就写「无」 -->

## 本次未实现

<!-- 明确划出边界，避免范围蔓延 -->

## 验证方式

- [ ] `pnpm typecheck`
- [ ] `pnpm test`
- [ ] `cd src-tauri && cargo test --lib`
- [ ] `cd src-tauri && cargo clippy --all-targets -- -D warnings`
- [ ] `cd src-tauri && cargo fmt --check`
- [ ] 手工验收（说明走了哪些 `PRD.zh-CN.md` §11.2 条目）

<!-- 补充说明验证细节，尤其是 mock 全流程与 real 模式差异 -->

## 安全影响

<!--
是否触及以下任一项？有就说明为什么没有削弱安全边界。
- 审批 / allowedDecisions / 范围授权
- 凭据 / 钥匙串 / API Key
- 审计链 / 密钥派生 / 脱敏
- CSP / capability / devtools
- 主机密钥校验
-->

- [ ] 本次改动不影响安全边界
- [ ] 本次改动触及安全边界，说明如下：

## 剩余风险

<!-- 尚未验证的路径、已知限制、需要后续跟进的事。没有就写「无」 -->

## 自查清单

- [ ] 没有裸 `invoke("...")`，只经 `src/bindings.ts` 与 `src/lib/runtime/real.ts`
- [ ] 没有手改 `src/bindings.ts` 的生成部分
- [ ] 秘密没有进入 state / storage / 日志 / URL / 控制台
- [ ] 新增页面或模块实现加载 / 空 / 错误 / 断线四态
- [ ] 新增行为有对应测试，含失败路径
- [ ] 没有修改与本次任务无关的文件
