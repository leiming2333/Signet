# Signet IPC 契约 v2.3

[English](contract.md) · 本文为英文版译文，如有出入以英文版为准。

- 状态：目标契约，Phase 0 基线
- 契约版本：v2.3（v2.3 新增检查更新与打开发布页两个固定目标命令；v2.2 放宽自检候选模型的校验；v2.1 新增 SSH 配置导入预览命令；v2.0 是破坏性变更：移除 2 个命令、新增 6 个命令、改变 `AppSettings.llm` 的形状；v1.1 为语义澄清，v1.2 为生成器落地修订，v1.3 新增模型自检命令，v1.4 新增审计 outcome 过滤，v1.5 新增会话级模型覆盖与模型列表命令，v1.6 新增私钥文件选择命令，v1.7 新增 SFTP 上传命令与进度通道，v1.8 新增 SFTP 目录浏览与下载命令，v1.9 为产品改名）
- 日期：2026-12-17
- 适用版本：Signet 0.3.x / 0.4.x
- 权威来源：`src-tauri` 中的 Rust 类型、命令实现和 tauri-specta 导出结果
- 前端入口：`src/bindings.ts`

这版契约描述目标行为。Rust 侧已注册并交付本契约全部 46 个命令与 3 个事件：主机存储、SSH、终端、SFTP 上传/浏览/下载、审批、审计、AI、设置与软件更新检查均已接真实实现，`src/bindings.ts` 由 tauri-specta 生成。实现状态与阶段记录见 §14。

### 变更记录

**v2.3（2026-12-17，兼容修订。新增 2 个固定目标命令与 2 个类型，未新增事件、错误码或修改既有命令字段）**

设置页新增「软件更新」面板：检查 GitHub 上 `leiming2333/Signet` 的最新正式发布，并在发现新版本时展示版本号与发布说明，由用户手动打开发布页下载安装。本次只做检查与打开固定页面，**不下载、不安装、不自动更新**。

1. §6.1 新增 `app_check_update`（无入参，返回 `AppUpdateInfo`）与 `app_open_release_page`（无入参，返回 `void`）。命令数 44 → 46。
2. §5.7 新增 `AppUpdateStatus`（`upToDate` / `updateAvailable` / `noRelease`）与 `AppUpdateInfo`（`currentVersion`、`status`、`latestVersion`、`releaseName`、`releaseNotes`、`publishedAt`）。
3. §6.9 规定语义：仓库、API 地址与发布页地址都是 Rust 常量，webview 不能传入 URL；请求不携带凭据、不跟随重定向、响应体有上限、总超时 10 秒；草稿和预发布版本不视为可用更新；发布说明是纯文本（去除控制字符、截断到 4000 字符），前端只按文本渲染。
4. 不新增错误码：网络失败、GitHub 非 2xx 或载荷不可解析返回 `unavailable`（可重试）；超时返回 `timeout`（可重试）；检查失败不会伪造「已是最新」。打开浏览器失败同样返回 `unavailable`。
5. `app_check_update` 只读，不写设置、数据库或审计，也不产生任何提议或审批；`app_open_release_page` 只打开固定发布页，不接受参数。

**v2.2（2026-12-17，兼容修订。放宽 `settings_test_llm` 的候选模型校验，未新增或修改命令、事件、错误码或字段）**

设置页的模型添加改为「先自检、通过才入库」：模型只能来自 `settings_list_models` 的发现结果，导入前逐个自检，通过的才写入清单。v2.0 第 4 条要求自检候选必须已在清单中，使「导入前验证」无法实现，本次放宽这一条。

1. §6.6：`settings_test_llm` 的非空 `model` 只做模型名格式校验（1–128 字符、无控制字符），**不再要求已在该供应商的已保存清单中**；未给候选时的回落规则不变（默认模型 → 唯一模型 → `providerNotConfigured`）。
2. `ai_send_message` 不变：运行仍然只接受已保存清单中的模型，未保存的模型永远不会被发送。自检只发一次固定提示的最小请求，不写对话、审计或设置，因此放宽不会让未验证的模型变得可运行。
3. 不新增错误码：候选名格式不合法仍是 `invalidArgument`（`field: "model"`）。
4. §5.5：`settings_list_models` 返回 `source: "unavailable"` 时，前端必须说明无法枚举模型，不得声称「该 provider 没有模型」；设置页不再提供手动输入模型名的入口。

**v2.1（2026-12-17，兼容修订。新增 1 个只读命令和 3 个类型，未修改既有命令、事件、错误码集合或字段）**

1. §6.1 新增 `hosts_import_ssh_config`（无入参，返回 `SshConfigImportPreview`）。命令数 43 → 44。
2. §5.1 新增 `SshConfigImportPreview`、`SshConfigImportEntry`、`SshConfigWarning`。
3. §6.2 规定语义：只读固定路径 `~/.ssh/config`；`Include` 只允许 `~/.ssh` 子树、深度 ≤ 4、文件数 ≤ 16；不读取私钥内容；文件不存在返回 `found: false` 而不是错误；只产生预览，不写数据库、不建立连接。
4. 不新增错误码：主文件读取失败复用 `internal`；单条畸形行、Include 越界、`Match` 等以 `SshConfigWarning` 表达，不阻断整份预览。
5. 前端导入时仍逐条调用既有 `hosts_create`，因此标签冲突、字段校验和凭据规则不变；导入不包含密码、口令或任何凭据。

**v2.0（2026-12-07，破坏性变更。移除 2 个命令、新增 6 个命令、改变 `AppSettings.llm` 的形状；未新增事件或错误码）**

单一「provider / baseUrl / model」设置无法表达多供应商与每供应商模型清单，模型名也只能手填。v2.0 把模型配置拆成三部分：**供应商**（地址、协议、密钥）、**模型清单**（用户管理的可运行模型）、**默认选择**（供应商 + 模型）。

1. §6.1 移除 `settings_set_api_key` 与 `settings_clear_api_key`，新增 `settings_create_provider`（`input`）、`settings_update_provider`（`providerId`、`input`）、`settings_delete_provider`（`providerId`）、`settings_set_provider_api_key`（`providerId`、`apiKey`）、`settings_clear_provider_api_key`（`providerId`）、`settings_update_provider_models`（`providerId`、`models`）。命令数 39 → 43。
2. §5.5 `AppSettings.llm` 改由 `LlmSettings` 表达：`providers`、`defaultProviderId`、`defaultModel`。原 `LlmProvider` 枚举更名为 `LlmProviderKind`（`openaiCompatible` / `ollama`），`LlmProvider` 现在是保存的供应商记录。`LlmSettingsInput` 由 `LlmProviderInput` 与 `LlmDefaultInput` 取代。
3. `settings_update_llm` 只写默认选择（`defaultProviderId` + `defaultModel`），两者必须属于同一供应商且模型已在该供应商的清单中；它不再修改地址或协议。
4. `ai_send_message` 新增可选 `providerId`，与可选 `model` 成对使用；只给 `providerId` 不给 `model` 返回 `invalidArgument`。`settings_test_llm` 与 `settings_list_models` 都新增 `providerId`；自检的候选模型必须已在清单中，模型发现结果不自动导入。
5. 存储 schema v4：新增 `llm_providers` 与 `llm_provider_models` 两张表。v3 的单组设置一次性迁移为一个供应商 + 单模型清单；旧钥匙串账户 `llm-api-key-v1` 由该供应商继续使用，新供应商使用 `llm-api-key-v2-{providerId}`。密钥本身不读取、不复制。
6. 每个供应商的 API Key 与保存时的 `baseUrl` 绑定；修改协议或地址会清除绑定，`apiKeyConfigured` 变为 `false`，必须重新提交。删除供应商会同时删除其模型清单与钥匙串条目。
7. 硬性上限：供应商 20 个、每个模型清单 500 项、模型名 128 字符、名称 64 字符、`baseUrl` 2048 字符、API Key 4096 字符。模型清单去重、排序后存储；只有清单中的模型可以被发送或自检。

为什么是破坏性变更：`AppSettings.llm` 的字段形状改变，且两个命令被移除。前端必须使用重新生成的 bindings；旧前端无法与 v2.0 后端通信。

**v1.9（2026-12-06，产品改名，未修改任何命令、入参、返回、事件或错误码）**

产品从 `SSHAI` 更名为 **Signet**，包标识（Tauri identifier）从 `com.sshai.app` 改为 `com.signet.app`。这改的是**地址**，不是协议。

- 应用数据目录随 identifier 变为 `%APPDATA%\com.signet.app`，数据库文件从 `sshai.db` 改名为 `signet.db`；`audit.head` 文件名不变。
- 系统钥匙串服务名变为 `com.signet.app`，账户名不变（`audit-master-v1` / `llm-api-key-v1` / `host-credential-v1-{hostId}`）。
- 启动时执行一次性迁移（`src-tauri/src/migration.rs`）：**复制**旧目录的 `sshai.db` 与 `audit.head`，并把旧服务名下的钥匙串条目复制到新服务名下。旧数据与旧条目**一律保留不删**，失败时可回退到旧版本。
- 数据库迁移失败会中止启动（不允许在空库上继续，否则表现为数据丢失）；钥匙串迁移失败只报告，审计随之失败关闭。
- **以下内容冻结，改名不得触碰**，否则已有审计链立即无法校验：HKDF `info`（`sshai-audit-chain-v1` / `sshai-audit-command-v1`）、哈希链域分隔符（`sshai-audit-v1`）、锚点 HMAC 域分隔符（`sshai-audit-head-v1`）。它们是**磁盘格式的一部分**，不是品牌。`POLICY_VERSION`（现为 `sshai-policy-p2b-2`）的 `sshai` 前缀同样冻结，但版本号本身随规则表 bump（§14.29）：它是「按哪套规则表判断」的标签，不是格式常量。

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

1. `src/bindings.ts` 不再是手写预览，改由 tauri-specta 2.0.0-rc.29 / specta rc.28 生成，文件头为生成器标记。重新生成命令：`cargo run --bin export_bindings --features export-bindings`（工作目录 `src-tauri`）。禁止手改。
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

**v1.4（2026-12-04，兼容修订。新增一个可选查询字段，未修改既有命令、事件、错误码集合或其他字段）**

1. §5.5：`AuditQuery` 新增可选 `outcome`，按 `AuditOutcome` 精确过滤，与 `kind` / `hostId` / `sessionId` / 时间范围叠加取交集；cursor 的指纹因此包含 `outcome`。
2. 该改动覆盖 PRD §5.7「按决策过滤」：审计列表的「决策」就是记录的 `outcome`，不单独引入 `decision` 过滤（`decision` 只有审批类记录才有，覆盖面不如 `outcome`）。
3. `export_bindings` 的 diff 只有 `AuditQuery` 一处。

**v1.5（2026-12-04，兼容修订。新增一个命令和一个可选入参，未修改既有命令名、事件、错误码集合或已有类型字段）**

1. §6.1 新增 `settings_list_models`（无入参，返回 `LlmModelCatalog`）。它用**已保存**的配置向 provider 查询可用模型，解决「模型名只能手填、拼错要等发送时才失败」。命令数 30 → 31。
2. `ai_send_message` 新增可选 `model`：只影响该 run，不写回设置。设置页的模型成为默认值，对话面板可临时覆盖。模型名走与 `settings_update_llm` 相同的校验（非空、≤128 字符、无控制字符），失败返回 `invalidArgument` 且带 `field: "model"`。
3. §5.5 新增 `LlmModelCatalog`：`models`（模型名数组，按名称排序、去重）与 `source`（`provider` 表示真实查询成功，`unavailable` 表示查询失败需回退到自由输入）。
4. `settings_test_llm` 新增可选 `model`：允许在保存前验证一个候选模型名，仍不写对话、不写审计、不落盘。

为什么这样设计：模型选择有三个层次，契约必须能区分。「默认模型」是设置（已有 `settings_update_llm`）；「本次对话用哪个」是 run 参数（新增可选 `model`）；「有哪些可选」是查询（新增 `settings_list_models`）。把三者混成一次写设置，会让临时切换污染全局配置，也会让「试一下这个模型行不行」变成一次持久化副作用。

**v1.6（2026-12-05，兼容修订。新增一个命令，未修改既有命令、事件、错误码集合或已有类型字段）**

1. §6.1 新增 `hosts_pick_key_file`（无入参，返回 `string | null`）：打开原生文件选择框，只返回用户选中的**路径字符串**；取消返回 `null`，不是错误。命令数 31 → 32。
2. 该命令**不读文件**：不打开、不读取、不哈希、不校验内容，也不返回大小、权限或任何字节信息。`keyPath` 仍是 §5.1 的元数据，私钥内容与口令继续只走 `hosts_credentials_set`。
3. 不新增错误码：选择框打不开复用 §4.4 的 `unavailable`（可重试）；取消不是错误，不返回 `cancelled`。
4. 前端仍允许手动填写路径；选择框只是减少手输错误，不构成 `keyPath` 的唯一来源。

**v1.7（2026-12-05，兼容修订。新增 3 个命令、1 个通道、3 个错误码、1 个审计类型和 1 个审计结果，未修改既有命令名、事件名或已有类型字段）**

1. §6.1 新增 `transfer_pick_local_file`（无入参，返回 `LocalFileSelection | null`）、`upload_start`（`sessionId`、`localToken`、`remotePath`、`overwrite`、`progress` 通道）和 `upload_cancel`（`transferId`）。命令数 32 → 35。
2. §5.6 新增 `LocalFileSelection`、`UploadInfo`、`UploadEvent`、`UploadOutcome` 类型；§8.3 新增上传进度通道语义。
3. §4.2 新增错误码 `sftpUnavailable`、`remotePathDenied`（均不可重试）与 `transferBusy`（可重试）。错误码总数 42 → 45。
4. §10.1 新增「人工发起的文件传输」审计记录点，§5.5 的 `AuditKind` 增加 `fileTransfer`，`AuditOutcome` 增加 `transferred`。

**为什么 `upload_start` 不接收本地路径，而接收选择令牌**：webview 是不可信的（§2.1）。如果 `upload_start` 直接接收本地路径，被控制的 webview 就能把本机任意文件传到任意远端主机，这是一个原本不存在的读取能力。因此本地路径只能来自原生选择框，后端把路径留在 Rust 侧，只发一个短期、单机专用的不透明令牌；`upload_start` 只接受这个令牌。令牌不携带路径信息，前端无法伪造出「另一个文件」。

**为什么不要求逐次审批**：这次的上传由人在 UI 里主动发起，与「AI 提议 → 审批 → 执行」不是同一条通道，性质上等同人工终端输入（PRD §7 SEC-14）。它仍然会写审计，但审计写入是 best effort，不会因为没有审计密钥就阻止人工传输；这与 AI 执行路径的失败关闭策略不同，两条路径不可混用。

**为什么默认不覆盖**：远端已存在同名文件时默认返回 `conflict`，必须由用户显式勾选「覆盖」才会截断写入。这是防止「点错目录把线上配置清空」的最低要求。

**v1.8（2026-12-06，兼容修订。新增 4 个命令、1 个通道和 7 个类型，未修改既有命令名、事件名、错误码集合或已有类型字段）**

1. §6.1 新增 `remote_list_dir`（`sessionId`、`path`）、`transfer_pick_save_path`（`suggestedName`）、`download_start`（`sessionId`、`remotePath`、`saveToken`、`progress` 通道）和 `download_cancel`（`transferId`）。命令数 35 → 39。
2. §5.6 新增 `RemoteDirEntry`、`RemoteDirListing`、`RemoteEntryKind`、`LocalSaveSelection`、`DownloadInfo`、`DownloadEvent`、`DownloadOutcome` 类型；§8.3 增加下载进度通道语义。
3. 不新增错误码：目录不存在、无权限或不是目录统一走 `remotePathDenied`；下载与上传共用一个会话传输槽，冲突仍返回 `transferBusy`。
4. §10.1 的文件传输审计同时覆盖下载；命令文本方向不同，其余字段与上传一致。

