# AGENTS.md

[中文版](AGENTS.zh-CN.md)

This document is written for coding agents working in the Signet repository. Its goal is not to describe an ideal architecture, but to specify what must not be done, where interfaces come from, and what counts as done.

## 1. Before You Start

Read in this order:

1. `PRD.md`: product behavior, security requirements, acceptance criteria
2. `contract.md`: Tauri commands, events, error codes, approval and audit semantics
3. `src/bindings.ts`: TypeScript types and call entry points
4. `README.md`: current environment, build commands, known limitations

Handling conflicts:

1. Security constraints take precedence over feature convenience.
2. `contract.md` and the Rust types take precedence over frontend assumptions.
3. When the PRD and the contract conflict, handle IPC according to the contract, and feed the PRD's intent back to the maintainers.
4. When unsure, stop and list questions. Do not invent commands, events, fields, or error codes on your own.

## 2. Current Status

This table must be updated together with the code. Do not assume that anything marked "not implemented" in this table already works.

| Capability | Current status |
|---|---|
| IPC contract and bindings generation | tauri-specta is wired in; `src/bindings.ts` is a generated file (46 commands / 3 events / 45 error codes), updated with `cargo run --bin export_bindings --features export-bindings` |
| Tauri command surface | All 46 contract commands are registered and delivered; `DELIVERED_COMMANDS` in `real.ts` matches the bindings list. Approval, native confirmation, AI tool execution, model self-check, model discovery, multiple providers with model lists, SFTP upload/browse/download, and the software update check are all backed by real implementations; no fail-closed stubs remain |
| SSH connection, password/private-key authentication, known_hosts | P1c complete: russh transport layer, password and private-key authentication, unknown host challenge, hard rejection on key change; the known-hosts store is the authoritative storage and is mirrored best-effort to `~/.ssh/known_hosts`. The prototype `ssh_*` commands and `src-tauri/src/legacy/` were deleted in P1c |
| PTY, input, resize, ack, backpressure, detach | P1d complete: `terminal_attach` / `terminal_write` / `terminal_resize` / `terminal_ack` / `terminal_detach` are wired to the real SSH channel; 1 MiB unacknowledged window, cumulative ack, close after 30 seconds without ack and emit `terminal-closed` (`ackTimeout`); remote EOF is `remoteEof`, session close / detach is `userDetach`. For pastes containing newlines or exceeding 4 KiB the frontend asks for a second confirmation and does not write to the PTY before that confirmation; copy responds only to user shortcuts and manual selection (Ctrl+Shift+C / Cmd+C / Ctrl+Insert), Ctrl+C is still SIGINT, and OSC 52 is not enabled |
| Host CRUD, credentials | P1b complete for host CRUD and SQLite persistence; credentials are kept in memory only by default, and when the user explicitly selects `persist: true` they are written to the system keychain (same service as the API Key and the audit master key), with `CredentialStatus.persisted` reflecting the truth. On the host card, hosts with configured credentials offer "Clear credential"; changing the authentication method or private-key path, clearing credentials, and deleting a host all attempt to delete the keychain entry; keychain read/write failures return `credentialStoreUnavailable` and never degrade silently. For active sessions the card offers "Disconnect / close session"; after calling `session_close` the connection state returns to `idle`, the host and credentials are kept, and the host page does not reconnect automatically. The list supports local filtering by name / address / username, and connection state updates in real time via `session-status` (HOST-01). The host page supports "Import from SSH config" (contract v2.1): `hosts_import_ssh_config` gives a read-only preview of the fixed path `~/.ssh/config`, and ticked candidates are created one at a time through the existing `hosts_create`; it never reads private-key contents or collects credentials. The frontend host page is usable in real mode |
| Session list, reconnect | P2b complete for `session_reconnect` and `session-status`: the old session and PTY are retired first as `replaced`, a fingerprint change is hard-rejected, and success produces a new `sessionId`; transport disconnection is detected by a background task that checks `Handle::is_closed` every second and sets `disconnected`. `sessions_list` returns real state |
| AI conversation, streaming, tool calls | P3 complete: `ai_conversation_get` / `ai_send_message` / `ai_cancel_run` are wired to a real LLM (Ollama NDJSON / OpenAI-compatible SSE), and `channels.ai` is delivered; `seq` is contiguous, `runFinished` appears exactly once, and cancellation is cooperative. Tool calls are serial, with at most 4 model request rounds / 8 tool calls per run; every tool first produces a proposal and waits for approval, and execution goes through a dedicated SSH exec channel |
| Approval, native confirmation | P3 complete: `ApprovalService` state machine, 120-second TTL, 15-minute conversation scope grant, idempotent decisions, `claim_audit` de-duplication, `recheck_execution` before execution; `rfd 0.18` system message box, only one at a time; fail closed when the approval audit or the execution-start audit fails |
| File transfer (SFTP) | P4 + P5 complete: `russh-sftp 4` opens the `sftp` subsystem over the existing SSH transport, supporting single-file upload, directory browsing (flat list + tree view), and single-file download. Upload uses `Channel<UploadEvent>`; when the remote file already exists and overwrite is not checked it returns `conflict`, and writes use `CREATE|EXCLUDE`; download uses `Channel<DownloadEvent>`, writing a hidden temporary file in the target's directory first and replacing the target only after success, so cancel/failure leaves the target untouched. Directory browsing returns at most 2000 entries, sorts directories first, does not return `.` / `..`, and occupies neither a transfer slot nor an audit record; the tree view lazy-loads the same `remote_list_dir` level by level, each node has its own `loading`/`error` (a failing branch only affects that branch), and repeated clicks while loading are ignored so a double-click cannot expand a node and immediately collapse it. Upload and download share one slot per session in `TransferRegistry` (`transferBusy`); session close, reconnect, disconnection, old-session replacement, or host deletion first cancels that session's transfers. Local absolute paths stay on the Rust side only: upload uses `LocalFiles` + `localToken`, download uses `LocalSaveTargets` + `saveToken`, both valid for 10 minutes and single-use; neither `upload_start` nor `download_start` accepts a local path. Writes a `fileTransfer` audit record (upload `writeFile`, download `readFile`, best effort, does not block manual transfers); produces no proposals or approval records |
| Audit, hash chain, command encryption | P2a + P3 complete: append-only tables (triggers) + HMAC-SHA256 chain + AES-256-GCM command ciphertext + redaction + `audit.head` anchor; `audit_list` / `audit_get` / `audit_verify` and `audit-appended` are implemented; connect, proposal, approval, and execution write real records, proposal/approval/execution-start fail closed, and execution-end records are best effort. The audit page supports filtering by type, decision (outcome), host, session ID, and start/end time (contract v1.4 `AuditQuery` fields), and filtering behaves the same in mock and real |
| Settings, BYOK, Ollama | Settings backend complete (contract v2.0): all 10 `settings_*` commands are really implemented. Providers and model lists go into SQLite `llm_providers` / `llm_provider_models` (schema v4); the API Key is written to the system keychain per provider and only `apiKeyConfigured` is read back. A key is bound to the `baseUrl` it was saved for, so changing the protocol or address invalidates it. The default selection is maintained separately through `settings_update_llm`; `settings_test_llm` only validates the name format of an explicit candidate (v2.2, so a discovered model can be verified before import), while runs can still only use models in the saved list; results from `settings_list_models` must be saved explicitly before they become runnable. A v3 single configuration migrates one-time into one provider plus a single-model list, and the old keychain account `llm-api-key-v1` keeps serving the migrated provider. The frontend settings page can show read-only `policyVersion` / `auditKeyStatus` in real mode, and explains that AI tools are blocked while manual terminal use still works when the audit key is unavailable. LLM calls are already wired in by P3 |
| Frontend runtime | `src/lib/runtime/` derives command and event interfaces from the generated bindings; the main app defaults to mock; real is opened up per capability: `DELIVERED_COMMANDS` covers all 46 commands (including `approvalDecide`, the six provider commands, `settingsTestLlm`, `settingsListModels`, `hostsPickKeyFile`, the three upload commands, and `remoteListDir` / `transferPickSavePath` / `downloadStart` / `downloadCancel` plus `appCheckUpdate` / `appOpenReleasePage`), `channels.ai` / `channels.upload` / `channels.download` and `terminalClosed` / `auditAppended` / `sessionStatus` are delivered; `REAL_CONTRACT_READY` is `true`, and the gate is retained for future new commands |
| Frontend state management | Zustand already has runtime / hosts / workspaces stores and simulated confirmation; the workspace keeps `host` / `status` / `sessionId` per tab while connection and conversation state stays inside each `WorkspacePanel`; the audit page uses page-local state + runtime; file transfer input/output uses a workspace-local hook (`useTransfer`); terminal, AI, approval, and settings domain stores are not implemented |
| Post-connection workspace | Already merged into the main app navigation (click "Connect" on the host page → credential entry → fingerprint confirmation → workspace). Real mode can complete credential entry (this-session-only by default, optionally saved to the system keychain), unknown host challenge, real SSH session, real PTY, AI text conversation, tool proposals, per-item approval, native confirmation, execution, and audit; the file transfer drawer offers the "Browse and download" and "Upload" tabs, browsing can switch between the "list / tree" views, the directory tree expands on demand with per-branch error isolation, directories, download progress and cancel are shown, all four states (loading / empty / error / disconnected) are present, and browsing is not disabled while a transfer is in progress. Terminal bytes go straight to xterm, input only flows through the manual channel, and after remote EOF / ack timeout the panel shows "Terminal closed" and disables input; when the transport drops it enters the disconnected state and offers "Manual reconnect"; reconnecting shows no trust dialog and hard-rejects key changes, and clears old proposals and conversation scope grants. The model selector in the AI panel title bar only lists saved provider × saved model pairs, grouped by provider; selecting changes **this session only** (`ai_send_message.providerId` + `model`, writes no settings), and only "Set as default" goes through `settings_update_llm`; the panel shows "Missing API Key" and is disabled while a streaming run is in progress. Model lists are managed on the settings page only; the chat pane offers no free-text entry and no list refresh. The workspace supports tabs: one tab per host (cap 8), reconnecting the same host only focuses its existing tab; tab panels stay mounted, so switching tabs or pages keeps terminal scrollback, AI streams and pending proposals; closing a tab calls `session_close`, and closing the last tab returns to the host page. Mock can run terminal + AI conversation + approval card + read-only audit + directory browsing + upload/download end to end |
| Testing framework | Vitest + Testing Library wired in; `pnpm test` runs runtime / mock / approval / host page / workspace credential restore and conversation model switching / file transfer browsing and download / tab keep-alive and close / contract list tests |
| Product rename and data migration | The product was renamed from `SSHAI` to **Signet**, the identifier changed from `com.sshai.app` to `com.signet.app`, the crates are named `signet` / `signet_lib`, and the database is `signet.db`. `src-tauri/src/migration.rs` performs a one-time migration **before** `AppState::open` opens the database: it copies `sshai.db` and `audit.head` from the old directory, and copies the entries under the old keychain service name (audit master key / LLM API Key / host credentials) to the new service name. Copy only, never delete; skip if already present; abort startup if the database migration fails; on keychain migration failure only log and let audit fail closed. **Frozen, must not change**: HKDF info, hash-chain domain separation string, anchor HMAC domain separation string, and the `sshai` prefix of `POLICY_VERSION` — they participate in existing audit hashes, and changing them makes everything unverifiable. The version number itself is bumped by the rule table (currently `sshai-policy-p2b-2`, contract §14.29) |
| Rust tests | `cargo test --lib` runs (`build.rs` adds a Common Controls manifest for test targets, fixing 0xc0000139) |
| Software update check (v2.3) | `app_check_update` queries the latest stable release of the fixed GitHub repository `leiming2333/Signet` and compares versions, returning metadata only (`AppUpdateInfo`); it downloads nothing, installs nothing and writes no settings or audit. `app_open_release_page` opens the fixed releases page in the system browser and accepts no URL. The repository, API URL and page URL are Rust constants; requests carry no credentials, follow no redirects, time out after 10 seconds and cap the body at 512 KiB; drafts/prereleases return `noRelease`; failures return `unavailable` / `timeout` and never fake "up to date". The settings page has a "Software update" panel (check, show current/latest version and plain-text notes, open release page); the mock fault switch is `update: "none" | "available" | "unavailable"` |
| CSP / capability | A production CSP and a separate `devCsp` are configured (`default-src 'self'`, `script-src 'self'`, `connect-src ipc: http://ipc.localhost`, `object-src 'none'`, etc.). **The capability is narrowed to the minimum set**: only `core:event:allow-listen` / `allow-unlisten`, no longer `core:default` (which carries `allow-emit` / `allow-emit-to` and `allow-internal-toggle-devtools`). A contract-inventory test pins that set. The real desktop window has been checked through WebView2 CDP: `listen` / `unlisten` succeed and `session-status` is delivered. The embedded artifacts of `pnpm tauri build --debug --no-bundle` have been manually verified for scripts, styles, IPC, terminal channel, and AI channel; the release installer is still unverified |

