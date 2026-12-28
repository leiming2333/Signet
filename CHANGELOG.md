# Changelog

[中文版](CHANGELOG.zh-CN.md)

This file records notable changes to Signet. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

> `0.1.x` is **SSHAI** before the rename (identifier `com.sshai.app`); `0.2.0` onward is **Signet**.

## [Unreleased]

### Changed

- **English documentation is now the default**: `README.md`, `PRD.md`, `contract.md`, `AGENTS.md`, `CHANGELOG.md`, `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `docs/security-model.md` and `.github/PULL_REQUEST_TEMPLATE.md` are written in English, and the Chinese translations moved to the matching `*.zh-CN.md` files, each linking back to its English original. The GitHub issue templates and `config.yml` are English too, with the Chinese forms kept as `.github/ISSUE_TEMPLATE/*.zh-CN.yml`. Contract §14.32 (frameless window and custom title bar) and §14.33 (software update check) were ported into the English document, and the v2.1 SSH-config import and v2.2 model self-test records were completed there, so the default contract no longer lacks content that only existed in Chinese.

## [0.4.0] - 2026-12-22

### Added

- **Import from SSH config (contract v2.1)**: the hosts page gains "Import from SSH config", a read-only preview of candidates in `~/.ssh/config` (alias, address, port, username and private-key path). `hosts_import_ssh_config` reads only the fixed path; `Include` is restricted to the `~/.ssh` subtree (depth ≤ 4, at most 16 files) and neither reads private-key contents nor writes the database or opens a connection; a missing file returns `found: false`. Ticked candidates are created one at a time through the existing `hosts_create`, so label conflicts, field validation and credential rules stay unchanged; hosts that already exist and candidates without a username cannot be imported, and one failed entry does not stop the rest.
- **Frameless window and custom title bar**: the native window decorations are removed and `TitleBar` draws the title bar itself (drag, double-click maximize, minimize / toggle maximize / close); non-Tauri environments do not render it. The capability is narrowed to a minimal set (event listeners plus five window commands).
- **Software update check (contract v2.3)**: the settings page gains a "Software update" panel that uses `app_check_update` to read the latest stable release of `leiming2333/Signet` on GitHub, shows the current version, latest version and release notes, and offers "Open release page" (`app_open_release_page`) so the user can download and install in the system browser. Scope stops at checking and opening the fixed page: the repository, API URL and releases-page URL are Rust constants, requests carry no credentials, follow no redirects, time out after 10 seconds and cap the body at 512 KiB; drafts/prereleases return `noRelease`; failures return `unavailable` / `timeout` and never fake "up to date". Nothing is downloaded, installed, or written to settings or audit. Command count 44 → 46.
- **Tabbed workspace**: one tab per host, capped at 8; reconnecting the same host only focuses its existing tab. Tab panels stay mounted, so switching tabs or visiting audit/settings and coming back keeps terminal scrollback, AI streams and pending proposals. Closing a tab closes only its session; closing the last tab returns to the host page. Each tab shows its own state (connecting / awaiting input / connected / disconnected / failed).
- New `workspaces` store and `WorkspaceView` / `WorkspaceTabs` containers; `WorkspacePanel` gains `active` and `onStatusChange` without changing connection, approval or audit logic.
- If a tab is closed while its connection is still in flight, `useConnectionFlow` retires the late session or rejects the pending host-key challenge, so no orphan session is left behind.

### Changed

- **Model import is now "probe first, save only what passes" (contract v2.2)**: the settings page has no free-text model entry, no draft list and no "save model list" button. Models can only come from `settings_list_models` discovery and are imported as a ticked subset or all at once; each one is probed with `settings_test_llm` before import, only the ones that pass are written to the saved list (immediately), and failures are listed with their reason. An import can be stopped midway and the models that already passed are still saved. Removing a model is also immediate, and the current default model still cannot be removed.
- An explicit `settings_test_llm` candidate no longer has to be in the saved list; only the model-name format is validated (1–128 characters, no control characters), so discovery results can be verified before import. `ai_send_message` is unchanged: runs still accept only models in the saved list. When discovery is unavailable (`source: "unavailable"`), the page states that no model can be added instead of claiming "there are no models".

### Documentation

- The PRD moves tabs from non-goals into scope and adds TERM-11 to TERM-14 plus a manual acceptance item; README and AGENTS describe the tab behaviour and store layout.

## [0.3.2] - 2026-12-07

### Fixed

- **macOS bundling**: `export_bindings` is a developer tool and must not ship in the app. Living under `src/bin`, it was treated as a second app binary, and macOS bundling failed because that file was never built. It is now excluded from normal builds through `required-features = ["export-bindings"]`; regenerate bindings with `cargo run --bin export_bindings --features export-bindings`.

## [0.3.1] - 2026-12-07

### Fixed

- **Linux / macOS release builds**: the Windows Common Controls linker argument in `build.rs` now only applies to Windows targets. It used to be passed unconditionally to `cc` / `clang`, whose Linux and macOS linkers treated it as a file path and failed the release link step.

## [0.3.0] - 2026-12-07

### Added

- **Multiple providers and model lists (contract v2.0, breaking)**: the settings page stores up to 20 model providers, each with its own name, protocol, base URL, API key and model list, plus one default provider + model selection. Models can be added and removed by hand, or discovered from the provider and imported one by one or all at once; only saved models can be sent or self-tested.
- Six new commands — `settings_create_provider` / `settings_update_provider` / `settings_delete_provider` / `settings_set_provider_api_key` / `settings_clear_provider_api_key` / `settings_update_provider_models` — replace `settings_set_api_key` / `settings_clear_api_key`. `AppSettings.llm` becomes `LlmSettings` (`providers` / `defaultProviderId` / `defaultModel`), and `ai_send_message`, `settings_test_llm` and `settings_list_models` gain `providerId`. The command count goes from 39 to 43.
- Database schema v4 adds `llm_providers` and `llm_provider_models`; the v3 single configuration migrates one-time into one provider plus a single-model list, and the old keychain account `llm-api-key-v1` keeps serving the migrated provider. The schema bump and the data move share one transaction, so a failure keeps the v3 version and rows for a retry; on a v4 database the old key is only copied while some provider still references that account, and after the migrated provider is deleted the next startup no longer copies it back.
- Every provider's API key uses its own keychain account and is bound to the `baseUrl` it was saved for; changing the protocol or address shows "not configured" and requires submitting it again. Deleting a provider also deletes its model list and keychain entry.
- The settings page adds provider templates (Ollama / OpenAI / DeepSeek / OpenRouter / custom), model-list editing, discovery import, per-model self-test and default-model selection; the workspace model picker now lists saved models grouped by provider, applies a choice to this session only, and writes settings only through "Set as default".
- `src/lib/settings/provider-templates.ts` replaces `model-presets.ts`; the mock mirrors providers, model lists, endpoint binding and discovery rules.

### Fixed

- **API key bound to its endpoint (v1.9)**: editing `baseUrl` no longer sends the stored key to the new host. Saving a key records the then-current endpoint, a `baseUrl` change clears the binding, and `apiKeyConfigured` requires both "the keychain has a key" and "the endpoint matches", so the user must submit it again.
- **Capability narrowed to the minimum set**: `core:default` brought `core:event:allow-emit` / `allow-emit-to` and `core:webview:allow-internal-toggle-devtools`; only `core:event:allow-listen` / `allow-unlisten` remain, pinned by a contract test.
- **AI ordering guard wired into the real channel**: dedupe, dropping out-of-order frames and the single `runFinished` only applied to the mock; real used a bare channel, so duplicate frames appended text twice and a second `runFinished` closed a live run.
- **Event listeners filter by the current session**: `session-status` / `terminal-closed` never compared `sessionId`, so another session disconnecting wiped the current workspace.
- **Leaving the workspace no longer strands a session or a run**: unmount cancels an in-flight run and releases the channel; the connect screen's "back to hosts" goes through the same exit path and no longer skips `session_close`.
- **Policy missed command substitution**: `$(...)` / backticks inside double quotes, `>(cmd)` / `< <(cmd)` process substitution were treated as plain text, so `echo "$(rm -rf /home/user)"` was scored low risk and offered a "same kind in this conversation" grant. These constructs now fail closed to `high` with no scope.
- **Redirection targets took part in neither risk nor the scope key**: `echo ok > ~/.ssh/authorized_keys` and `cp evil ~/.bashrc` were "medium + scope-eligible", and the scope key came from the command name alone, so one grant approved for `/tmp` could be reused for writing login credentials. Persistence paths (`~/.ssh`, shell startup files, crontab spool, systemd/autostart, `/root`, `~/.config`, `~/.local/bin`) are now always `high` and not scope-eligible, and `targetFamily` is derived from the write destination.
- **`2>&1` was scored as a file write**: `ls -l 2>&1` picked up `WriteFile` and moved to medium risk; descriptor duplication and closing no longer count as writes.
- **The audit anchor could be rolled back by the next append**: `append` overwrote `audit.head` unconditionally, so after a tail deletion a single normal write rewound the anchor to a smaller `seq`, `verify` went back to `valid: true`, and the evidence vanished for good. `append` now compares against the anchor first and returns `AuditError::Truncated` — refusing the write — when the anchor is ahead or the ledger is non-empty without one; `reconcile_head` no longer rebuilds a missing anchor over stored rows.
- **Startup log silently disabled**: `startup_log_path` returned `None` when `LOCALAPPDATA` was empty, disabling the startup log and panic hook (exactly the case that code exists to cover) and panicking the corresponding test in environments without that variable. It now falls back to `%USERPROFILE%\AppData\Local`; macOS / Linux likewise ignore empty values.

### Other

- `tsconfig.node.json` is wired into the build through `references`, so `vite.config.ts` is type-checked for the first time (output goes to `node_modules/.tmp`, not the source tree)
- The contract's two contradictory audit pagination limits are unified at 1–200, and the mock's cap moved from 100 to 200
- The settings page's API key `maxLength` went from 8192 to 4096 to match the backend

### Pending

- Manual click-through acceptance of "Allow → real SSH execution → execution audit" on a real desktop (the deny path already works)
- Real-machine keychain persistence flow: save → restart → connect directly → overwrite → clear
- MSI install / uninstall and upgrade-path acceptance; NSIS packaging (currently timing out downloading `nsis-3.13.zip`)
- Cross-session chat history, remote delete, resume, recursive directory download, automatic pass for read-only tools
- P1e: wire the `read_file` / `list_dir` tool foundation into the existing policy, approval and audit chain

## [0.2.0]

The product was renamed from **SSHAI** to **Signet**, and the identifier changed from `com.sshai.app` to `com.signet.app`.

### Added

- **Host management**: CRUD, SQLite persistence, local filtering by name / address / username, live connection status via `session-status`
- **SSH connections**: russh transport, password and private key authentication, fingerprint challenge for unknown hosts, hard rejection of changed keys
- **Interactive terminal**: real PTY, 1 MiB unacknowledged window backpressure, cumulative ack, close after 30 seconds without ack; paste containing newlines or over 4 KiB needs confirmation
- **AI chat**: Ollama NDJSON and OpenAI-compatible SSE streaming, contiguous `seq`, a single `runFinished`, cooperative cancellation
- **AI tool calls**: serial proposals → per-item approval → native Rust confirmation → execution on a separate exec channel → redacted result returned to the model; at most 4 model requests / 8 tool calls per run
- **Approval system**: `ApprovalService` state machine, 120-second TTL, 15-minute conversation scope grants, idempotent decisions, policy recomputation and command hash checks before execution
- **Audit chain**: append-only table (SQLite triggers) + HMAC-SHA256 chain + AES-256-GCM command ciphertext + `audit.head` anchor; filtering by type, decision, host, session ID and time range, plus hash chain verification
- **File transfer**: SFTP single-file upload, directory browsing (flat list plus lazy tree), single-file download; one transfer slot per session, local paths stay in Rust
- **Settings**: Ollama / OpenAI-compatible provider switch, real model list query, one-time API key submission (keychain only), minimal connectivity self-check
- **Data migration**: on first launch as Signet, one-time copy of the old database, audit anchor and keychain entries; copy only, never delete or overwrite

### Changed

- Contract upgraded to v1.8; all 39 commands / 3 events / 45 error codes delivered, `REAL_CONTRACT_READY = true`
- The workspace opened from "Connect" on the hosts page is now part of the main app navigation; `/workspace.html` and `/runtime.html` remain as standalone debugging entries
- Model selection in the AI panel is split into "select (this session only)" and "set as default (writes settings)"
- `src/bindings.ts` is now generated by tauri-specta and must not be edited by hand

### Security

- Production CSP takes effect (`default-src 'self'`, `script-src 'self'`, `connect-src ipc: http://ipc.localhost`, `object-src 'none'`); the bundled artifact was verified to block inline scripts and external `fetch`
- An unacknowledged window timeout closes the terminal and emits `terminal-closed` (`ackTimeout`) with no automatic reconnect
- When the audit master key is unavailable, AI tool execution fails closed; the manual terminal still works and shows a warning
- The "Allow" button in the confirmation dialog is treated as cancel by rfd under synthetic input. This does not weaken security (it fails closed) but requires a human click

### Removed

- The old prototypes `AppPrototype.tsx`, `ConnectPanel.tsx`, `src/lib/api.ts` and the old `components/TerminalView.tsx`
- The prototype `ssh_*` commands and `src-tauri/src/legacy/`

### Known issues

- The execution-end audit is best effort; a crash can leave `started` without an end record
- Overwriting an existing download target on Windows has a brief non-atomic window that the contract permits
- Directory browsing returns at most 2000 entries per call; no resume, no recursive directory download
- Every tool, including read-only ones, needs human approval; there is no automatic read-only pass

## [0.1.0] — SSHAI

The first runnable baseline: app shell, host metadata page, runtime / mock base module, connected workspace, read-only audit page, and the initial PRD / contract / bindings scaffolding.

[Unreleased]: https://github.com/leiming2333/Signet/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/leiming2333/Signet/releases/tag/v0.2.0
[0.1.0]: https://github.com/leiming2333/Signet/releases/tag/v0.1.0