**为什么下载也要令牌**：保存对话框返回的本地路径同样只留在 Rust 侧。若 `download_start` 直接接收本地路径，被控制的 webview 就能把远端文件写到本机任意位置（覆盖配置、启动目录等）。令牌由后端在原生保存框关闭后生成，前端只能把它交回给同一个会话的一次下载。

**为什么写入临时文件**：下载失败或取消时直接截断目标文件会破坏用户已有文件。后端先写同目录的隐藏临时文件，成功后再替换目标；取消或失败删除临时文件，目标文件保持原样。保存框已经替用户完成了「是否覆盖」的确认，后端不再弹第二个框。

**为什么目录浏览不产生审批或审计**：浏览是人手动发起的只读动作，性质等同在终端里执行 `ls`，不经过 AI 工具循环，也不产生 `CommandProposal`。它不返回文件内容，只返回名称、类型、大小与修改时间。

## 1. 契约地位与变更规则

1. Rust 类型和命令实现是唯一权威。`contract.zh-CN.md` 说明语义，`src/bindings.ts` 说明 TypeScript 形状。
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

- 操作系统或 Signet 二进制被攻破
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
- 除 `CredentialInput`、`settings_set_provider_api_key` 的参数外，任何请求、响应、事件都不得携带秘密。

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
| 审计分页 | limit 1–200，默认 50（以 §10 的 `audit_list` 为准；两处必须一致） |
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
| `sftpUnavailable` | 远端拒绝 SFTP 子系统 | 否 | 提示该主机不支持文件传输 |
| `remotePathDenied` | 远端拒绝访问该路径（权限、不存在或类型不符） | 否 | 检查远端目录权限与路径 |
| `transferBusy` | 该会话已有进行中的文件传输（上传或下载） | 是 | 等待当前传输结束或先取消 |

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
- `SshConfigImportPreview`（v2.1）：`found`（`~/.ssh/config` 是否存在）、`path`（只回显路径）、`entries`、`warnings`（文件级）。文件不存在是空态，不是错误。
- `SshConfigImportEntry`（v2.1）：`alias`、`host`、`port`、`username`（缺省 `User` 时回退本机登录名，无法解析为 `null`）、`authKind`、`keyPath`（只回传路径，不读取文件）、`source`、`line`、`suggestedLabel`（已对现有标签去重）、`existingHostId`（同一 `host + port + username` 已存在时返回其 id）、`warnings`。不含任何密钥材料或凭据。
- `SshConfigWarning`（v2.1）：`missingUserDefaulted`、`userUnresolved`、`matchIgnored`、`includeOutsideSshDir`、`includeNotFound`、`includeUnreadable`、`includeUnsupportedPattern`、`includeDepthExceeded`、`includeLimitExceeded`、`multipleIdentityFiles`、`proxyJumpUnsupported`、`malformedLine`。枚举而不是自由文本，前端才能稳定映射文案。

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
- 代价：在其它客户端已信任的主机，首次在 Signet 连接时仍会要求一次确认。导入现有 `known_hosts` 不在 MVP 范围内。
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
- `AuditQuery`：可选过滤 `hostId`、`sessionId`、`kind`、`outcome`、`from`、`to`、`cursor`、`limit`。
- `AuditPage`：`entries` 和 `nextCursor`，按 `seq` 倒序。
- `AuditVerification`：`valid`、`checkedEntries`、`firstBrokenSeq`、`keyAvailable`、`checkedAt`。`valid` 只有在链完整、密文完整、密钥可用且截断锚点一致时才为 `true`；`firstBrokenSeq` 可以指向一个已不存在的序号（尾部被删除时）。
- `AppSettings`：`llm`、`policyVersion`、`auditKeyStatus`。`llm` 是下面的 `LlmSettings`。
- `LlmProviderKind`（v2.0）：`openaiCompatible` 或 `ollama`。v1 里这个枚举叫 `LlmProvider`；现在 `LlmProvider` 指保存的供应商记录。
- `LlmProvider`（v2.0）：`providerId`、`label`、`kind`、`baseUrl`、`apiKeyConfigured`、`models`、`createdAt`、`updatedAt`。`models` 是该供应商已保存的模型清单，已去重、按名称排序、最多 500 项。`apiKeyConfigured` 只在「钥匙串里有密钥」且「端点与保存密钥时一致」时为 `true`。该类型永远不含密钥。
- `LlmSettings`（v2.0）：`providers`、`defaultProviderId`（没有供应商时为 `null`）、`defaultModel`（未设置时为空字符串）。默认模型必须属于 `defaultProviderId` 指向的供应商；删除该供应商会清空默认选择。
- `LlmProviderInput`（v2.0）：`label`、`kind`、`baseUrl`。不含 API Key；额外字段被拒绝，防止把该命令变成写密钥的入口。
- `LlmDefaultInput`（v2.0）：`defaultProviderId`、`defaultModel`。不含 API Key。
- `LlmTestResult`：模型连通性自检结果。`latencyMs` 是一次最小请求的往返耗时（毫秒）；`replyPreview` 是模型回复经后端脱敏后的预览，最多 200 字节，不含提示词、地址或密钥。
- `LlmModelCatalog`：`models` 与 `source`。`models` 是 provider 报告的模型名，已去重并按名称排序，最多 500 项，每项不超过 128 字符；`source` 为 `provider`（真实查询成功）或 `unavailable`（查询失败，前端必须提示无法枚举模型，不得声称「该 provider 没有模型」）。`models` **不是**可运行列表：只有用户显式保存到某供应商的清单后，模型才能被发送；自检可以对尚未保存的候选名发起（v2.2），以便导入前验证。

### 5.6 文件传输（上传、浏览与下载）

- `LocalFileSelection`：`localToken`、`fileName`、`sizeBytes`。`fileName` 只是选择框返回的**基名**，用于界面显示；`localToken` 是后端生成的不透明字符串，前端不得解析、拼接或跨会话复用。该类型**不含**本地绝对路径，也不含任何文件内容。
- `UploadInfo`：`transferId`、`sessionId`、`remotePath`、`fileName`、`sizeBytes`、`startedAt`。`remotePath` 是提交时接受的路径，可能仍带 `~/` 前缀；`started` 事件携带服务器解析后的规范化路径。
- `UploadOutcome`：`completed`、`cancelled`、`failed` 三选一。
- `UploadEvent`：带 `transferId`、`seq`、`at` 的判别联合，`type` 为 `started`、`progress`、`finished`。
  - `started`：`remotePath`、`sizeBytes`。每个上传的第一条，`seq` 从 1 开始；`remotePath` 已按服务器家目录解析。
  - `progress`：`transferredBytes`。单调不减的累计值，不按块回放。
  - `finished`：`outcome`、`transferredBytes`、`error`（失败时的 `CommandError`，其余为 `null`）。每个上传最后一条，必须且只能出现一次。
- `RemoteEntryKind`（v1.8）：`file`、`directory`、`symlink`、`other`。符号链接按服务器返回的类型标记，不递归解析目标。
- `RemoteDirEntry`（v1.8）：`name`、`path`、`kind`、`sizeBytes`（目录为 `null`）、`modifiedAt`（服务器未提供时为 `null`）。`path` 是后端拼接并规范化后的绝对路径，前端不需要自己做远端路径拼接。
- `RemoteDirListing`（v1.8）：`sessionId`、`path`（规范化后的目录绝对路径）、`parentPath`（根目录为 `null`）、`entries`、`truncated`。`entries` 按目录优先、名称不区分大小写排序；最多 2000 项，超出时 `truncated` 为 `true`。不返回 `.` 或 `..`。
- `LocalSaveSelection`（v1.8）：`saveToken`、`fileName`。`saveToken` 与上传令牌同规则：后端生成、不透明、10 分钟、单次消费；**不含本地绝对路径**。`fileName` 是用户在保存框中最终确认的基名，仅用于显示和审计。
- `DownloadInfo`（v1.8）：`transferId`、`sessionId`、`remotePath`、`fileName`、`startedAt`。远端文件大小在 `started` 事件中给出，命令返回时尚未读取远端元数据。
- `DownloadOutcome`（v1.8）：`completed`、`cancelled`、`failed` 三选一。
- `DownloadEvent`（v1.8）：与 `UploadEvent` 同形的判别联合，`type` 为 `started`、`progress`、`finished`。
  - `started`：`remotePath`、`sizeBytes`。每个下载的第一条，`seq` 从 1 开始；`remotePath` 已按服务器家目录解析，`sizeBytes` 来自服务器 `stat`。
  - `progress`：`transferredBytes`。已写入本地临时文件的累计字节数，单调不减。
  - `finished`：`outcome`、`transferredBytes`、`error`。每个下载最后一条，必须且只能出现一次。

规则：

- 上传与下载绑定 `sessionId`：会话关闭、重连、断线时后端取消该会话的进行中传输，并以 `finished(cancelled)` 收尾；如果传输在取消生效前已经失败，则以实际失败结果收尾。旧会话的 `transferId` 不可复用。
- 一个会话同一时间最多一个文件传输（上传或下载合计）；第二个并发请求返回 `transferBusy`，不排队。
- 进度事件的 `seq` 在同一 `transferId` 内连续递增；`finished` 之后不再发送该传输的事件。
- 进度通道只传字节计数与结果，不传文件内容、本地路径或远端主机凭据。
- 上传：远端已存在目标且 `overwrite` 为 `false` 时返回 `conflict`，不创建、不截断。
- 上传取消与失败都可能留下远端半成品文件；后端**不自动删除**它（删除是另一个能力，见 §11）。界面必须明确告知这一点。
- 下载：后端先写目标同目录的隐藏临时文件，成功后才替换目标；取消或失败删除临时文件，目标文件保持原样。保存框负责「是否覆盖已有本地文件」的确认，后端不再弹第二个框。
- 下载启动时以服务器 `stat` 为准：路径不存在、权限不足或不是普通文件返回 `remotePathDenied`；符号链接按目标文件处理。
- 目录浏览是只读动作：不产生 `CommandProposal`、审批或审计记录，也不返回文件内容。路径必须是绝对路径、`/` 或 `~/` 开头；由服务器 `realpath` 规范化后再列出。

### 5.7 软件更新（v2.3）

- `AppUpdateStatus`：`upToDate`（没有更新的正式发布）、`updateAvailable`（GitHub 最新正式发布版本号高于当前构建）、`noRelease`（仓库没有已发布的正式版本，或最新条目是草稿/预发布）。
- `AppUpdateInfo`：`currentVersion`（运行中构建的版本，来自编译期包版本）、`status`、`latestVersion`（最新版本号，去掉前导 `v`；无发布时为 `null`）、`releaseName`（发布标题，最多 200 字符，缺失时回退为版本号）、`releaseNotes`（发布正文纯文本，最多 4000 字符，空时为 `null`）、`publishedAt`（GitHub 报告的发布时间，缺失时为 `null`）。该类型不含下载地址、安装包路径或任何可执行内容。

规则：

- 只查询固定仓库 `leiming2333/Signet` 的最新正式发布；仓库、API 地址与发布页地址都是 Rust 常量，**不接受调用方参数**。
- 版本号按数字 `major.minor.patch` 比较，忽略前导 `v`、预发布后缀与构建元数据；标签不是合法版本号时返回 `unavailable`，不猜测结果。当前版本不低于最新版本时 `status` 为 `upToDate`。
- 检查失败返回 `unavailable` 或 `timeout`，前端必须显示失败而非「已是最新」。
- 不下载安装包、不写入磁盘、不写设置或审计、不创建会话或提议。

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
| `hosts_pick_key_file` | — | `string \| null` | `unavailable` | P1 |
| `hosts_import_ssh_config` | — | `SshConfigImportPreview` | `internal` | v2.1 |
| `transfer_pick_local_file` | — | `LocalFileSelection \| null` | `unavailable` | P4 |
| `upload_start` | `sessionId`, `localToken`, `remotePath`, `overwrite`, `progress` | `UploadInfo` | `invalidArgument`, `notConnected`, `transferBusy`, `sftpUnavailable`, `remotePathDenied`, `conflict` | P4 |
| `upload_cancel` | `transferId` | `void` | — | P4 |
| `remote_list_dir` | `sessionId`, `path` | `RemoteDirListing` | `invalidArgument`, `notConnected`, `sftpUnavailable`, `remotePathDenied` | P5 |
| `transfer_pick_save_path` | `suggestedName` | `LocalSaveSelection \| null` | `invalidArgument`, `unavailable` | P5 |
| `download_start` | `sessionId`, `remotePath`, `saveToken`, `progress` | `DownloadInfo` | `invalidArgument`, `notConnected`, `transferBusy`, `sftpUnavailable`, `remotePathDenied` | P5 |
| `download_cancel` | `transferId` | `void` | — | P5 |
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
| `ai_send_message` | `sessionId`, `text`, `onEvent`, `providerId`, `model` | `AiRunHandle` | `invalidArgument`, `notFound`, `runBusy`, `providerNotConfigured`, `providerAuthFailed`, `providerRateLimited`, `contextTooLarge`, `credentialStoreUnavailable` | P3 |
| `ai_cancel_run` | `runId` | `void` | `runNotFound` | P3 |
| `approval_decide` | `proposalId`, `decision` | `ApprovalResult` | `approvalNotFound`, `approvalExpired`, `approvalAlreadyDecided`, `decisionNotAllowed`, `scopeNotAllowed`, `policyDenied`, `commandChanged`, `unavailable` | P2 |
| `audit_list` | `query` | `AuditPage` | `invalidArgument`, `auditUnavailable` | P2 |
| `audit_get` | `entryId` | `AuditEntry` | `notFound`, `auditUnavailable` | P2 |
| `audit_verify` | — | `AuditVerification` | `auditUnavailable` | P2 |
| `settings_get` | — | `AppSettings` | `internal`, `credentialStoreUnavailable` | P1 |
| `settings_create_provider` | `input` | `AppSettings` | `invalidArgument`, `conflict`, `credentialStoreUnavailable`, `internal` | v2.0 |
| `settings_update_provider` | `providerId`, `input` | `AppSettings` | `invalidArgument`, `notFound`, `conflict`, `credentialStoreUnavailable`, `internal` | v2.0 |
| `settings_delete_provider` | `providerId` | `AppSettings` | `notFound`, `credentialStoreUnavailable`, `internal` | v2.0 |
| `settings_set_provider_api_key` | `providerId`, `apiKey` | `AppSettings` | `invalidArgument`, `notFound`, `credentialStoreUnavailable`, `internal` | v2.0 |
| `settings_clear_provider_api_key` | `providerId` | `AppSettings` | `notFound`, `credentialStoreUnavailable`, `internal` | v2.0 |
| `settings_update_provider_models` | `providerId`, `models` | `AppSettings` | `invalidArgument`, `notFound`, `credentialStoreUnavailable`, `internal` | v2.0 |
| `settings_update_llm` | `input` | `AppSettings` | `invalidArgument`, `notFound`, `credentialStoreUnavailable`, `internal` | P3 |
| `settings_test_llm` | `providerId`, `model` | `LlmTestResult` | `invalidArgument`, `notFound`, `providerNotConfigured`, `credentialStoreUnavailable`, `providerAuthFailed`, `providerRateLimited`, `providerUnavailable`, `contextTooLarge`, `modelRefused`, `timeout` | P3 |
| `settings_list_models` | `providerId` | `LlmModelCatalog` | `notFound`, `providerNotConfigured`, `credentialStoreUnavailable`, `providerAuthFailed`, `providerRateLimited`, `providerUnavailable`, `timeout` | P3 |
| `app_check_update` | — | `AppUpdateInfo` | `unavailable`, `timeout` | v2.3 |
| `app_open_release_page` | — | `void` | `unavailable` | v2.3 |

### 6.2 主机命令语义