`src/bindings.ts` is the only IPC protocol entry point; the old `src/lib/api.ts` and the unmounted `AppPrototype.tsx` / `ConnectPanel.tsx` / `components/TerminalView.tsx` have been deleted. New features reach the backend only through `src/lib/runtime/` and the generated bindings.

The standalone development entry for the runtime base modules is `/runtime.html` (`pnpm dev:runtime`). The main app `App.tsx` now uses the same runtime selection, and its default page is the host metadata page; it is still not a full product acceptance entry point.

`src/lib/runtime/real.ts` is **opened up per capability**, not a single master switch: `DELIVERED_COMMANDS` now covers all 46 contract commands (including `approvalDecide`, the six provider commands, `settingsTestLlm`, `settingsListModels`, `hostsPickKeyFile`, `transferPickLocalFile` / `uploadStart` / `uploadCancel`, `remoteListDir` / `transferPickSavePath` / `downloadStart` / `downloadCancel`, and `appCheckUpdate` / `appOpenReleasePage`), `DELIVERED_EVENTS` allows `terminalClosed` / `auditAppended` / `sessionStatus`, and `channels.ai` / `channels.upload` / `channels.download` are delivered. The gate is retained: any future command must first be implemented in the backend and added to the list, otherwise it still returns `unavailable`. `REAL_CONTRACT_READY` has been changed to `true`, but the list must not be bypassed with environment variables.