- `hosts_create` 和 `hosts_update` 只保存元数据。密码、口令和 API Key 不走这两个命令。
- `hosts_update` 修改 `authKind` 或 `keyPath` 时，后端清除旧凭据；只改 label、host、port、username 时保留凭据。
- `hosts_credentials_set` 的 `credential.type` 必须和主机的 `authKind` 匹配：`password` 主机只接受密码，`privateKey` 主机只接受口令。
- `hosts_delete` 不接受 `force` 参数。活动会话必须先断开。
- `hosts_list` 的连接状态来自当前进程的会话表，不读历史状态。
- `hosts_pick_key_file` **打不开**选择框时返回 `unavailable`，而不是当作「用户取消」返回 `null`。区分依据：原生对话框在有用户交互时至少需要数百毫秒；若它在极短时间内就以空结果返回，说明对话框根本没有显示（Windows 上常见原因是所在线程的 COM 单元未初始化，或对话框没有父窗口而开在应用窗口后面）。用户真正点「取消」仍返回 `null`，不是错误。
- `hosts_import_ssh_config` 只读固定路径 `~/.ssh/config`，**不接受调用方传入路径**，避免 webview 借命令读取任意文件。文件不存在返回 `found: false`；主文件读取失败返回 `internal`，不把系统错误原文带进 webview。
  - `Include` 只允许 `~/.ssh` 子树（含符号链接解析后的真实路径），深度 ≤ 4、文件数 ≤ 16；越界、缺失、通配符或 `~user` 以 `SshConfigWarning` 表达并跳过，不阻断整份预览。
  - 只解析 `Host` / `HostName` / `Port` / `User` / `IdentityFile` / `ProxyJump` / `ProxyCommand` 的存在性；`Match` 块忽略并警告。`*` / `?` 参与默认值匹配，但只有不含通配符的 `Host` 才生成候选。
  - `IdentityFile` 只回传展开后的路径，永不打开或读取文件；多把密钥取第一把并警告。没有 `IdentityFile` 时 `authKind` 为 `password`。
  - `username` 缺省时回退本机登录用户名并警告；无法解析时为 `null`，该候选不能直接导入。
  - 命令只生成预览：不写数据库、不建连接、不写审计、不碰钥匙串。前端逐条调用 `hosts_create` 完成导入，标签冲突与凭据规则沿用既有命令。

### 6.3 会话与终端命令语义

- `session_connect` 只建立 SSH 连接，不打开 PTY。连接超时 20 秒。
- `session_connect` 对同一主机是幂等的：已有活动会话时返回既有 `SessionInfo`，不新建传输连接；同一主机正在连接时返回 `sessionBusy`。每个主机最多一条 SSH 传输连接，AI 工具、PTY 和 SFTP 共用它。
- `session_resolve_host_key` 只处理当前挑战，不能跳过主机密钥校验。
- `session_close` 幂等：会话不存在时也返回成功。
- `terminal_attach` 在已连接的 SSH 会话上打开 PTY，终端类型 `xterm-256color`。一个会话同时只能有一个 PTY attachment。
- `terminal_attach` 的 `output` 是本次 attachment 专用的通道。通道断开或 `terminal_detach` 后，后端停止读取并关闭 shell，但保留 SSH 会话供 AI 工具使用。
- `terminal_write` 只接受人类键入或粘贴的文本，不做命令解析，不执行命令。后端按 UTF-8 字节数校验 64 KiB 上限。
- **`terminal_write` 是明确的信任边界，不是遗漏**：它是「人在键盘上打字」这条通道，因此**不产生提议、不弹原生确认、不写 proposal / approval / execution 审计**。这意味着——与 AI 工具执行路径不同——被攻陷的 webview 可以在已 attach 的会话上以用户权限发送任意字节，并且事后只能从 `connection` 记录推断会话活跃期。这是所有 SSH 客户端的共同前提（终端就是输入通道），本项目选择保留它，代价是「webview 不可信」这条假设在终端通道上不成立。若需要更强的保证，应作为独立变更引入终端输入的轻量人因门槛或 `terminalInput` 审计（只记长度与哈希、不记内容），不要把它当成可以悄悄补上的缺省项。
- 前端在转发 xterm `onData` 前，对含换行或超过 4 KiB 的单次输入要求二次确认；确认前不写入 PTY。这是人工输入路径的防误触，不是命令策略，也不改变后端只做长度校验的边界。
- `terminal_resize` 只调整 PTY 尺寸；后端对 cols/rows 做下限和上限 clamp。
- `terminal_ack` 的 `bytes` 是累计确认字节数。后端把大于已发送量的值截断到已发送量；旧 ack 不报错。
- 终端输出不重放。重新 attach 后只显示新输出，前端负责提示“终端已重新连接”。
- 前端不订阅 xterm 标题事件、不加载链接 addon、不实现 OSC 52；终端输出不能改变应用 UI、打开链接或写入剪贴板。
- 终端复制只响应用户快捷键（Ctrl+Shift+C、Cmd+C 或 Ctrl+Insert）和 xterm 中的人工选择；Ctrl+C 保持为远端 SIGINT。剪贴板写入失败不影响终端输入。

### 6.4 AI 命令语义

- 一个会话同一时间只能有一个 AI run。重复发送返回 `runBusy`。
- `ai_send_message` 先校验会话、模型配置和文本长度，再返回 `AiRunHandle`；模型请求在后台运行，事件通过 `onEvent` 通道发送。
- 模型选择是 `providerId` + `model` 一对（v2.0）：两者都省略时使用保存的默认选择；只给 `providerId` 返回 `invalidArgument`（`field: "model"`）；只给 `model` 时使用默认供应商。模型必须在该供应商的已保存清单中，否则返回 `invalidArgument`（`field: "model"`）。同一 run 的所有模型轮次（含工具调用后的续轮）使用同一对供应商与模型；地址、协议与密钥在每次调用时从设置和钥匙串重新读取，不缓存。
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
- `baseUrl` 只接受 `http://` 或 `https://`。非本机地址必须用 HTTPS；URL 里不能带用户名、密码或查询串中的密钥。该规则对创建、修改供应商以及每次运行前的复算都生效。
- `settings_create_provider` 校验名称（1–64 字符、无控制字符、不区分大小写唯一）与 `baseUrl`，并限制最多 20 个供应商。新供应商**不会**自动成为默认：默认选择只能由 `settings_update_llm` 显式修改，避免新地址悄悄接管可用配置。
- `settings_update_provider` 修改名称、协议或地址。协议或地址变化会清除该供应商的密钥端点绑定（钥匙串条目保留但不再可用），`apiKeyConfigured` 变为 `false`，必须重新提交密钥。
- `settings_delete_provider` 删除供应商、其模型清单（外键级联）和钥匙串中的 API Key。钥匙串删除失败时整个删除失败：留下一个「供应商已不存在、密钥无法再清除」的条目比拒绝删除更糟。若被删除的是默认供应商，默认选择一并清空。
- `settings_set_provider_api_key` 只写该供应商的钥匙串账户，并把当时的 `baseUrl` 记录为绑定；返回值只带 `apiKeyConfigured: true`。任何日志、错误、事件或返回值都不能回显密钥。若端点绑定写入失败，刚写入的密钥会被删除，避免出现没有绑定的可用密钥。
- `settings_clear_provider_api_key` 幂等：没有密钥也返回成功，并清除端点绑定。
- `settings_update_provider_models` 用提交的数组**整体替换**该供应商的模型清单：去空白、丢弃不可用名称、去重、按名称排序、最多 500 项。若被替换的是当前默认模型且新清单不包含它，命令返回 `invalidArgument`（`field: "models"`），不写入任何内容——否则会留下一个无法发送的默认模型。清单为空是允许的，但该供应商随之不可用于发送，未给候选模型的自检也会返回 `providerNotConfigured`。
- **只有已保存清单中的模型可运行**：`ai_send_message` 按清单校验模型名。模型发现（`settings_list_models`）的结果不会自动变成可运行项，必须由用户显式保存。`settings_test_llm` 的显式候选不要求已在清单中（v2.2），但自检不写任何设置，自检通过也不会让模型变成可运行。
- `settings_update_llm` 只设置默认选择：`defaultProviderId` 必须存在，`defaultModel` 必须已在该供应商的清单中，两者不匹配返回 `invalidArgument`。它不再接受 `baseUrl` 或 `kind`。
- `settings_test_llm` 使用**已保存**的供应商配置，不读取前端表单值；未保存的修改必须先保存再自检。`providerId` 必填。`model` 为 `null` 或空字符串时：若该供应商是默认供应商且有默认模型，用默认模型；否则若它只有一个模型，用该模型；都不满足时返回 `providerNotConfigured` 并提示先保存模型清单。非空时只做模型名格式校验（1–128 字符、无控制字符），**不要求已在该供应商的清单中**（v2.2：自检的用途之一就是在导入前验证发现结果）；格式不合法返回 `invalidArgument`（`field: "model"`）。后端只发一次最小请求（固定系统提示、无工具、无对话上下文），不创建会话、不写对话、不写审计；API Key 只在 Rust 侧从钥匙串取出并放入请求头，返回值不含密钥、地址或提示词。`replyPreview` 经后端脱敏并截断到 200 字节。总超时 15 秒，超时返回 `timeout`；地址不合法、OpenAI 兼容缺 Key 时失败关闭返回 `providerNotConfigured`，不发请求。
- `settings_list_models` 用**已保存**的供应商配置查询模型列表：Ollama 走 `GET {baseUrl}/api/tags`，OpenAI 兼容走 `GET {baseUrl}/models`。它只解析端点，不要求已保存模型（该命令的用途正是帮用户构建清单）。只读取模型标识，不返回任何其他字段；结果去重、排序并截断到 500 项。查询失败时返回 `source: "unavailable"` 并带空列表，**不**伪造空列表为「该 provider 没有模型」。该命令总超时 8 秒，不写设置、不写审计、不创建会话，也不自动导入结果。

### 6.7 文件上传命令语义

- `transfer_pick_local_file` 打开原生文件选择框，返回 `LocalFileSelection` 或 `null`（取消不是错误）。它只读取文件元数据（基名与大小）用于界面显示，**不读取文件内容**；绝对路径留在 Rust 侧。选择框打不开时返回 `unavailable`，与「用户取消」区分开（判定方式同 §6.2 的 `hosts_pick_key_file`）。
- 令牌有效期 10 分钟且只能消费一次。过期、已使用或不属于本进程的令牌返回 `invalidArgument`，不透露原因细节。
- `upload_start` 只接受令牌，不接受本地路径。它先校验令牌、会话状态、远端路径与并发槽位，再返回 `UploadInfo`；实际传输在后台进行，进度通过 `progress` 通道发送。
- `remotePath` 必须是绝对路径（以 `/` 开头）或以 `~/` 开头的家目录路径，长度 1–4096，不能含 NUL 或 `\r`、`\n`，不能是目录（以 `/` 结尾）。上下文字符串不做 shell 展开，SFTP 不接受 `~`：`~/` 前缀由后端解析为该用户的家目录后再发送。
- 远端路径的最终决策在服务器侧：权限不足返回 `remotePathDenied`，目标已是目录返回 `remotePathDenied`，不存在父目录返回 `remotePathDenied`。这些都不是可重试错误。
- `upload_cancel` 幂等：未知或已结束的 `transferId` 返回成功。取消在下一个块边界生效，已经写入的字节保留在远端。
- 上传走独立的 SFTP 子系统通道（`sftp`），与 PTY、AI exec 通道复合同一条 SSH 传输连接（§6.3）。它不写入 PTY，不经过 AI 工具循环，也不产生 `CommandProposal`。
- 传输期间前端不得复用该 `transferId` 发起第二个上传；结束后 `transferId` 不可复用。

### 6.8 远端目录浏览与下载命令语义

- `remote_list_dir` 是只读命令：不产生 `CommandProposal`、审批或审计记录，也不返回文件内容。它每次打开一个短命的 SFTP 子系统通道，不占用会话的文件传输槽位，因此可以和上传/下载并行调用。
- `remote_list_dir.path` 必须是绝对路径、`/`、`~` 或以 `~/` 开头的家目录路径，长度 1–4096，不能含 NUL 或 `\r`、`\n`。与上传不同，目录路径允许以 `/` 结尾（根目录就是 `/`）；`~` 单独出现表示服务器家目录。后端先按服务器家目录解析 `~`，再用服务器 `realpath` 规范化；解析失败、路径不存在、无权限或不是目录统一返回 `remotePathDenied`。
- 列目录最多返回 2000 项；后端在读取到第 2001 项时停止并返回 `truncated: true`，不会为了计数把整棵目录读进内存。条目按「目录优先、名称不区分大小写」排序。名称里含 `/`、`\`、NUL 或换行符的异常条目会被跳过，避免服务器伪造的路径逃出当前目录。
- `transfer_pick_save_path` 打开原生保存框，返回 `LocalSaveSelection` 或 `null`（取消不是错误）。`suggestedName` 只能是基名（不能含 `/`、`\`、NUL 或换行符，最长 255 字节）；非法值返回 `invalidArgument`，不打开对话框。保存框负责「是否覆盖已有本地文件」的确认；后端不再弹第二个框。保存框打不开时返回 `unavailable`，与用户取消区分开。
- `saveToken` 与上传的 `localToken` 同规则：有效期 10 分钟、单次消费、不携带路径信息。过期、已使用或不属于本进程的令牌返回 `invalidArgument`。
- `download_start` 只接受令牌，不接受本地路径。它先校验远端路径、会话状态与并发槽位，再消费令牌并在后台启动下载；顺序与 `upload_start` 一致：并发槽位被占用时返回 `transferBusy`，且不烧掉令牌。
- `remotePath` 必须是普通文件（符号链接按目标文件处理），校验规则同 §6.7。路径不存在、无权限、是目录或其他非普通文件返回 `remotePathDenied`。
- 下载先写目标同目录的隐藏临时文件，全部写完并刷盘后才替换目标；取消或失败会删除临时文件，目标文件保持原样。替换已有文件时允许短暂的非原子窗口（Windows 不允许直接覆盖重命名），但目标内容在成功前不会被截断。
- 本地目标目录不存在、不可写或临时文件创建失败时，以 `finished(failed)` 收尾，错误码为 `unavailable`；错误消息与事件不得包含本地绝对路径。
- `download_cancel` 幂等：未知或已结束的 `transferId` 返回成功。取消在下一个块边界生效，未完成的临时文件会被删除。
- 下载同样绑定 `sessionId`：会话关闭、重连、断线时后端取消该会话的进行中下载，并以 `finished(cancelled)` 收尾。上传与下载共用一个会话传输槽位（§5.6）。
- 目录浏览、下载与上传都不写入 PTY、不经过 AI 工具循环，也不会把文件内容送进 webview；下载数据由 Rust 直接写入本地文件。

### 6.9 软件更新命令语义（v2.3）

- `app_check_update` 用 `GET https://api.github.com/repos/leiming2333/Signet/releases/latest` 查询最新正式发布；请求带 `Accept: application/vnd.github+json` 与 `User-Agent: Signet/{currentVersion}`，**不带任何凭据或令牌**。
- 不跟随重定向（`30x` 视为 `unavailable`），连接超时 5 秒、总超时 10 秒，响应体最多读取 512 KiB；GitHub 非 2xx（包括限流）返回 `unavailable`，超时返回 `timeout`。
- 解析 `tag_name`、`name`、`body`、`published_at`、`draft`、`prerelease`。`draft` 或 `prerelease` 为真时返回 `status: "noRelease"`；`tag_name` 缺失或不是合法版本号、JSON 不可解析都返回 `unavailable`。
- 发布标题与正文在 Rust 侧去除控制字符（保留换行与制表符）、去首尾空白并按字符截断（标题 200、正文 4000）；前端只用纯文本渲染，不得把发布说明当 HTML。
- `app_open_release_page` 用系统默认浏览器打开固定地址 `https://github.com/leiming2333/Signet/releases`，不接受任何参数；启动失败返回 `unavailable`。
- 两个命令都不写数据库、不写审计、不发事件，也不产生 `CommandProposal` 或审批记录。它们只属于用户主动发起的设置页操作，与 AI 工具循环无关。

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

### 8.3 文件传输进度通道

`upload_start` 传入 `Channel<UploadEvent>`，`download_start` 传入 `Channel<DownloadEvent>`。后端返回 `UploadInfo` / `DownloadInfo` 后开始发送事件。两者的事件形状相同，`type` 均为 `started`、`progress`、`finished`。

| type | 关键字段 | 说明 |
|---|---|---|
| `started` | `remotePath`, `sizeBytes` | 第一条，`seq` 从 1 开始。 |
| `progress` | `transferredBytes` | 累计已传输的字节数，单调不减。 |
| `finished` | `outcome`, `transferredBytes`, `error` | 最后一条，必须且只能出现一次。 |

规则：

- 通道保证同一 `transferId` 内有序。前端忽略 `seq <= lastSeq` 的重复或乱序事件。
- `progress` 节流到约 100 ms 一次或每 1 MiB 一次，取先到者，避免小文件刷屏。
- `finished` 之后不再发送该传输的事件；前端此时才可以把状态改为完成、已取消或失败。
- 通道发送失败（webview 已销毁）时后端停止传输并按 `failed` 记录审计，不会无限重试。
- 通道只传计数与结果，不传文件字节。上传方向的数据由 Rust 直接从磁盘读入 SFTP 通道，下载方向由 Rust 从 SFTP 直接写入本地文件，两个方向都不经过 webview。
- 下载的 `started.sizeBytes` 是启动时 `stat` 的快照；`finished.transferredBytes` 是实际写入的字节数，文件在传输期间变化时以后者为准。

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

人工发起的文件传输（上传与下载）单独记录（v1.7，v1.8 扩展到下载）：

1. `fileTransfer` / `started`：在打开 SFTP 目标或本地临时文件之前写入，`actor` 为 `human`，`command` 记录脱敏后的方向文本（上传为 `本地基名 → 远端路径`，下载为 `远端路径 → 本地基名`），并记 `sessionId`、`hostId`。
2. `fileTransfer` / `transferred`：传输完成时写入，`durationMs` 为耗时。
3. `fileTransfer` / `failed` 或 `cancelled`：失败或取消时写入。

这条路径的审计是 **best effort**：写入失败只记录日志，不阻止人工传输，也不会把已完成的传输改写成失败。它不写 `proposal` / `approval` 记录，因为不存在 AI 提议，也不存在审批决策；审计里不会出现「已批准」这种会误导事后审查的结论。目录浏览不写审计。

### 10.2 存储字段

内部表字段：

| 字段 | 说明 |
|---|---|
| `entry_id` | UUID v4 |
| `seq` | 单调递增整数，从 1 开始 |
| `at` | UTC RFC3339 毫秒 |
| `kind` | `proposal` / `approval` / `execution` / `toolCall` / `connection` / `policy` / `fileTransfer` |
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

- 首次启动生成 32 字节审计主密钥，存入系统钥匙串，服务名 `com.signet.app`，账户名 `audit-master-v1`。
- 用 HKDF-SHA256 从主密钥派生两个 32 字节密钥：`chain_key` 和 `command_key`，info 分别为 `sshai-audit-chain-v1` 和 `sshai-audit-command-v1`。
- 命令用 AES-256-GCM 加密，nonce 12 字节，AAD 为 `entry_id + ":" + seq + ":1"`。密文包含认证标签。
- `hash = HMAC-SHA256(chain_key, "sshai-audit-v1\n" + prev_hash + "\n" + canonical_json(payload))`。
- `payload` 包含除 `hash` 外的所有审计字段，其中命令以 `command_redacted`、`command_sha256`、`command_ciphertext_sha256` 参与，不直接放密文字节。
- 规范化 JSON 使用 RFC 8785：键排序、UTF-8、无多余空白、数字用整数表示。
- 主密钥不可用时，AI 执行和审批放行直接失败，返回 `auditKeyUnavailable`；手动终端仍可用，但 UI 必须显示审计不可用警告。人工发起的文件上传（§6.7）同属手动路径，审计写入不可用时仍可传输，但审计页会缺少对应记录。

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
13. 本地文件路径只能来自原生选择框，webview 只能拿到不透明令牌；不存在「传任意本地路径到远端」或「把远端文件写到任意本地路径」的 command。
14. 文件上传与下载不写入 PTY、不经过 AI 工具循环、不产生 `CommandProposal`；它们和人工终端输入一样，是人的直接动作，走审计但不走审批。
15. 目录浏览只返回名称、类型、大小与修改时间，不返回文件内容；它不产生提议、审批或审计记录。

## 12. Mock 对齐

- Mock 必须实现同一套 `BackendClient` 接口，覆盖全部 46 个命令和 3 个事件。
- Mock 的错误码、状态机、审批限制、审计字段必须和本契约一致；可以简化耗时，但不能放宽安全规则。
- Mock 的原生确认用明确标注“模拟系统确认”的独立对话框表示，不能直接自动批准。
- Mock 收到密码、口令或 API Key 时只校验非空，立即丢弃，只保留 `configured` 布尔值。
- Mock 不写 localStorage、sessionStorage、IndexedDB 或 Cookie；刷新后回到种子数据。
- Mock 的故障场景开关只在开发构建出现：断线、慢网、未知主机、密钥变化、高危提议、模型限流、审计断链。
- 用类型检查保证 mock 和 real 实现同一接口；用清单测试保证 bindings 里的每个 command 都有 mock handler。

## 13. 契约测试清单

- 命令清单测试：`contract.zh-CN.md`、`bindings.ts`、Rust `collect_commands!` 三方的命令名和参数名一致。
- 生成产物测试：`src/bindings.ts` 首行必须是生成器标记；契约测试直接解析该文件，不允许手写形状混入。
- 命令面测试：46 个命令全部注册；`real.ts` 的 `DELIVERED_COMMANDS` 与 bindings 命令清单一致；审批 stub 已被真实状态机替换，但任何批准都必须经过原生确认和审批审计。
- 软件更新：版本号解析与比较覆盖 `v` 前缀、预发布/构建后缀与非法标签；草稿/预发布载荷返回 `noRelease`；非法载荷返回 `unavailable` 而不是「已是最新」；发布说明去除控制字符并截断；更新检查失败不显示「已是最新」。
- 供应商与模型清单：新供应商不会接管默认；重名（不区分大小写）返回 `conflict`；修改协议或地址后 `apiKeyConfigured` 变为 `false`；删除默认供应商会清空默认；移除当前默认模型被拒绝且不写入；不在清单中的模型不能发送或自检；发现结果不自动导入。
- 裸调用扫描：`src` 下除 `bindings.ts` 和 `runtime/real.ts` 外没有 `invoke("...")`；遗留 `api.ts` 已删除，没有迁移债豁免。
- 事件清单测试：三个事件名和载荷类型一致，AI 通道事件与上传通道事件都是判别联合。
- 高危拦截：critical 提议的 `allowedDecisions` 不含 scope；UI 不渲染该按钮；直接请求 scope 返回 `decisionNotAllowed`。
- 原生确认：allowOnce 在没有原生确认时不能执行；原生取消返回 denied；第二个并发确认返回 `conflict`。
- 拒绝路径：deny 后没有执行记录，审计有 proposal 和 approval 两条。
- 工具循环：拒绝结果回填模型；批准审计或执行启动审计失败时不执行；4 轮或 8 次调用上限以 `runFinished(failed)` 结束；`assistantMessage` 只包含最后一轮文本。
- 范围授权：命中范围时命令哈希仍校验；重连后旧范围失效；高危不命中。
- 终端背压：1 MiB 窗口、ack 累计、30 秒超时、通道断开停止读取。
- 上传通道：`seq` 连续，重复和乱序被忽略，`finished` 只出现一次；取消在块边界生效；同一会话第二个上传返回 `transferBusy`。
- 上传令牌：未知、过期、已消费的 `localToken` 返回 `invalidArgument`；`upload_start` 不接受本地路径参数。
- 下载通道：与上传同形的 `seq` / `finished` 约束；取消删除临时文件且不动目标文件；下载与上传共用会话槽位。
- 下载令牌：未知、过期、已消费的 `saveToken` 返回 `invalidArgument`；`download_start` 不接受本地路径参数。
- 目录浏览：`.` 或 `..` 不返回；超过 2000 项时 `truncated` 为 `true`；不产生提议、审批或审计；路径规范化失败返回 `remotePathDenied`。
- AI 顺序：seq 连续，重复和乱序被忽略，runFinished 只出现一次。
- 审计链：篡改任意字段、密文或 prev_hash 都能被 `audit_verify` 发现；删除尾部条目由 `audit.head` 锚点发现。
- 脱敏：密钥、token、内网地址、二进制和控制字符不会进入 LLM 上下文或前端事件。
- 生成物时效：重新生成 `src/bindings.ts` 后 `pnpm typecheck` 与契约清单测试必须同时通过；生成文件不得手改。
- Mock 对齐：每个 command 有 handler，mock 不执行真实命令，不写 storage。

## 14. 实现状态

| 能力 | 当前 | 目标阶段 |
|---|---|---|
| IPC 契约与 bindings 生成 | tauri-specta 已接入，`src/bindings.ts` 为生成产物（46 命令 / 3 事件 / 45 错误码） | 完成 |
| 命令注册与错误模型 | 46 命令全部注册并交付；45 码闭集 + `retryable` 派生 | 完成 |
| SSH 连接、密码/私钥认证、known_hosts | P1c 完成：russh 传输层、密码/私钥认证、未知主机挑战、密钥变化硬拒绝；`known_hosts` 表为权威存储并 best-effort 镜像到 `~/.ssh/known_hosts`。原型 `ssh_*` 与 `src-tauri/src/legacy/` 已删除 | 完成 |
| PTY、resize、ack、背压、detach | P1d 完成：真实 PTY、`terminal-*` 5 个命令、1 MiB 窗口与 30 秒 ack 超时；`terminal-closed` 事件已交付 | 完成 |
| 主机 CRUD、凭据 | P1b 完成主机 CRUD 与 SQLite 持久化；凭据默认只放内存，用户显式选择 `persist: true` 时写入系统钥匙串。`CredentialStatus.persisted` 如实反映，读取失败返回 `credentialStoreUnavailable`，不静默降级。修改认证方式/私钥路径、清除凭据和删除主机会尝试移除钥匙串条目 | 完成 |
| 会话列表、重连 | P2b 完成：`session_reconnect` 先退役旧会话与 PTY，再以钉死指纹重连；密钥变化硬拒绝。`session-status` 事件已交付（连接/断开/关闭/重连/失败），传输断开由后台观察 `Handle::is_closed` 检测。重连、关闭和断线都会清除审批提议与范围授权 | 完成 |
| AI 对话、流式、工具调用 | P3 完成：文本对话 + 多轮工具调用。`ai_conversation_get` / `ai_send_message` / `ai_cancel_run` 接真实 LLM（Ollama NDJSON 与 OpenAI 兼容 SSE），工具调用串行、每轮提议都需审批，执行走独立 SSH exec channel；`seq` 连续、`runFinished` 唯一 | 完成 |
| 审批、Rust 原生确认 | P3 完成：`ApprovalService` 状态机、120 秒 TTL、15 分钟范围授权、幂等决策、`claim_audit` 去重、`recheck_execution` 复算；`rfd` 系统确认框，同一时间只允许一个；批准审计失败时失败关闭 | 完成 |
| 文件上传（SFTP） | P4 完成：`russh-sftp` 子系统复用现有 SSH 传输；本地路径只来自原生选择框，webview 只拿一次性令牌；`upload_start` / `upload_cancel` 与 `Channel<UploadEvent>` 进度；默认不覆盖已存在文件；写 `fileTransfer` 审计（best effort） | 完成 |
| 目录浏览与下载（SFTP） | P5 完成：`remote_list_dir` 规范化远端目录并返回最多 2000 项；保存框只回传 `saveToken`，下载先写同目录临时文件再替换目标；`download_start` / `download_cancel` 与 `Channel<DownloadEvent>` 进度；上传与下载共用一个会话传输槽位；写 `fileTransfer` 审计（best effort），浏览不写审计 | 完成 |
| 审计、哈希链、加密命令 | P2a + P3 完成：追加-only 表（SQLite 触发器）+ HMAC-SHA256 链 + AES-256-GCM 命令密文 + 脱敏 + `audit.head` 锚点；`audit_list` / `audit_get` / `audit_verify` 与 `audit-appended` 事件已实现；连接、提议、审批、执行写真实记录，提议/批准/执行启动失败关闭 | 完成 |
| 设置、BYOK、Ollama | 设置后端完成（v2.0）：10 个 `settings_*` 命令真实实现。供应商与模型清单存 SQLite `llm_providers` / `llm_provider_models`（schema v4），API Key 按供应商写入系统钥匙串、只回读 `apiKeyConfigured`；密钥与保存时的 `baseUrl` 绑定，地址或协议变化即失效。默认选择由 `settings_update_llm` 单独维护；模型发现结果需显式保存后才能运行。`settings_test_llm` 对指定供应商的已保存模型发一次最小自检请求，不写对话或审计。LLM 调用由 P3 消费这些配置 | 完成 |

| 软件更新检查（v2.3） | `app_check_update` 查询固定 GitHub 仓库的最新正式发布并比较版本号，只返回元数据；`app_open_release_page` 在系统浏览器打开固定发布页。不下载、不安装、不自动更新，不写设置或审计 | 完成 |
| 前端 real 门禁与发布安全 | `DELIVERED_COMMANDS` 覆盖全部 46 命令，`REAL_CONTRACT_READY = true`；`tauri.conf.json` 已配置生产 CSP 与独立 `devCsp`；遗留 `api.ts` / `AppPrototype.tsx` / `ConnectPanel.tsx` / `components/TerminalView.tsx` 已删除，裸 `invoke` 扫描无豁免 | 完成 |

契约变更时同步更新这张表和 `AGENTS.zh-CN.md` 的当前状态表。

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
- 主机页只消费 `hosts_list`、`hosts_get`、`hosts_create`、`hosts_update`、`hosts_delete`、`hosts_pick_key_file` 与 `HostSummary` / `HostInput` / `HostDetail` 类型。表单只收集 label、host、port、username、authKind、keyPath（路径字符串），不含密码、口令或私钥内容输入；`hosts_pick_key_file` 只回填路径，前端不读取文件。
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
- 生成入口：`cargo run --bin export_bindings --features export-bindings`（工作目录 `src-tauri`）；debug 构建启动时也会重新生成。
- `[lib] crate-type` 暂改为 `["rlib"]`（桌面专用）。恢复移动端构建时再加回 `staticlib` / `cdylib`。
- Windows 上 `cargo test` 曾因测试可执行文件缺少 Common Controls 6.0 清单而在加载阶段报 `0xc0000139`（Tauri GUI 栈引用 `comctl32!TaskDialogIndirect`，该导出只在 v6 side-by-side assembly 中存在）。已在 `src-tauri/build.rs` 用 `cargo:rustc-link-arg=/MANIFESTDEPENDENCY:...` 为库单测链接同样的清单，`cargo test --lib` 现已可运行。这不影响发布产物，也不改变任何 IPC 行为。

### 14.5 阶段 1a 交付结果（2026-11-25）

已完成：