In real mode AI does **text conversation + tool calls**: `ai_send_message` resolves the provider and model as a `providerId` + `model` pair (omitting both uses the saved default selection), re-reads the address and key from SQLite and the keychain on every call, and never caches them; model replies are merged at 30 ms / 2 KiB, redacted, and sent over `channels.ai`, with `seq` contiguous and `runFinished` appearing exactly once. The system prompt is generated fixedly by Rust and explicitly tells the model "tools are only proposals and must be approved by the user; approvals cannot be bypassed; unless a tool returns real output, you must not claim something was executed". Tool calls are serial, and each call first produces a proposal and waits for approval; execution happens only in a dedicated SSH exec channel in Rust. `ai_cancel_run` is cooperative cancellation: pending proposals are cancelled uniformly by the run loop, which emits `approvalResolved`; a cancelled run does not write an assistant message. `session_close` / `session_reconnect` / `hosts_delete` / transport disconnection all clear the conversation, pending proposals, and conversation scope grants.

The settings page is usable in real mode (contract v2.0): up to 20 providers, and each provider's real fields (`label` / `kind` / `baseUrl`) and model list are persisted to SQLite (schema v4, `llm_providers` / `llm_provider_models`). The API Key goes only into that provider's system keychain account and only `apiKeyConfigured` is read back. A key is bound to the `baseUrl` it was saved for: changing the protocol or address clears the binding, the UI shows "not configured", and the key must be submitted again. `baseUrl` accepts only http/https, non-local addresses must use HTTPS, and embedded credentials in the URL and key-like query parameters are rejected (contract §6.6). The API Key input must stay uncontrolled + ref, and its DOM value must be cleared after submission regardless of success or failure. Do not invent default values for model names: absent means empty, and the user fills it in; discovery results must be saved explicitly before they can be sent; a self-test may probe a candidate that is not saved yet (v2.2). Deleting a provider also deletes its model list and keychain entry, and the deletion fails when the keychain is unavailable (fail closed). "Test connection" (`settings_test_llm`) uses only a saved provider; the candidate model may be one that is not saved yet (v2.2), and it must be disabled while the provider form has unsaved changes; the backend sends exactly one minimal request with a fixed prompt, writes no conversation or audit, redacts and truncates the preview to 200 bytes, and applies a 15-second total timeout. The model list (v2.2) has no free-text draft list: after discovery, each model is probed with `settings_test_llm` before import and only the ones that pass are saved; removing the default model is refused.

The host page manages only `HostSummary` / `HostInput` metadata and does not collect passwords, passphrases, or private-key contents. In real mode host CRUD is really persisted to `app_data_dir/signet.db`; mock mode still keeps everything in memory. `HostSummary.connection` is derived from active sessions (with a session it is `connected` and carries a `sessionId`), and `lastConnectedAt` is written back after a successful connection. Credential entry and the host fingerprint challenge happen only in the connection workspace: password / private-key passphrase are submitted via uncontrolled inputs, are this-session-only by default, and are written to the system keychain only after the user explicitly checks the box; inputs never enter a store. The old `AppPrototype.tsx`, `ConnectPanel.tsx`, `components/TerminalView.tsx`, and `src/lib/api.ts` have been deleted — do not restore these paths.

The reuse semantics of the conversation scope grant are finalized (contract v1.1 §9.3): a scope hit does not pop the native confirmation box, but the backend must perform a full recomputation (capability set, target category, risk ceiling, session generation, 15-minute TTL). The Rust side has implemented this and passed unit tests; mock still does not reuse scopes, so the "scope hit" scenario can only be accepted on the Rust side, and the frontend must not claim it has passed on that basis.

The approval card receives only `CommandProposal` / `HostSummary` and the runtime client. It only renders the backend-returned `RiskAssessment` and `allowedDecisions` and submits enumerated decisions; local results are for display only and are never cached as execution authorization. In real mode `approval_decide` triggers the Rust native confirmation; the runtime verification entry `/runtime.html` still only demonstrates the mock approval card and "simulated system confirmation" and cannot represent the real confirmation path.