- 契约 v1.2：`contract.zh-CN.md` 记录 7 条 v1.1 语义修订与 6 条 v1.2 生成器修订；`ApprovalResult.confirmedBy` 增加 `conversationScope`。
- Rust：`error.rs` 重写为 42 码闭集枚举 + `{code,message,retryable,details}`；`types/` 八个模块覆盖全部契约类型；`commands.rs` 注册全部 29 个命令，未实现者只返回 `unavailable` / `auditUnavailable`；`lib.rs` 装配 specta builder、事件挂载与 bindings 导出。
- 原型 `ssh_*` 5 个命令已从注册表移除，`src-tauri/src/legacy/` 仅作迁移参考留在磁盘上、不参与编译（P1c 删除）。
- 生成物：`src/bindings.ts` 由生成器覆盖（29 命令 / 3 事件 / 42 错误码）。
- 前端适配（契约 v1.2 要求，非新增功能）：`src/lib/runtime/types.ts` 从生成 bindings 派生命令与事件接口并在编译期校验事件名；`real.ts` 解包 `Event<T>.payload`；`mock.ts` 与 5 个 mock 子模块对无返回值命令返回 `null`；`contract.test.ts` 改为校验生成器产物与 Rust 注册表一致。

验证：`cargo test --lib` 8 项通过、`cargo check`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check`、`cargo run --bin export_bindings --features export-bindings`、`pnpm typecheck`、`pnpm test`（45 项）全部通过。

未完成（后续子模块）：主机存储、凭据内存后端、SSH 传输层与挑战、PTY 流控、重连、策略、审批、原生确认、审计链、AI 与脱敏。

### 14.6 主机存储层接入模块树（2026-11-26）

本次只把 P1b 的存储层接入编译与启动路径，**没有**实现 `hosts_*` 命令，因此主机页仍只在 mock 模式可用。

- `src-tauri/src/storage/` 进入模块树（`lib.rs` 增加 `mod storage;`）。此前该目录只是留在磁盘上、不参与编译。
- 新增 `storage/hosts.rs`：`hosts` 表参数化 CRUD（`list` / `get` / `create` / `update` / `delete`），不持有 `Connection`、不依赖 async 与 Tauri。
- 新增 `AppState`，在 Tauri `setup` 中打开数据库并 `manage` 注入。数据库路径为 `app_data_dir()/signet.db`（Windows 上 `%APPDATA%\com.signet.app\signet.db`）。打开失败会中止启动，**不会**让主机命令在无存储的情况下运行。
- 建库已验证：首次启动后 `PRAGMA user_version = 1`，`hosts` 与 `known_hosts` 两表及三个唯一索引均存在，`hosts` 行数为 0。
- 错误映射保持向内收敛：新增 `StorageError::InvalidField` / `Conflict`，分别对应契约的 `invalidArgument` / `conflict` 并通过 `field` 定位；SQLite 索引名与 SQL 原文不进入 IPC。
- `CredentialStatus` 不由存储层派生：凭据存于进程内，元数据表中任何一列都不含密码、口令或私钥内容。改 `authKind` / `keyPath` 后清除已存凭据的责任在命令层，尚未实现。
- `updatedAt` / `createdAt` 为 UTC RFC3339 带毫秒（§3）。时间为元数据，不涉及秘密。

验证：`cargo test --lib` 25 项通过（新增 17 项存储层测试）、`cargo check`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check`、`cargo run --bin export_bindings --features export-bindings`（bindings **无 diff**）、`pnpm typecheck`、`pnpm test`（89 项）全部通过；真实启动一次并确认数据库落盘。

未完成：8 个 `hosts_*` 命令实现、凭据内存后端、`hostInUse` 判定（需会话表）、known_hosts 写入（P1c）、`REAL_CONTRACT_READY` 仍为 `false`。

### 14.7 P1b 主机持久化与凭据后端（2026-11-27）

P1b 交付完成，8 个 `hosts_*` 命令从 `unavailable` stub 变为真实实现。

- **持久化**：`hosts` 表落盘到 `app_data_dir()/signet.db`（Windows: `%APPDATA%\com.signet.app\signet.db`）。参数化 CRUD，`label`（大小写不敏感）与 `host+port+username` 各有唯一约束。文件权限在 Unix 收紧为 `0o600`。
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
- **密钥**：新增 `keyring = 4` 依赖，首次启动在系统钥匙串生成 32 字节主密钥（服务 `com.signet.app`，账户 `audit-master-v1`，base64 文本存储）。HKDF-SHA256 派生 `chain_key` / `command_key`，info 与契约一致。钥匙串不可用时 `AppState.audit_keys = None`：连接审计跳过并记录 warn，手工终端照常可用；`audit_verify` 返回 `keyAvailable: false` 且 `valid: false`。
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
- **API Key**：`settings_set_api_key` 直接写系统钥匙串（service `com.signet.app`，account `llm-api-key-v1`），长度与空值校验失败返回 `invalidArgument`（`field: apiKey`），钥匙串不可用返回 `credentialStoreUnavailable`；`settings_clear_api_key` 幂等。命令层不记录、不回显、不缓存 key，返回值只有 `apiKeyConfigured`。
- **审计密钥状态**：`AppSettings.auditKeyStatus` 由 `AppState.audit_keys` 实际是否存在派生（`available` / `unavailable`），不再是固定值。`policyVersion` 取 `policy::POLICY_VERSION`（见 §14.24，审计行 `policy_version` 同源）。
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

用 `pnpm tauri build --debug --no-bundle` 生成内嵌前端的桌面产物（`target/debug/signet.exe`），并以 `http://tauri.localhost/` 加载，此时生效的是 `csp` 而不是 `devCsp`。

- **已验证**：应用外壳与样式正常渲染（`script-src 'self'` / `style-src 'self' 'unsafe-inline'` 未阻断）；`hosts_list` / `audit_list` 等 IPC 调用成功；一次性密码连接 → 真实 SSH PTY → 终端键入 `hello` 后测试服务端收到 6 个 DATA 字节（5 字符 + 回车）；AI 文本流与 `proposalCreated` 经 `Channel<AiEvent>` 正常到达并渲染审批卡片。未观察到 CSP 拦截。
- **未覆盖**：`--release` 安装包与升级路径；打包后 WebView2 的开发者工具控制台逐条告警审查；CSP 下的图片/字体边界场景（当前仅 `data:` 与自身资源）。
- **保留项**：`style-src` 仍允许 `'unsafe-inline'`，因为 xterm 与若干运行时面板会写内联样式；这不引入脚本执行能力，但发布前应记录为已知放宽。

验证：`pnpm build` + `cargo build`（tauri debug 产物）成功；真实桌面按上述步骤手工走查通过。

未完成：release 安装包验收、原生确认框“允许”的人工点击、跨会话历史与模型连通性自检。

### 14.17 模型连通性自检（2026-12-02）

按 §6.1 / §5.5 / §6.6 的 v1.3 修订新增 `settings_test_llm`（第 30 个命令，无入参，返回 `LlmTestResult`）。这是兼容变更：没有新增事件、错误码或已有类型的字段，`export_bindings` 只新增该命令与 `LlmTestResult` 类型。

- **后端**：复用 `ai_send_message` 的配置解析（`llm_request_config`），因此只使用已保存的 provider / baseUrl / model；模型名为空、地址不合法、OpenAI 兼容缺 Key 都在发请求前失败关闭为 `providerNotConfigured`。（v1.5 起可带候选模型名覆盖，见 §6.6 与 §14.25。）`ai::provider::probe` 复用同一个流式客户端，发送固定的 system + user 提示，不提供工具，不创建会话、不写对话、不写审计。回复在 sink 中累计，超过 2 KiB 立即停止读取（不会缓冲无界输出），再经 `audit::redact::redact_command` 脱敏并截断到 200 字节（含省略号）。总超时 15 秒，超时映射为 `timeout`；其余失败复用 `ai::provider_error` 的契约映射。
- **前端**：设置页新增「测试连接」按钮，仅在配置未修改时可用（自检使用已保存配置）；进行中禁用重复提交，成功显示往返耗时与回复预览（纯文本 `<pre>`），失败显示错误码与恢复建议。`real.ts` 的 `DELIVERED_COMMANDS` 加入 `settingsTestLlm`；mock 复用同一套模型故障 fixture，返回本地假延迟与假预览，不联网。
- **真机验收**（real 模式，生产 CSP 的 debug 产物 + 本地 Ollama 兼容 mock 服务）：保存 `http://127.0.0.1:11435` + `demo` 后点「测试连接」→「自检成功：往返 318 ms」与预览；把 Base URL 改为不可达的 `127.0.0.1:11499` 并保存后测试 → 「模型服务不可达 / 错误码：providerUnavailable」；改回原地址后再次成功（317 ms）。两次自检前后审计表没有新增记录，设置表仍为改回后的地址。

验证：`cargo test --lib` 174 项（新增 probe 成功、超长回复截断、401 映射三个用例）、`pnpm test` 18 文件 / 118 项（新增测试成功、providerUnavailable、未保存阻止自检三个用例）、`pnpm typecheck`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check` 全部通过；重复运行 `export_bindings` 后 `src/bindings.ts` 哈希不变。

未完成/风险：自检不会验证模型是否真的按提示回复（只看连通与可解码输出），也不覆盖 OpenAI 兼容的远端 TLS 场景；预览仍是模型原文，已脱敏但可能包含与用户问题无关的内容；`replyPreview` 为空时前端显示占位说明，不视为失败。

### 14.18 主机凭据系统钥匙串（2026-12-03）

`hosts_credentials_set` 的 `persist: true` 从失败关闭变为真实持久化。没有新增 command、event、错误码或类型字段；`export_bindings` 无 diff。API Key 与审计主密钥继续使用同一钥匙串服务下的不同账户。

- **存储分层**：`CredentialStore` 同时支持内存与钥匙串。`persist: false`（默认）只写入进程内 `Zeroizing<String>`；`persist: true` 写入系统钥匙串并删除内存副本，`CredentialStatus.persisted` 为 `true`。钥匙串账户名为 `host-credential-v1-{hostId}`，服务名 `com.signet.app`；hostId 是 UUID，不是秘密。
- **读取边界**：`status` 先看内存再看钥匙串，但只返回布尔值；`copy_secret` 是唯一返回秘密字节的路径，返回值用 `Zeroizing` 包裹，只用于一次连接尝试，绝不进入 IPC、错误、日志或事件。钥匙串读取失败时 `status` 退化为未配置，连接路径返回 `credentialStoreUnavailable`；前端工作区会把该错误当作凭据提示，允许改用「仅本次」。
- **失效联动**：修改 `authKind` 或 `keyPath`、`hosts_credentials_clear`、`hosts_delete` 都会尝试删除钥匙串条目；删除是 best effort，钥匙串后端不可用时内存值仍会清除，但无法保证已落盘的条目同时消失。删除主机后 hostId 不会复用，遗留条目无法再被应用读取。
- **前端**：凭据对话框增加默认未勾选的「保存到系统钥匙串」复选框；它只保存非秘密偏好，秘密仍只存在于 `ref` + 非受控输入。提交后无论成败都清空 DOM 值与 ref。认证失败或钥匙串读取失败时对话框保持打开，用户可直接覆盖旧凭据；不会让用户反复重试同一个错误秘密。主机卡片对已配置凭据提供「清除凭据」，经确认后调用 `hosts_credentials_clear`；卡片只显示 `configured` / `persisted` 布尔值。mock 不保存秘密，只按 `persist` 返回 `configured` / `persisted` 布尔值。
- **错误语义**：`credentialStoreUnavailable` 现在表示真实的钥匙串读写失败，不再表示功能未实现；恢复方式是改用「仅本次」内存凭据，或在系统凭据管理器恢复后重试。

验证：`cargo test --lib` 179 项（含 16 项凭据单测：持久化重启、写入/读取失败、内存覆盖持久值、清除、`Debug` 不含秘密）、`pnpm test` 19 文件 / 121 项（含 mock 持久标志、对话框勾选透传、认证失败后保持凭据提示、提交后清空 DOM）、`pnpm typecheck`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check` 全部通过；`export_bindings` 无 diff。真实桌面验收待人工执行：勾选持久化后连接成功 → 退出并重启应用 → 主机显示「已保存到系统钥匙串」→ 直接连接无需再次输入 → 取消勾选并输入新值 → 重启后不再使用旧持久值 → 删除主机后重启，凭据不再出现。

未完成/风险：钥匙串删除失败不会阻断主机删除或认证方式修改（避免钥匙串故障让主机无法管理），因此极端情况下可能留下应用不再读取的孤立条目；没有“列出/清除全部已保存主机凭据”的维护入口；`hosts_list` 会为每个主机读取一次钥匙串状态，钥匙串服务异常时会退化为未配置。持久化发生在认证成功之前，输错凭据会先写入钥匙串；前端在认证失败后保持对话框以便覆盖，但若用户直接退出应用，错误值会留到下次启动。

### 14.19 审计 outcome 过滤与文档对齐（2026-12-04）

按契约 v1.4 给 `AuditQuery` 增加可选 `outcome`，覆盖 PRD §5.7「按决策过滤」。「决策」取审计记录的 `outcome`（已批准 / 已拒绝 / 已过期等 12 个枚举），不单独按 `decision` 过滤——后者只有审批类记录才有，覆盖面不如 `outcome`。

- **后端**：`AuditQuery` 新增 `outcome: Option<AuditOutcome>`，`audit::store::list` 追加 `AND outcome = ?` 精确匹配，与既有筛选叠加取交集；`export_bindings` 的 diff 只有 `AuditQuery` 一行。
- **前端**：审计页工具栏新增「决策」下拉（12 个 outcome 枚举，含「全部」），与类型、主机、会话 ID、起止时间组合过滤；重置筛选与空态文案同步覆盖。mock 的字段白名单、cursor 指纹与过滤谓词同步加入 `outcome`。
- **文档对齐**：PRD §5.2 粘贴阈值与 §6.3 统一为「含换行或超过 4 KiB」；PRD §12 路线图标注 Phase 4 已提前交付的部分（Ollama、钥匙串、审计加密）；PRD §8 审计空态与实现文案对齐；契约标题版本号补齐。