Remaining risks: the full real desktop flow has been verified up to "proposal → native confirmation box → reject → audit"; the native confirmation box's "Allow" button is treated by rfd as cancel under any synthetic input, so a human must click it once on a real desktop. "Allow → real SSH execution → execution audit" is covered by an in-process real russh transport test (real handshake, password authentication, exec channel, stdout/stderr/exit code, audit on both ends). Production CSP has been verified against the release embedded artifact using the WebView2 DevTools protocol: inline scripts do not execute, external fetch is rejected by connect-src, all three entry points load, and `runtime.html` shows the disabled page in a release build; the desktop window after MSI installation, a warning-by-warning devtools console review, and the keychain flow on a real machine are still not accepted. NSIS packaging still fails due to a timeout downloading `nsis-3.13.zip`, so the only release artifact is currently the MSI. The settings page "Test connection" has been accepted in real mode for both the success and providerUnavailable paths (the self-check writes no audit); multiple providers and model lists are new in v2.0 and have not yet been manually accepted end to end on a real desktop (real keychain + real OpenAI-compatible endpoint, discovery import, per-model self-test, provider deletion). Execution-end audit is best effort, so a crash may leave a `started` record with no end record; the native save dialog, downloads on a real SSH host, and cancel-on-disconnect still need manual acceptance; overwriting an existing target on Windows has a brief non-atomic window that the contract allows. Cross-session history, remote delete/resume/recursive directory download, and read-only auto-approval are still not implemented.

## 3. Role Boundaries

### Frontend agent

Responsible for:

- React components, page views, Zustand state
- Terminal rendering, input, resize, copy and paste, backpressure
- AI conversation display, tool call cards, approval interaction
- Host list and forms
- The four states: loading, empty, error, disconnected
- Mock adapter and frontend tests

Not responsible for:

- SSH, command execution, policy, credential storage, audit writes, LLM calls
- Any "frontend preview execution"
- Modifying Rust commands or generated bindings

### Backend agent

Responsible for:

- russh connection pool, PTY, command execution, agent tool loop
- Policy engine, approval interception, native confirmation
- Audit storage, hash chain, command encryption, redaction
- Keychain, Tauri commands, events, tauri-specta
- Rust unit tests and integration tests

Not responsible for:

- React components and frontend state
- Making the final security judgment inside the webview

## 4. Security Red Lines

Violating any one of the following means the feature is not done.

1. Never write raw terminal output, AI streaming content, passwords, passphrases, private keys, or API Keys into localStorage, sessionStorage, IndexedDB, cookies, URLs, window titles, logs, or the console.
2. Password, passphrase, and API Key inputs use uncontrolled components or refs and never enter React state or Zustand. Clear them on submit, cancel, and unmount.
3. Private-key content never enters the webview. The frontend passes only the path; passphrases go to Rust only as a one-shot `CredentialInput`.
4. Bare `invoke("...")` is not allowed in components, stores, or tests. Access is only through `src/bindings.ts` and `src/lib/runtime/real.ts`.
5. Do not implement any frontend command execution, not even under names like "preview", "dry run", or "read-only execution".
6. Do not cache an "approved" state for automatic execution. Every execution is re-validated by the backend.
7. The approval UI renders only the backend-returned `allowedDecisions`. The frontend does not add or hide decisions other than security-related buttons.
8. High-risk and critical commands do not get a "same kind in this conversation" button. Native confirmation is initiated only by Rust.
9. Do not provide settings like "auto-approve everything", "turn off approvals", or "trust all commands".
10. Do not put AI text, tool results, or terminal output into `innerHTML` or `dangerouslySetInnerHTML`. Do not automatically open links, load images, or load iframes.
11. Do not treat terminal titles, OSC 52 clipboard requests, or hyperlink clicks as trusted UI actions. Confirm pastes of multi-line content.
12. Do not hand-edit the generated part of `src/bindings.ts`. Contract changes start with Rust and `contract.md`.
13. Do not add commands, events, error codes, or fields without updating the contract. When an interface is missing, list the requirements first.
14. Do not weaken CSP, Tauri capabilities, or the devtools restrictions of release builds.
15. Do not enable telemetry, crash reporting, or sending context to third parties by default. The use of remote models must be explained on the settings page.
16. Mock must not execute real commands, store real secrets, or write persistent storage.

## 5. Contract Change Process

1. Write the added or modified commands, inputs, returns, errors, events, and stages clearly in `contract.md`.
2. Define the types and commands on the Rust side, adding parameter validation, permission checks, and tests.
3. Export `src/bindings.ts` with tauri-specta; confirm the diff contains only the expected changes.
4. Update the mock adapter and the contract list tests.
5. The frontend consumes the new bindings. Hard-coding command names in the frontend ahead of the backend is forbidden.
6. Breaking changes bump the contract version, and require updating the PRD, the AGENTS status table, and the migration notes.
7. If the current task needs only the frontend and the contract lacks an interface, submit a list of "interfaces needed". Do not bypass the security path with fake data.

After generating the bindings, keep "auto-generated, do not edit" in the file header. If generator support and Channel support are incompatible, hand-written thin wrappers may live only in `src/lib/runtime/` and must be covered in the contract tests; do not mix them into the generated file.

## 6. Frontend Structure Conventions

### 6.1 Layering