验证：`cargo test --lib`（新增 outcome 精确匹配与空匹配断言）、`pnpm test`（审计筛选测试扩展决策下拉与空态）、`pnpm typecheck`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check` 全部通过；`export_bindings` diff 只有预期一行。

未完成/风险：outcome 枚举有 12 个值，下拉较长，后续可按记录类型分组精简；筛选条件下「加载更多」沿用同一 queryFor，mock 的 cursor 指纹校验已覆盖该组合。

### 14.20 对话面板内模型切换（2026-12-04）

对话窗口原先只能显示固定提示，用户必须离开工作区到设置页才能改模型。本次在工作区 AI 面板标题栏加入模型选择器，让「下一轮用哪个模型」就地可见可改。

- **无契约变更**：`ai_send_message` 仍然只有 `sessionId` / `text` / `onEvent`，模型由后端在每次发送时从已保存设置解析（`llm_request_config`，契约 §6.4「不缓存配置」）。因此选择器不传模型，而是通过既有 `settings_update_llm` 写回全局设置。`export_bindings` 无 diff。
- **为什么写回全局设置而不是每会话模型**：每会话模型需要给 `ai_send_message` 增加可选 `model` 字段，属于契约变更（AGENTS.zh-CN.md §5），且与「一次运行的所有工具轮次必须使用同一个模型」的后端语义耦合。当前只做前端选择器，不发明字段。
- **为什么选择器只管模型名**：`settings_update_llm` 是整组提交（provider / baseUrl / model），所以切换时把已保存的 provider 与 baseUrl 原样回传；界面上不暴露 baseUrl，避免把已有的 API Key 指向另一个端点。provider 与 baseUrl 仍只在设置页修改。
- **选项来源**：契约没有「列出可用模型」命令，候选是 `src/lib/settings/model-presets.ts` 的客户端建议列表（按当前 provider）+ 已保存的模型名。选择器不联网。
- **前端行为**：`ChatModelPicker` 是展示组件，只接收 `llm`、`disabled`、`busy` 与回调，不调用 runtime；容器 `WorkspacePanel` 负责 `settings_get` 读取与 `settings_update_llm` 写入，成功后提示「下一轮请求生效」，失败时回读设置以免界面显示被后端拒绝的值。读取失败只让选择器显示「模型未读取」，不影响终端与对话；实际发送时后端仍以 `providerNotConfigured` 失败关闭。
- **禁用条件**：流式运行中、连接/凭据处理中、保存进行中禁用。运行中的模型在开始时已解析，中途切换只会误导「当前这一轮用的是谁」。

验证：`pnpm test`（新增 `WorkspacePanel.model.test.tsx`：切换后 `settings_get` 反映新模型且 provider / baseUrl 不变；流式时选择器禁用）、`pnpm typecheck` 通过。

### 14.21 会话级模型、真实模型列表与 API Key 可见性（2026-12-04）

§14.20 的交付把三个问题留成了已知风险，本次用契约 v1.5 全部解决：那次切换会写回**全局**设置；模型名只能手填，拼错要等到发送时才失败；API Key 是否配置在对话面板里不可见。

- **契约 v1.5**：`ai_send_message` 新增可选 `model`（只作用于该 run，不写回设置）；`settings_test_llm` 新增可选 `model`（保存前验证候选名）；新增第 31 个命令 `settings_list_models`（用已保存配置查询 provider 可用模型）与 `LlmModelCatalog` / `LlmModelSource` 类型。三者都是兼容变更：没有改命令名、事件名、错误码集合或既有类型的字段。
- **后端分层**：`settings::resolve_model_override` 统一处理「空/空白 = 用默认、非空 = 按 §6.6 校验」，`validate_model` 被 `settings_update_llm`、`ai_send_message`、`settings_test_llm` 三处复用，避免三套规则漂移。`ai_send_message` 在**取 run 槽之前**校验并**钉死**本次运行的模型，使工具调用后的续轮不会换模型。
- **模型发现**：`ai::provider::list_models` 走 `GET {baseUrl}/models`（OpenAI 兼容，带 Bearer）或 `GET {baseUrl}/api/tags`（Ollama），8 秒超时、256 KiB 响应上限、禁跟重定向（避免把 Bearer 交给别的 host）。只提取模型标识；`normalise_models` 再去重、排序、丢弃 `settings_update_llm` 会拒绝的非法名并截断到 500 项——保证下拉里出现的每个值都真能保存。
- **取消/失败语义**：查询失败、超时或响应形状不认识时返回 `source: "unavailable"` 加空列表，**不**把「查不到」伪装成「没有模型」。前端据此回退到自由文本输入，这条路径有测试覆盖。
- **前端**：`ChatModelPicker` 拆成两个动作——选择只改**本会话**（`仅本会话` 标记），`设为默认` 才走 `settings_update_llm` 并回读。模型列表可用时渲染 `<select>`，不可用时渲染 `<input>`；自由输入在失焦/回车时提交，避免逐字符回写导致清空后立刻弹回默认值（实现中发现并修掉的真实缺陷）。面板同时显示 `缺 API Key`，把「OpenAI 兼容但钥匙串为空」提前暴露，而不是等发送失败。
- **设置页**：新增「从提供方获取模型列表」，只在表单未修改时可用（使用已保存的地址与密钥），点击后把真实模型名渲染成可点击的预设。

验证：`pnpm test`（147 通过；`WorkspacePanel.model.test.tsx` 覆盖「本会话覆盖不写设置」「run 参数带上覆盖值」「显式设为默认才写设置且不改 provider/baseUrl」「流式时禁用」「发现不可用回退自由输入」「提升被拒时不改默认值」）、`pnpm exec tsc --noEmit`、`cargo test --lib`（新增 `resolve_model_override` / `normalise_models` / `model_catalog` 与 `list_models` 的真实 HTTP 测试）、`cargo check --all-targets`、`export_bindings` diff 只有 `aiSendMessage`、`settingsTestLlm`、`settingsListModels` 与两个新类型。

未完成/风险：模型列表来自 provider 的自述，不校验该模型是否真的可推理（部分 gateway 会列出无权访问的模型）；`settings_list_models` 在 OpenAI 兼容且钥匙串为空时失败关闭，此时只能手填；没有「列出全部 provider 模型」的缓存，每次刷新都是一次真实请求；`ai_send_message` 的 `model` 只是名字覆盖，不改变 provider 或 baseUrl。

未完成/风险：切换是全局写回，因此设置页与其他会话的模型会一起改变，界面上没有「仅本会话」选项；模型名仍为自由文本语义，没有可用性校验（错误的模型名要等到发送时才由 provider 拒绝）；选择器不显示 `apiKeyConfigured`，OpenAI 兼容缺 Key 时仍要靠发送失败提示。

### 14.22 文件上传（SFTP，2026-12-05）

PRD §4.2 把 SFTP 列为非目标，README 也一直写「SFTP（下一步）」。本次按用户要求补上**单向上传**：把本地文件传到当前会话主机的远端路径，带进度与取消。契约 v1.7 新增 3 个命令、1 个通道、3 个错误码、1 个审计类型与 1 个审计结果。

- **信任边界**：本地路径只来自原生选择框（`transfer_pick_local_file`），后端把绝对路径留在 Rust 侧，webview 只拿到一次性 `localToken`。`upload_start` 只接受令牌，所以被控制的 webview 无法把任意本机文件传到远端，也不能靠伪造参数换成另一个文件。令牌 10 分钟有效、单次消费。
- **为什么不走审批**：上传由人在 UI 里主动发起，与 AI 提议不是同一条通道，性质等同人工终端输入。它不产生 `CommandProposal`，审计是 best effort：审计密钥不可用时仍能传，但审计页会缺记录。AI 执行路径的失败关闭策略没有被削弱。
- **传输层**：`russh-sftp 4` 复用现有 `russh 0.65` 传输连接，在独立 channel 上请求 `sftp` 子系统，交给 `SftpSession::new(channel.into_stream())`。不使用 exec + `cat`，因为后者需要 shell 引号转义，容易在异常文件名上出漏洞。
- **覆盖策略**：目标已存在且 `overwrite=false` 时返回 `conflict`，由用户显式确认后重试；写入用 `WRITE|CREATE`（非覆盖时加 `EXCLUDE`）。取消或失败会留下远端半成品文件，后端不自动删除，界面明确提示。
- **进度**：`Channel<UploadEvent>` 发送 `started` / `progress` / `finished`，`progress` 节流到约 100 ms 或 1 MiB；`finished` 必须且只能出现一次。前端按 `seq` 丢弃重复与乱序。
- **并发与生命周期**：一个会话最多一个上传，第二个返回 `transferBusy`；会话关闭、重连、断线时后端取消该会话的所有传输并以 `finished(cancelled)` 收尾。
- **前端**：工作区新增「文件」面板（连接到主机后才可用），流程是「选择文件 → 填远端路径 → 是否覆盖 → 上传」，显示进度条、已传字节、取消按钮；未连接时显示未连接态，不展示假进度。mock 用定时器模拟分块与取消，不读写真实文件。

验证：`cargo test --lib`（新增令牌一次性/过期、远端路径校验、覆盖冲突、取消在块边界生效、进度节流与 `finished` 唯一、审计 best effort 不阻断传输）、`pnpm test`（新增上传面板四态、进度与取消、`finished` 去重、契约清单 35 命令）、`pnpm typecheck`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check`。

未完成/风险（当时）：只支持上传，没有下载、目录浏览、断点续传或远端删除，因此取消后无法在应用内清理半成品文件。下载与目录浏览已在 §14.27 补齐；断点续传和远端删除仍未实现。`~` 以外的 shell 展开不做（如 `$HOME`），远端路径必须是绝对路径或 `~/` 开头；符号链接与硬链接语义由服务器决定，后端不做解析；上传不做内容校验（不计算远端哈希），完整性只能靠 SFTP 传输层；审计 best effort 意味着密钥不可用期间的上传没有审计记录。

### 14.27 SFTP 目录浏览与下载（2026-12-06）

P4 只交付了上传。本次补上单文件下载与远端目录浏览，契约升到 v1.8：新增 4 个命令（`remote_list_dir`、`transfer_pick_save_path`、`download_start`、`download_cancel`）、1 个下载进度通道、7 个类型，命令数 35 → 39，错误码仍为 45 个。范围明确排除断点续传、远端删除、目录递归下载和拖拽传输。

- **信任边界**：下载目标只来自原生保存框（`transfer_pick_save_path`），绝对路径留在 Rust 的 `LocalSaveTargets`，webview 只拿到 10 分钟有效、单次消费的 `saveToken`。`download_start` 不接受本地路径，被控制的 webview 不能把远端文件写到任意位置。保存框失败返回 `unavailable`，用户取消返回 `null`，两者不混淆。
- **为什么与上传共用一个槽**：上传和下载都是人工发起、占用同一条 SSH 传输的连接型操作。`UploadRegistry` 因此泛化为 `TransferRegistry` / `ActiveTransferHandle` / `cancel_session_transfer`，每会话同时只允许一个传输；第二个请求返回 `transferBusy`，且在消费令牌之前拒绝，不烧掉用户刚选的保存位置。目录浏览不占槽位。
- **目录浏览**：`remote_list_dir` 每次打开短命 SFTP 子系统，用服务器 `realpath` 规范化路径后读取元数据；只接受绝对路径、`/` 或 `~/` 开头（允许根目录和结尾 `/`）。最多返回 2000 项，目录优先、名称不区分大小写排序，不返回 `.` / `..`，名称含分隔符或控制字符的条目不展示。浏览不产生提议、审批或审计。
- **下载写入**：先 `stat`，路径不存在、无权限、是目录或其他非普通文件返回 `remotePathDenied`；符号链接按目标文件处理。远端大小写入 `started.sizeBytes`。本地先写目标同目录的 `.signet-{transferId}.part`，逐块写入并 `sync_all`，成功后才替换目标。Windows 不允许直接覆盖重命名，`replace_target` 在 `AlreadyExists` / `PermissionDenied` 时先删旧目标再重命名；这是契约 §6.8 记录的短暂非原子窗口，但成功前不会截断目标。
- **取消与失败**：取消在下一个块边界生效，取消或失败都会删除临时文件，已有目标保持原样。事件固定为 `started` / `progress` / 唯一 `finished`，`seq` 从 1 连续；会话关闭、重连、断线、旧会话替换或主机删除会先取消该会话的传输。下载写 `fileTransfer` 审计（方向为「远端路径 → 本地基名」，能力 `readFile`），best effort，不阻断人工传输，也不产生审批记录。
- **前端**：工作区抽屉改为「文件传输」，两个标签页「浏览与下载」/「上传」。浏览页自动加载 `~`，支持路径输入、刷新、上一级、进入目录、文件大小与 `truncated` 提示；下载显示进度、取消和完成/失败/取消结果。加载、空、错误、断线四态都有专门文案；错误留在面板内，不阻塞终端或上传标签。目录浏览不因传输进行中而禁用。
- **错误码复用**：没有新增错误码。目录或下载路径问题用 `remotePathDenied`，本地写入失败用 `unavailable`，槽位冲突用 `transferBusy`，令牌或建议名非法用 `invalidArgument`。`remotePathDenied` 的前端文案改为同时覆盖读写，不再写成「拒绝写入」。
- **测试**：Rust 侧新增目录排序/截断/路径拒绝、保存令牌单次与过期、下载完成/覆盖/取消/失败、本地目录不可写不泄漏路径、prelude 失败仍发 `started` + `finished`、真实 SSH 子系统下载与目录浏览，以及上传/下载共享 `TransferRegistry` 槽位；测试用内存 SFTP 服务器实现了 `opendir` / `readdir` / `read` / 目录 `stat`。前端新增浏览导航、下载完成/取消、目录错误重试、上传占用槽位时下载禁用，mock 新增浏览不写审计、下载审计方向、共享槽位与保存令牌测试。

验证：`cargo test --lib` 250 项、`cargo clippy --all-targets -D warnings`、`cargo fmt --check`、`pnpm typecheck`、`pnpm test`、`cargo run --bin export_bindings --features export-bindings` 无 diff。

未完成/风险：没有断点续传、远端删除或目录递归下载；浏览一次最多 2000 项，超出只能靠终端或缩小目录；Windows 覆盖目标存在契约允许的短暂非原子窗口，若第二次重命名失败可能丢掉旧目标；下载不做内容校验（不计算哈希），完整性只靠 SFTP 与本地 `sync_all`；符号链接按服务器语义处理，后端不解析目标；审计 best effort 意味着密钥不可用期间的下载没有审计记录；真实 SSH 主机上的原生保存框、下载取消和断开路径仍需人工验收。

### 14.23 原生文件选择框打不开（2026-12-05）

用户报告「密钥和文件选择窗口无法打开文件选择」。这是**已有缺陷**，不是 v1.7 引入的：`hosts_pick_key_file` 从 v1.6 起就用 `tauri::async_runtime::spawn_blocking(|| rfd::FileDialog::pick_file())`。本次修复两个 Windows 上真实的失败原因，并顺带把上传选择框切到同一条路径。

- **COM 单元不平衡**：rfd 的 Windows 后端每次调用都 `CoInitializeEx` / `CoUninitialize`。Tauri 的阻塞线程池会复用线程，复用的线程可能带着不配对的 COM 单元进入对话框，导致创建失败。现改为**每次弹框起一条专用线程**，保证每个对话框的 COM 初始化与反初始化一一配对。
- **对话框没有父窗口**：不传 parent 时对话框是无主窗口，在 Windows 上可能开在应用窗口**后面**，用户点完看起来「什么都没发生」。现用 `rfd::FileDialog::set_parent` 绑定主窗口，对话框成为模态子窗口。
- **错误被吞掉**：`pick_file()` 返回 `Option<PathBuf>`，把**所有**失败都折叠成 `None`，与用户点「取消」无法区分——这正是问题被当成「用户取消」而静默了这么久的原因。现按耗时区分：有真实交互的对话框至少需要数百毫秒，若几十毫秒内就返回空结果，判定为「没打开」，返回 `unavailable` 并在前端显示可读原因与「手动填写路径」的退路；用户真正取消仍返回 `null`。
- **契约**：语义变化写进 §6.2（`hosts_pick_key_file`）与 §6.7（`transfer_pick_local_file`）。没有新增命令、事件、错误码或类型，`export_bindings` 无 diff。
- **前端**：`HostFormDialog` 原本已捕获异常并提示「文件选择框没有打开，请手动填写路径」；上传面板的 `useTransfer` 在失败回退到 `idle` 而不是伪装的 `ready`。

验证（当时）：`cargo test --lib` 224 项（新增 `classify_pick_result` 的「选中路径」「真实取消不算错」「立即关闭判为不可用」三项）、`pnpm test` 25 文件 / 161 项、`pnpm typecheck`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check` 全部通过；`export_bindings` 哈希不变。后续条目新增测试后的总数见 §14.26。

未完成/风险：`MIN_DIALOG_INTERACTION`（150 ms）是经验阈值——理论上一个极快的人工取消可能被误报成 `unavailable`，代价只是多一条错误提示，不会伪造选中结果；真机 Windows 桌面上的弹框行为仍需人工复验（本仓库当前无法在 CI 中启动真实窗口）；macOS/Linux 后端未受影响，也未在本机验证。

### 14.24 策略版本单一来源（2026-12-05）

审计行的 `policy_version` 列参与哈希链，用来解释「当时按哪套规则表做的决定」。它此前有两个常量：`policy/mod.rs` 的 `sshai-policy-p2b-1`（规则表自己 bump，实际评估用它），以及 `audit/store.rs` 的 `sshai-policy-p2-1`（占位值，写着 "until the policy engine lands (P2b)"，引擎落地后没人回来改）。落库与设置页 `policyVersion` 都用后者，于是**存下来的版本永远比真实规则表旧一版**，历史决策无法按当时的规则复现。

- **修复**：删掉 `audit/store.rs` 的独立常量，改为 `pub use crate::policy::POLICY_VERSION`；`settings` 直接引用 `policy::POLICY_VERSION`。规则表 bump 时两个读点一起跟随，不再有第二份可漂移的字符串。
- **不影响旧数据**：只改新写入行的取值；已存在的 `p2-1` 行保留原值，链仍然校验通过（版本串本身参与锚定，不回写历史）。
- **契约**：没有新增 command、event、错误码或字段，`AuditEntry` 依旧不返回 `policy_version`（§10 表）。`export_bindings` 无 diff。
- **回归测试**：`audit::store::tests::every_row_stamps_the_live_policy_version` 直接读回落库列，断言它等于 `policy::POLICY_VERSION`；`settings::tests::snapshot_reports_key_and_audit_state_without_secrets` 同步改引用，防止再次分叉。

### 14.25 模型发现与自检被「已保存模型」挡住（2026-12-05）

设置页有两个动作的用途正好是**在模型名还没确定时**使用：从 provider 拉取可选模型、用候选名做一次连通性自检。但两者都复用了 `ai_send_message` 的配置解析 `llm_request_config`，而它在解析 provider 时顺带强制「已保存模型名非空」。默认模型按设计是空字符串（不替用户编造模型名），所以全新安装下：

- 「从提供方获取模型列表」必然返回 `providerNotConfigured`——一个用来帮你选模型的按钮，要求你先选好模型；mock 反而写对了（不要求已保存模型），于是 mock 全流程能过、real 过不了。
- `settings_test_llm` 先解析候选 `model`，再用 `llm_request_config`，候选名被后置的「默认模型必须非空」检查挡掉，「保存前验证候选名」形同虚设。

- **修复**：把配置读取拆成两层。`llm_provider_config` 只解析 provider / baseUrl / API Key（地址与 OpenAI Key 仍失败关闭），返回已保存模型的原值（可能为空）；`require_model` 与 `probe_model` 按调用方需要决定是否要求模型。`settings_list_models` 用前者，不带任何模型前置条件；`settings_test_llm` 用 `probe_model`：候选名优先，没有候选名才回落到默认模型、缺失时报 `providerNotConfigured`。
- **保留的失败关闭**：`ai_send_message` 仍用严格解析 `llm_request_config`，run 没有可用模型时照旧在发请求前失败，不会因为这次拆分而放宽；baseUrl 不合法、OpenAI 兼容缺 API Key 三种命令一律失败关闭。
- **契约**：没有新增 command、event、错误码或字段；语义澄清写进 §6.6 两条与 §14.17 的补注。`export_bindings` 无 diff。
- **回归测试**：`a_probe_can_validate_a_candidate_before_any_model_is_saved`、`a_probe_without_a_candidate_falls_back_to_the_saved_model`、`a_run_still_requires_a_saved_model` 分别锁定「候选优先」「回落默认」「run 不放宽」。

### 14.26 会话退役时未取消上传（2026-12-06，v1.8 起同时覆盖下载）

P4 的实现与 mock 都声称「关闭 / 重连 / 断线会取消该会话的上传」，但真实后端的 `UploadRegistry::cancel_session`（v1.8 起泛化为 `TransferRegistry`）只在测试和 mock 中调用：`session_close`、`session_reconnect`、`session_connect` 替换旧会话、`hosts_delete` 清理旧会话、`mark_disconnected` 都直接把会话从注册表移除。结果上传任务会继续写，直到失败或完成；前端可能收到 `failed` 而不是 `cancelled`，旧上传还会占着该会话唯一的传输槽。

- **修复**：新增 `sftp::cancel_session_upload`（v1.8 起为 `cancel_session_transfer`），在上述五条退役路径（主机删除按被移除的每个 session 循环）先置取消标志，再关闭 PTY / 移除会话。`spawn_upload` 的 prelude（打开 SFTP、解析 `~/`）也检查该标志：会话在子系统打开期间被退役时，`finished` 报 `cancelled`，不把主动关闭误报成传输失败。注册表锁中毒只记录警告，不阻断会话关闭。
- **测试侧**：`the_retirement_helper_flags_a_transfer_under_the_real_lock` 锁定真实 `Mutex<TransferRegistry>` 路径；新增两条走**真实 SSH 传输**的测试——`a_real_transport_upload_writes_bytes_through_the_sftp_subsystem` 覆盖 `open_subsystem`（会话通道 + `sftp` 子系统 + 字节流），`retiring_a_session_cancels_a_live_upload_over_a_real_transport` 在真实传输上传到一半时通过 `cancel_session_transfer` 置标志，断言唯一 `finished(cancelled)` 且远端只留下与进度一致的半成品。mock 上传结束时补写 `transferred` / `cancelled` / `failed` 审计行，与真实后端一致，并断言会话关闭后审计仍有 `cancelled` 收尾。
- **契约**：语义不变，§5.6 只补充「取消生效前已失败则以实际结果收尾」的竞态说明；没有新增命令、事件、错误码或字段，`export_bindings` 无 diff。
- **未覆盖**：命令级接线（`session_close` 等）仍无法在无 Tauri `State` 的单元测试中构造，靠代码审查与 mock 生命周期测试；真实 SSH 主机与桌面端的关闭 / 重连 / 断线行为仍需人工验收。

验证：`cargo test --lib` 231 项、`pnpm test` 25 文件 / 166 项、`pnpm typecheck`、`cargo clippy --all-targets -D warnings`、`cargo fmt --check`。

### 14.28 远端目录树形视图（2026-12-06）

§14.27 的目录浏览是**单目录平铺列表**：一次只显示一个目录，进子目录要「打开」、回来要「上一级」。用户要求「文件树表来显示服务器文件」，即一次看到层级结构。本次在浏览标签内加树形视图，**没有契约变更**：树是对同一个 `remote_list_dir` 的逐层懒加载，不新增命令、事件、错误码或类型，`export_bindings` 无 diff。

- **为什么不需要新命令**：`remote_list_dir` 已接受任意远端路径并返回 `parentPath`，所以树只是「按需对每个展开的节点各调一次」。新增一个递归命令反而会把 2000 项上限成倍放大，并让一次请求阻塞整个面板。
- **懒加载而非全量递归**：只有被展开的目录才读取。根节点打开时自动展开一次，其余节点在用户点击时才请求。避免一次连接就递归扫全盘，也不会因为某个子目录无权限导致整棵树失败。
- **错误隔离到分支**：每个目录节点各自保存 `loading` / `error`。某个分支读失败时，只有该分支显示「目录名：错误标题」与「重试」，其余分支与根节点继续可用。
- **双击不再折叠**：双击展开箭头会先展开再立即折叠，用户看到的是一个空节点，像是「点了没反应」。修法是**在子目录仍在加载时忽略后续点击**（而不是用时间窗口去抖）：加载完成后的点击一定是用户想折叠，必须立即生效。这一点由 `ignores a double click while a directory is still loading` 覆盖。
- **首次实现踩到的真实缺陷（已修）**：最初在 `setState` 的 updater 里给外部变量赋值来判断「是否已加载/是否正在展开」，但 React 会延迟执行 updater，读到的仍是旧值，导致展开不触发请求。改为用 `stateRef` 读取已提交的状态。
- **与平铺视图共存**：保留「列表 / 树」切换。列表仍是默认——回答「这个目录里有什么」最快；树回答「这棵子树的结构是什么」。树的行提供「下载」（文件）和「在列表中打开」（目录），后者切换到列表查看完整信息，两种视图读同一份缓存。
- **不占传输槽位、不写审计**：浏览（含树展开）是只读操作，与 §14.27 一致；上传/下载仍共用每会话一个槽位。

验证：`pnpm test` 25 文件 / **187 项**（新增 6 项树测试：根节点自动展开且不预取折叠子目录、按需展开与折叠不重复请求、加载中双击只请求一次、分支错误隔离、树行在列表中打开、树行直接下载）、`pnpm typecheck`、`pnpm build` 通过。

补充（同次交付内修复）：树是**按会话**的状态，断线 / 重连时 hook 会整体清空（`resetToken` 变化即 `setState(initial)`），但视图选择（列表 / 树）是面板自己的 state，二者会脱节——重连后用户仍停在「树」视图，却看到「尚未打开目录树」。现在「树」视图在根为空且可浏览时会按当前路径自动重新打开。这条由 `useTransfer.tree.test.ts` 的三项覆盖：树加载并保留展开分支、会话代际变化时整棵树被清空（不残留旧会话的路径与权限假设）、已加载节点不重复请求。测试总数因此为 26 文件 / **190 项**。

未完成/风险：树只做了「展开/折叠」，没有全选、递归下载、排序切换或搜索；展开的节点不做自动刷新，远端文件变化后需要点该分支的刷新；极深目录会因缩进占用横向空间（已限制单列最小宽度）；`remote_list_dir` 的 2000 项上限对超大目录仍然生效，树不绕过它。

### 14.29 策略漏判与审计锚点回退（2026-12-07）

外部审查发现两处会削弱既定安全语义的缺陷，均已修复并有回归测试。**没有新增 command、event、错误码或字段**，`export_bindings` 无 diff；`POLICY_VERSION` 从 `sshai-policy-p2b-1` 升为 `sshai-policy-p2b-2`（规则表变了，必须让历史审计行能区分「旧规则下的判断」）。

**一、词法器漏判命令替换，可被范围授权放大**

`policy` 的 `lex()` 有三个漏洞，共同后果是「危险命令被评成低/中危，并且提供 `allowConversationScope`」：

| 输入 | 修复前 | 修复后 |
|---|---|---|
| `echo "$(rm -rf /home/user)"` | Low + 可授权 | High，无 scope |
| ``echo "`id`"`` | Low + 可授权 | High，无 scope |
| `echo hi > >(curl … \| sh)` | Medium + 可授权 | High，无 scope |
| `cat < <(curl …)` | Low + 可授权 | High，无 scope |
| `ls -l 2>&1` | Medium + `WriteFile` | Low，无 `WriteFile` |

根因：双引号分支只处理转义与闭合，对 `$(...)` 和反引号不做检查（Bash 中双引号**不抑制**替换）；`>` 分支把 `>(cmd)` 当作重定向目标；`<` 只识别 `<<`；`2>&1` 被当成写文件。修法是让这三类语法都进 fail-closed 的 `dynamic` 分支，并把 fd 复制（`>&N`、`>&-`）识别为非写入。

**二、重定向目标不参与风险与范围键**

`is_system_path` 只覆盖 `/etc /usr /boot /bin /sbin /lib /var/lib`，于是 `echo ok > ~/.ssh/authorized_keys`、`cp evil ~/.bashrc` 都算 Medium 且可授权，而且**作用域键只由命令名决定**（`read:echo`），一条在 `/tmp` 上批的「同类」授权可以复用到写入登录凭据。现在：

- 重定向目标与 `cp/mv/install/touch/mkdir/ln/tee/truncate` 的目标共用同一套 `write_level`：命中系统路径或**持久化路径**（`~/.ssh`、`~/.gnupg`、shell 启动文件、crontab spool、systemd/autostart、`/root`、`~/.config`、`~/.local/bin`）一律 High 且不提供 scope。
- `targetFamily` 在存在写目标时改为**由目标派生**（`path:~/.ssh`、`path:shell-startup`、`path:/var/spool/cron`、`path:/root`，普通路径为 `path:/tmp/a`），多个目标为 `write:multiple`。范围键因此不再把「写 A」和「写 B」当成同类。
- `>>` 追加与 `>` 同等评分；`> /dev/sd*`、`/dev/nvme*`、`/dev/hd*` 仍为 Critical。

**三、审计锚点可被下一次正常追加倒退**

`append` 提交后无条件 `write_head(seq, hash)`，没有与已有锚点比较。`verify` 能发现「锚点 seq > 库内 max」的截断，但只要进程继续工作，下一次追加会写入一个**更小的 seq** 覆盖锚点，`verify` 立刻恢复 `valid: true`，截断证据永久消失（已用测试实测复现）。修复：

- `append` 在写任何东西之前先比对锚点：`anchor.seq > 库内 max` → 返回新增的 `AuditError::Truncated`，拒绝写入，链保持可见损坏。
- **非空账本但锚点缺失**同样按 `Truncated` 处理。`write_head` 用原子 rename 替换文件，真实崩溃留下的只会是**旧锚点**而不是没有锚点；因此「有行却没有 `audit.head`」是人为删除，`reconcile_head` 不再为它重建（此前重建 + 删尾可组合出一条完全通过校验的链）。
- 命令层错误映射：`Truncated` → `internal`（「审计链尾部缺失且哈希锚点未对齐，已停止写入」），不再笼统归为「存储不可用」。因为审批与执行都走 `required` 失败关闭路径，截断后 AI 工具执行会被阻止，手工终端仍可用。

验证：`cargo test --lib` **267 项全过**（新增 5 项策略回归、3 项审计回归）、`cargo clippy --all-targets -- -D warnings`、`cargo fmt --check`、`pnpm typecheck`、`pnpm test`（26 文件 / 190 项）、`cargo run --bin export_bindings --features export-bindings` 无 diff。

已修的相关缺陷：`startup_log_path` 在 `LOCALAPPDATA` 为空时返回 `None`，导致启动日志与 panic hook **静默失效**（正是这段代码要覆盖的场景），且使 `tests::startup_log_path_uses_the_os_data_dir` 在缺少该变量的环境里 panic。现在回退到 `%USERPROFILE%\AppData\Local`，macOS/Linux 同样忽略空值。

未完成/风险：词法器仍是启发式而非真正的 shell 解析器——`IFS` 变形、`$'\x63'` 十六进制转义、`${x#...}` 等展开仍可能构造出静态不可见的命令，它们不会命中 `dynamic`，但未知命令本就按 High 处理，风险上限是「多一次确认」而不是「少一次确认」；本修复保证的是「不再出现低危 + 可范围授权」。`>!`、`&>` 等 bash/zsh 扩展未被单独建模，同样落在未知命令的 High 兜底里。范围授权的作用域键改动会让升级前已授予的 scope 因 family 变化而不再命中（表现为重新弹一次确认），这是有意为之。

### 14.30 剩余风险收敛（2026-12-07）

§14.29 之后继续处理审查发现的其余问题。**没有新增 command、event、错误码或字段**，`export_bindings` 无 diff。

**1. API Key 与端点绑定（v1.9）**

此前 API Key 在钥匙串里只有一条全局记录，与 `baseUrl` 无关。把 `baseUrl` 改成任意 HTTPS 主机后，`settings_test_llm` / `settings_list_models` / `ai_send_message` 都会把原 Key 作为 `Authorization: Bearer` 发给新主机 —— 界面上没有任何提示，而 mock 反而在切换时会清空标志，导致测试永远复现不出这个面。

现在 `settings_set_api_key` 在保存时把**当时的 `baseUrl`** 写进非秘密配置 `llm.api_key_endpoint`；`settings_update_llm` 一旦发现 `baseUrl` 变化就清除该绑定；`settings_snapshot` 的 `apiKeyConfigured` 由「钥匙串里有 Key」**且**「端点与绑定一致」共同派生。端点改了就显示「未配置」，用户必须重新提交 —— 这正好是他被告知密钥去哪了的时刻。清除 Key 时同步清除绑定。

**2. capability 收窄到最小集合**

`core:default` 展开包含 `core:event:allow-emit` / `allow-emit-to`（被攻陷的 webview 可伪造 `audit-appended` / `session-status` 污染 UI 状态）与 `core:webview:allow-internal-toggle-devtools`（release 下开 devtools），以及大量 `core:window` 只读项。前端实际只用「监听 3 个事件」，因此 `capabilities/default.json` 改为只含 `core:event:allow-listen` 与 `core:event:allow-unlisten`。契约清单测试新增一条断言钉住它（禁止 `core:default`、禁止任何 `emit` / `devtools` / `core:webview` / `core:window`）。

**3. AI 事件顺序守卫接进 real 通道**

`orderedAiReceiver`（去重、丢弃乱序、`runFinished` 唯一）此前只接在 mock 的 `channels.ai` 上，real 是裸 `createChannel`。AGENTS §7.1 的「重复 seq 忽略、乱序忽略、`runFinished` 只处理一次」因此在 real 模式完全没生效 —— 重复帧会把同一段文本追加两次，第二个 `runFinished` 会关掉仍在进行的 run。现在 real 的 `ai` 通道同样走该守卫，并有测试断言这条接线。

**4. 事件监听按当前会话过滤**

`session-status` 与 `terminal-closed` 是逐会话广播的，但工作区的处理函数只看 `state` / `reason`，不比对 `sessionId`。结果是任一其他会话断线都会清空当前工作区的对话、待决提议与终端状态。现在两个处理函数都用 `sessionIdRef` 先做比对，不匹配直接忽略。

**5. 离开工作区不再遗留会话与运行**

- `useConversation` 增加了卸载清理：取消进行中的 run 并释放通道。此前离开工作区只丢掉组件，后端继续向已消失的组件推流，run 结束后留下一条 120 秒 TTL 的待决提议。
- 连接页的「返回主机」改为走与已连接视图相同的 `leave()` 路径。此前它直接 `onExit`，在 `phase` 已是 `disconnected` / `failed` 但后端仍持有会话时跳过 `session_close`，留下孤儿会话与连接槽位。

**6. 配置与一致性缺口**

- `tsconfig.node.json` 此前是孤儿：`tsc -b --dry` 只列出 `tsconfig.json`，`vite.config.ts` 从不参与类型检查。现在通过 `references` 接入，用 `emitDeclarationOnly` + `outDir: node_modules/.tmp` 避免把 `vite.config.js` / `.d.ts` 写进源码树。
- 契约里审计分页两处矛盾（§5 写 1–100、§10 写 1–200）。统一为 1–200（与 Rust 的 `MAX_LIMIT` 一致），mock 的上限从 100 改为 200。
- 设置页 API Key 输入 `maxLength` 从 8192 改为 4096，与后端 `MAX_SECRET_CHARS` 对齐（原来允许粘贴必然被拒的长度）。

**7. `terminal_write` 边界写进契约**

§6.3 增加一段明确说明：`terminal_write` 是「人在打字」通道，**不产生提议、不弹确认、不写 proposal / approval / execution 审计**，因此「webview 不可信」这条假设在终端通道上不成立。这是所有 SSH 客户端的共同前提，本项目选择保留；要更强保证需要独立变更（人因门槛或 `terminalInput` 审计），不在此次范围内悄悄补。

验证：`cargo test --lib` **269 项全过**（新增 2 项端点绑定测试）、`cargo clippy --all-targets -- -D warnings`、`cargo fmt --check`、`pnpm typecheck`、`pnpm test`（26 文件 / **192 项**，新增 capability 与 real 守卫断言）、`pnpm tauri build --debug --no-bundle` 成功（确认 capability 标识符被接受）、`export_bindings` 无 diff。

真实桌面复核（`target/debug/signet.exe`，WebView2 CDP）：在真实窗口里调用 `plugin:event|listen` / `unlisten` 均成功，`plugin:event|emit` 被拒（`event.emit not allowed. Permissions associated with this command: core:event:allow-emit, core:event:default`）；新建 127.0.0.1 测试主机 → 未知主机挑战 → `trustAndSave` → `connected`，窗口收到 `session-status {state:"connected"}`；`session_close` 后再收到 `{state:"closed", reason:"user"}`。事件监听与投递在收窄后的 capability 下仍然正常。

剩余风险（本轮未处理，见 `AGENTS.zh-CN.md` §2 与 `SECURITY.zh-CN.md`）：mock 与 real 在若干处仍不对称（主机字段校验严宽相反、范围授权复用、`credentialStoreUnavailable` 无 mock 故障开关、mock 写 `execution/executed` 审计）；`useTransfer` 的通道在抽屉卸载时仍不主动 dispose；审计分页 `limit` 的统一不改变 `AuditQuery` 形状，但契约两处文本仍需随实现保持一致。

### 14.31 多供应商与模型清单（2026-12-07，v2.0）

设置页从「一组 provider / baseUrl / model」改为「多个供应商 + 每供应商模型清单 + 一个默认选择」。这是一次破坏性契约变更：移除 `settings_set_api_key` / `settings_clear_api_key`，新增 6 个供应商命令，`AppSettings.llm` 改为 `LlmSettings`；没有新增事件或错误码，错误码仍为 45 个。

**为什么改**：单一设置只能指向一个端点，也无法回答「这个供应商有哪些模型可以选」。模型名靠手填时，拼错要等到发送才失败；「本次对话换模型」又没有可靠的候选来源。v2.0 把三个问题分开：供应商记录负责端点与密钥，模型清单负责「哪些可以运行」，默认选择负责「新对话用哪一对」。

**后端**

- 存储：schema v4 新增 `llm_providers`（`provider_id`、`label`、`label_folded` 唯一、`kind`、`base_url`、`api_key_endpoint`、`key_account`、时间戳）与 `llm_provider_models`（`provider_id` 外键级联、`model`，主键 `(provider_id, model)`）。v3 数据库一次性迁移为一个供应商 + 单模型清单；旧行随后删除，避免再次读取时复活旧配置。schema 升级与数据搬移在同一事务内：失败时版本号仍是 3、旧行保留，下次启动可重试，不会出现「版本已是 4 但数据没搬」。
- 迁移：旧的 `llm-api-key-v1` 账户由迁移出的供应商继续使用，不读取、不复制密钥；新供应商使用 `llm-api-key-v2-{providerId}`。产品改名迁移只复制账户，不知道新账户名，因此旧密钥仍通过旧账户被引用。v4 库只有在某个供应商仍引用该账户时才复制它；删除该供应商后下次启动不会把密钥重新复制回来（否则会留下无法清除的孤立密钥）。
- 校验：名称 1–64 字符且不区分大小写唯一；`baseUrl` 2048 字符、必须 http/https、非本机必须 HTTPS、拒绝内嵌凭据与密钥类查询参数；模型名 1–128 字符；模型清单最多 500 项；供应商最多 20 个；API Key 1–4096 字符。
- 密钥安全：每个供应商独立钥匙串账户；`apiKeyConfigured` = 钥匙串有值 **且** 保存时的 `baseUrl` 与当前一致。修改 `kind` 或 `baseUrl` 清除绑定；`settings_set_provider_api_key` 在绑定写入失败时删除刚写入的密钥；删除供应商必须同时删除钥匙串条目，钥匙串不可用时删除失败（避免留下无法再清除的密钥）。删除默认供应商会清空默认选择。
- 运行解析：`ai_send_message.providerId + model` 成对；只给 provider 返回 `invalidArgument`，只给 model 使用默认供应商；模型必须在该供应商的已保存清单中。`settings_test_llm` 的候选模型同样必须在清单中，未给候选时依次使用默认模型、唯一模型，否则 `providerNotConfigured`。`settings_list_models` 只解析端点，不要求已有模型，结果不自动导入。

**前端**

- 设置页：供应商列表（默认徽标、模型数、密钥状态）、模板（Ollama / OpenAI / DeepSeek / OpenRouter / 自定义，仅填表不联网）、新增/编辑/删除、密钥一次性提交与清除、模型清单手动增删、从提供方查询并逐个或全部导入、逐模型自检、默认供应商 + 模型选择。切换供应商或新建时会丢弃草稿前先确认；API Key 输入保持非受控 + ref，提交后清空。
- 工作区：模型选择器只列出「已保存的供应商 × 已保存模型」组合，按供应商分组；选择只作用于本会话（`providerId` + `model`），「设为默认」才写回设置；流式运行中禁用；缺 API Key 的 OpenAI 兼容供应商在分组标题上标注。没有自由文本输入，也没有在对话面板里刷新模型列表——模型管理统一在设置页。
- mock：内存镜像 v2.0 规则（唯一名称、上限、严格模型成员、端点绑定、发现结果需导入），种子为一个 Ollama 供应商；`settingsGet` / 六个供应商命令 / 默认选择命令 / 自检 / 发现均与 real 同形。

验证：`cargo test --lib` **291 项全过**（新增供应商存储、迁移、解析、绑定与清单边界用例，含「删除迁移供应商后不再复制旧密钥」）；`pnpm typecheck`；`pnpm test` 26 文件 / **196 项**（设置页供应商增删改查、模板填表、清单增删与默认模型保护、导入、逐模型自检、工作区按供应商分组与会话级选择、契约清单 43 命令）。

未完成/风险：设置页尚未在真实桌面做人工全流程验收（真实钥匙串 + 真实 OpenAI 兼容端点）；`settings_get` 会为每个供应商读一次钥匙串，钥匙串异常会让整个设置页返回 `credentialStoreUnavailable`，而不是逐项降级；模型清单是整体替换，两个窗口同时编辑会以最后一次提交为准（桌面端单窗口，未做乐观锁）；旧库迁移后若原配置没有模型名，会得到一个模型清单为空的供应商，用户需要先添加模型才能发送；模板只是填写起点，不验证端点是否真的兼容 OpenAI 协议；没有按供应商设置代理、超时或额外请求头。

### 14.32 无边框窗口与自绘标题栏（2026-12-12）

窗口去掉系统原生标题栏与边框，改由前端自绘。**没有新增 command、event、错误码或字段**，`export_bindings` 无 diff；变化在窗口装饰与 capability 的最小集合上。

**为什么改**：原生标题栏是浅色系统外观，和深色 UI 之间始终有一条割裂的边；Windows 11 下还带系统圆角与阴影。改为无边框后标题栏并进应用表面，导航、状态徽标和窗口控制在同一条视觉轴上。

**改动**

- `tauri.conf.json`：主窗口 `decorations: false`（`transparent` 仍为 `false`，窗口仍可调整大小）。
- 前端 `src/components/layout/TitleBar.tsx`：`data-tauri-drag-region` 提供拖拽与双击最大化（**不另写双击处理**，否则会和 Tauri 内置的切换叠加成两次，等于没切换）；右侧三个按钮调用 `minimize` / `toggleMaximize` / `close`；`onResized` 时重新读取 `isMaximized()`，让最大化按钮在「最大化 / 还原」两个图标间切换。非 Tauri 环境（浏览器 dev）返回 `null`，由系统提供窗口框。
- 布局：`App.tsx` 外层加 `.app-shell`（列向 flex），`.app-frame` 从 `height: 100vh` 改为 `flex: 1; min-height: 0`，页面主体高度语义不变。
- capability：在原来的两个事件权限之外，只增加 5 个窗口命令权限 —— `core:window:allow-start-dragging`、`allow-minimize`、`allow-toggle-maximize`、`allow-close`、`allow-is-maximized`。没有 `allow-set-position` / `allow-set-size` / `allow-destroy`，也没有恢复 `core:default`；`emit` 与 devtools 仍然禁止。契约清单测试从「禁止所有 `core:window`」改为「精确等于这 7 项」，集合再多一项就会失败。

**安全取舍**：被攻陷的 webview 现在能让窗口最小化、最大化或关闭。这是无边框窗口不可避免的代价（否则用户只能用 Alt+F4 关窗），上限仅限窗口显隐状态，不能伪造事件、不能开 devtools、不能移动或缩放窗口、不能绕过审批。

**验证**：`pnpm typecheck`；`pnpm test` 27 文件 / **199 项**（新增 TitleBar 3 项与 capability 精确集合断言）；`cargo check` / `cargo build` 通过（tauri-build 接受 `decorations: false` 与 5 个窗口权限标识符）。真实窗口（`target/debug/signet.exe` + Vite dev server，Windows）：客户区 1280×820 与窗口 1294×827 只差不可见的 resize 边距，标题栏不再占位；命中测试在左上角 / 上边缘分别返回 `HTTOPLEFT` / `HTTOP`，边缘拖拽调整大小仍可用；依次点击自绘按钮完成最大化（1294×827 → 1550×838）、还原（回到 1294×827）与关闭（进程退出），全程没有被权限拒绝。

**未做/风险**：边缘拖拽调整大小依赖 Windows 的 thick frame，未自绘八向热区，因此也没有引入 `allow-start-resize-dragging`；移动端不适用（无原生装饰概念，标题栏按钮没有意义）；标题栏拖拽与双击最大化未用合成输入验证（合成鼠标事件与 Tauri 的 drag region 判定不同），仍建议人工拖一次；多显示器与任务栏自动隐藏下的最大化尺寸未验收。

### 14.33 软件更新检查（2026-12-17，v2.3）

设置页新增「软件更新」面板：检查 GitHub 上 `leiming2333/Signet` 的最新正式发布，显示当前版本、最新版本与发布说明，并提供「打开发布页」按钮由用户手动下载安装。**范围只到检查与打开固定页面**：不下载安装包、不覆盖安装、不自动更新，也不依赖签名或发布元数据改造。命令数 44 → 46，没有新增事件、错误码或修改既有命令字段。

**为什么不做应用内自动更新**：仓库当前由标签触发的 GitHub Actions 产出未签名安装包（MSI/NSIS/deb/rpm/AppImage/DMG）。应用内下载并运行安装程序需要签名校验、临时文件与替换失败回滚，安全面显著更大；检查更新 + 打开发布页先满足「知道有没有新版本并手动安装」，把执行安装留在用户与操作系统手里。

**后端**

- 新增 `src-tauri/src/update.rs` 与 `src-tauri/src/types/update.rs`。仓库、GitHub API 地址与发布页地址都是 Rust 常量，webview 不能传 URL，因此被控制的渲染层不能把它变成任意地址启动器。
- `app_check_update` 请求 `GET https://api.github.com/repos/leiming2333/Signet/releases/latest`，带 `Accept: application/vnd.github+json` 与 `User-Agent: Signet/{currentVersion}`，不带任何凭据；不跟随重定向，连接超时 5 秒、总超时 10 秒，响应体最多读取 512 KiB。
- 版本号按 `major.minor.patch` 数字比较，忽略前导 `v`、预发布后缀与构建元数据；当前构建版本来自 `env!("CARGO_PKG_VERSION")`。标签非法、JSON 不可解析、GitHub 非 2xx（含限流）返回 `unavailable`，超时返回 `timeout`；不会把失败伪造成 `upToDate`。`draft` 或 `prerelease` 为真时返回 `noRelease`。
- 发布标题与正文按字符截断（200 / 4000）并去除控制字符（保留换行与制表符）；空正文返回 `null`。类型不含下载地址或安装包路径。
- `app_open_release_page` 用平台默认方式（Windows `rundll32 url.dll,FileProtocolHandler`、macOS `open`、Linux `xdg-open`）打开固定地址 `https://github.com/leiming2333/Signet/releases`；启动失败返回 `unavailable`。
- 两个命令都不写数据库、不写审计、不发事件、不产生提议或审批。

**前端**

- 设置页右侧新增「软件更新」面板：`检查更新` 按钮触发检查；成功后按状态显示「已是最新版本」「发现新版本 x.y.z」或「暂无已发布的版本」；发现新版本时展示发布标题与纯文本发布说明；提供「打开发布页」按钮；失败时显示错误视图并可重试，不显示「已是最新」。
- mock 新增 `src/lib/runtime/mock/update.ts` 与开发故障开关 `update: "none" | "available" | "unavailable"`：默认返回已是最新，`available` 返回可演示的新版本，`unavailable` 抛出 `unavailable` 以便测试失败路径。mock 不联网、不写 storage。

**未做/风险**：不检查、不下载、不安装任何文件；不校验签名；不对 GitHub API 限流做缓存或退避（每次点击都实际请求，未认证请求每 IP 每小时 60 次）；不检查预发布版本；不支持自定义仓库或镜像；发布时间仅原样显示 GitHub 的字段。真实桌面里打开发布页仍需人工确认默认浏览器被正确唤起，以及无网络/限流时的错误提示。