```text
src/
  bindings.ts              Generated IPC types and calls (the only protocol entry point)
  lib/
    runtime/
      types.ts              BackendClient interface, commands + event subscriptions
      real.ts               Tauri implementation that calls the bindings
      mock.ts               In-memory mock implementation
      index.ts              Selects real or mock based on the environment
    errors.ts               Maps error codes to user-facing messages
    redaction.ts            Display-layer fallback only; does not replace backend redaction
  stores/                   Zustand stores, split per domain
  components/               Reusable presentational components; do not call runtime directly
  pages/                    Page-level components; compose stores and presentational components
  App.tsx                   Routing and global layout
```

Rules:

- Components only read stores and props; they do not `invoke` or `listen` directly.
- Event subscriptions are centralized in store initialization or in `lib/runtime`; components do not each register global events.
- The terminal is the exception: an xterm instance may hold a terminal channel, but channel creation and ack go through runtime.
- Mock and real implement the same `BackendClient` interface. When the interface changes, change both sides together; type checking must fail at compile time, not at runtime.

### 6.2 State Management

- Use Zustand, not Redux, and do not copy server data into a second global state.
- One store per domain: `hosts`, `sessions`, `terminal`, `chat`, `approvals`, `audit`, `settings`.
- Terminal byte streams do not go into Zustand. xterm keeps its own buffer; the store holds only attachment metadata and connection state.
- AI streaming text is merged per frame before being written to the store, to avoid one global render per delta.
- Secrets never enter a store. Credentials appear only as the `configured` and `persisted` booleans.
- Approval state is authoritative from backend events. A `pending` entry in the store is only a display copy and does not constitute execution authorization.

### 6.3 Component Delivery Order

Deliver one page or module at a time. Structure first, then code.

Before each delivery, state:

1. The page or module name, and which stage it belongs to.
2. The component tree, marking container components and presentational components.
3. The commands, events, store fields, and types it depends on.
4. How the four states (loading, empty, error, disconnected) are expressed.
5. What this delivery does not do, to avoid scope creep.

Recommended order:

1. App shell, navigation, runtime selection, error reporting
2. Host list and host form
3. Credential entry and connection flow
4. Terminal view and backpressure
5. AI conversation and tool calls
6. Approval card and native confirmation result display
7. Audit list, detail, verification
8. Settings page
9. Reconnect after disconnection and global state polish

### 6.4 Component Rules

- Presentational components do not call runtime, do not read global stores, and only receive props and callbacks.
- Container components handle fetching, subscriptions, and error mapping.
- Approval buttons render only from `risk.allowedDecisions`. Do not write local inferences such as `if (risk.level !== "critical")`.
- Render command and result previews with `<pre>` or monospace text, preserving newlines and not parsing HTML.
- Password, passphrase, and API Key inputs use uncontrolled components; clear the DOM value and the ref after submission.
- Dialogs use the native `<dialog>` or a self-built component that passes accessibility requirements, with a focus trap and Esc behavior.
- Every async operation has an in-progress state to prevent duplicate submission.
- Do not create channels or subscribe to events inside render functions.

## 7. Testing Gate

A new feature without corresponding tests does not count as done.

### 7.1 Frontend Must Cover

- High-risk proposals: no conversation scope grant button is rendered; calling scope directly yields `decisionNotAllowed`.
- Rejection path: no executing state appears after rejection, and the audit view shows the proposal and approval records.
- Native confirmation: allowOnce does not show "executing" before confirmation; after cancel it shows rejected.
- Reconnect after disconnection: the disconnected banner appears, input is disabled, a new session exists after reconnect, and old approvals and pending proposals are invalidated.
- Mock full flow: add host, connect, unknown host confirmation, terminal input, AI proposal, approval, audit.
- Secret handling: DOM values are cleared after credential submission; storage and console assertions contain no secrets.
- Terminal backpressure: cumulative ack, 1 MiB window, close on timeout.
- AI event ordering: duplicate seq ignored, out-of-order ignored, `runFinished` handled only once.
- Contract list: every command in the bindings has a handler in mock; there is no bare `invoke` under `src`.

### 7.2 Backend Must Cover

- Policy: `allowedDecisions` for high-risk and unknown commands contains no scope; the rejection path does not execute.
- Approval: expiry, duplicate decisions, different decisions, command hash changes, native confirmation cancel.
- Conversation scope grant: key derivation, TTL, clearing on reconnect, high-risk does not hit.
- Terminal: backpressure window, ack timeout, channel disconnect, PTY replacement.
- Audit: hash chain, ciphertext, tamper detection, key unavailable.
- Redaction: keys, tokens, control characters, oversized results.
- Host key: unknown host challenge, hard rejection on change.

### 7.3 Manual Acceptance

At the end of every stage, manually walk through the corresponding items in `PRD.md` §11.2 at least once. The mock full flow must run end to end even when the real backend is not started.

## 8. Common Commands

`README.md` and `package.json` are authoritative. In the current repository:

```bash
pnpm install
pnpm dev            # Vite frontend
pnpm dev:runtime    # Standalone runtime / mock verification entry, dev builds only
pnpm dev:workspace  # Post-connection workspace (terminal + AI + approval) standalone entry
pnpm typecheck      # Strict frontend type checking
pnpm test           # runtime / mock / simulated confirmation tests
pnpm test:watch     # Interactive tests
pnpm tauri dev      # Desktop app
pnpm build          # Frontend type check and build
pnpm tauri build    # Desktop packaging
```

The Rust side lives in `src-tauri/`:

```bash
cargo check
cargo test
cargo clippy -- -D warnings
cargo fmt --check
```

When adding scripts, update this section and the README at the same time. Do not assume CI exists.

## 9. Definition of Done

A task counts as done only when all of the following hold:

1. Behavior matches `PRD.md` and `contract.md`, with no undocumented protocol surface added.
2. All security red lines are satisfied, and the four check categories — approval, secrets, terminal output, AI text — have tests or explicit manual verification records.
3. The four states (loading, empty, error, disconnected) are implemented, not just the happy path.
4. Type checking passes: `pnpm exec tsc --noEmit`, and `cargo check` on the Rust side.
5. The relevant tests pass, and the new tests cover this behavior.
6. No secrets, raw terminal text, or raw AI text were written into storage, logs, URLs, or the console.
7. No files unrelated to the task were modified; no opportunistic refactoring was done.
8. The affected documentation was updated: contract, status table, README, migration notes.
9. The delivery notes state clearly: what changed, what was not done, how it was verified, and the remaining risks.

## 10. Delivery Notes Template

```text
Module:
Stage:
Component structure:
Required commands / events / stores:
Implemented in this delivery:
Not implemented in this delivery:
How it was verified:
Remaining risks:
```

Do not replace the above content with "done" or "no problems".

## 11. Common Mistakes

- Writing the UI first and adding the interface later, which leaves the frontend calling a command that does not exist.
- Writing `approval_decide` as `approve: boolean`.
- Caching `approved` in a component and executing directly, bypassing backend re-validation.
- Judging dangerous commands with a substring blacklist.
- Concatenating terminal output into error messages or logs.
- Storing the API Key in Zustand to make "retry" convenient.
- Simulating approval with a plain `setTimeout` in mock, skipping native confirmation.
- Reusing the old `sessionId` and old authorization scope after disconnection.
- Adding automatic reconnect and automatic execution retry for a "smoother experience".
- Treating the generated file `src/bindings.ts` as a hand-written file.
- Using `tauri::async_runtime::spawn_blocking(|| rfd::FileDialog::new().pick_file())` to open a native file picker. On Windows this hits two traps: rfd calls `CoInitializeEx`/`CoUninitialize` every time, and blocking-pool thread reuse unbalances the COM apartment; without a parent the dialog has no owner window and may open **behind** the app window. The correct approach is in `commands.rs::pick_file_owned`: spin up a **dedicated thread** for each dialog, bind the main window with `set_parent`, and distinguish "the dialog never opened" from "the user cancelled" by elapsed time — `pick_file()` collapses both into `None`, and without this distinction it silently fails forever.
