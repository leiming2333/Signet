# PRD: Signet AI-Native SSH Client

[中文版](PRD.zh-CN.md)

- Version: 0.1
- Date: 2026-11-25
- Status: Target design, Phase 0 baseline
- Related documents: `contract.md`, `AGENTS.md`, `src/bindings.ts`

This document describes the target product; it does not mean the current code already has these capabilities. For current implementation status, see the status table in `AGENTS.md`.

## 1. Product Definition

Signet is a local desktop SSH workspace. Users can connect to servers and use a terminal like any ordinary SSH client; they can also let the AI read redacted context, diagnose problems and propose commands, and then decide whether to execute them.

The AI cannot connect to servers directly, nor execute commands directly. It can only propose. The actual policy evaluation, approval interception, command execution and audit writes all happen on the Rust side.

The product does not aim to "let the AI run operations fully automatically". It solves this: put diagnosis, command explanation, approval and audit in a single window, while letting the user know clearly what the AI wants to do, why it wants to do it, and where the risk is.

## 2. Target Users

| User | Scenario | What they care about most |
|---|---|---|
| Independent developer | Manages one or two VPSes, occasionally troubleshoots service failures | Fast, few window switches, no accidental data loss |
| SRE / on-call engineer | Locates production incidents quickly and performs controlled fixes | Commands are explainable, approvals are traceable, disconnect does not lose context |
| Security or compliance reviewer | Reviews afterwards what the AI proposed and who approved what | Read-only, tamper-evident, can see risk and return codes |

## 3. Product Principles

1. Humans decide execution. The AI can propose, explain and rank, but it cannot press execute for the user.
2. Trust nothing by default. The LLM, terminal output, AI text and the webview can all be wrong or compromised.
3. Least privilege. The scope in which read-only tools are auto-released must be small; write operations, privilege escalation, network egress, package management and service control must each be evaluated separately.
4. Local first. Host metadata, audit and conversations stay on the local machine by default; the model is user-selectable and Ollama is supported.
5. Fail closed. When the audit key is unavailable, the policy engine fails, or native confirmation cannot open, AI execution stops; do not fall back to "run it first and sort it out later".
6. Explainable. The approval card must state purpose, risk, impact scope and rollback method; when there is no rollback method, explicitly write "no automatic rollback".

## 4. Goals and Non-Goals

### 4.1 MVP Goals

- Host management: list, create, edit, delete, connection status, credential status.
- Terminal: connection, PTY, input, resize, copy and paste, disconnect, manual reconnect.
- Tabbed workspace: one tab per host; switching tabs or pages never rebuilds the terminal or conversation channel.
- AI conversation: per-session isolation, streaming output, cancellation, tool call display, command proposals.
- Approval: risk level, capability tags, impact scope, rollback method, three-tier decision, native confirmation.
- Audit: read-only list, details, hash chain verification, tamper alerts.
- Mock mode: works without the Rust backend and covers every interaction.
- Every page covers the loading, empty, error and disconnected states.

### 4.2 Non-Goals

- SFTP deletion, resumable transfer, recursive directory download (single-file upload, directory browsing and single-file download were delivered with P4/P5, see §6.7)
- Remote file editing, drag-and-drop upload/download
- Port forwarding, jump host chain orchestration
- Split view, multiple windows
- Team sharing, cloud sync, remote audit
- Scheduled tasks, batch execution, unattended automatic repair
- Mobile
- Any command execution implemented in the frontend, even when it is called "preview execution"
- Training on or uploading user terminal content
- Telemetry, crash reporting or usage statistics enabled by default

## 5. Core Flows

### 5.1 Adding a Host and the First Connection

1. The user fills in label, host, port, username and authentication method. For private key authentication only the path is entered; private key content is never pasted.
2. The user enters the password or private key passphrase. The input does not enter React state and is cleared immediately after submission.
3. The backend connects to the host. An unknown host returns a fingerprint challenge and `known_hosts` is not written automatically.
4. The user verifies the SHA-256 fingerprint and chooses "Trust and save" or "Cancel".
5. After trust, a session is established and the workspace opens. When the host key changes, only a rejection is shown; no ignore button is provided.

Failure branches: missing credential, authentication failure, network unreachable, timeout, host key change. Each error has a corresponding recovery action; it must not just display "connection failed".

### 5.2 Daily Terminal Use

1. Select a host and establish a session.
2. Open the PTY; the terminal size follows window changes.
3. The user types, pastes and copies. A single paste containing newlines or larger than 4 KiB requires a second confirmation; nothing is written to the PTY before confirmation.
4. When the remote closes or the network drops, the terminal keeps the last frame, and the top of the view shows the disconnect reason and a reconnect button.
5. Reconnect creates a new session; the old session, old approval scope and pending proposals all become invalid.

### 5.3 AI Diagnosis

1. The user describes the problem in the AI panel.
2. The backend assembles context from the current session's redacted system information, tool results and conversation history; it does not accept raw terminal text uploaded by the frontend.
3. The model streams its output. Tool calls show name, parameter preview, status and redacted result.
4. When the model proposes a command, a `CommandProposal` is generated containing risk, capability tags, impact scope and rollback method.
5. When approval is required, the approval card appears; read-only tools that need no approval are decided by policy and marked "read-only auto-released" in the UI.
6. After the user approves, Rust re-validates policy and the command hash, raises native confirmation, then executes and writes the audit.
7. If the user rejects or times out, the model receives the rejection result and can continue explaining or propose an alternative; it cannot bypass approval to execute the original command.

### 5.4 Critical Approvals

For critical and severe commands the approval card only shows "This time only" and "Reject". There is no "Same category in this conversation" button and no "auto-approve all" switch. After clicking "This time only", Rust raises a native confirmation dialog showing command, risk, impact scope and rollback method. Cancelling the native dialog means rejection.

### 5.5 Same-Category Grant for This Conversation

Medium and low risk commands may request "do not ask again for the same category in this conversation". The grant is stored by the backend and bound to session, conversation, tool, capability set and target category, expiring after 15 minutes by default. Even when a grant is hit, the command hash and policy are re-validated, and the UI shows "authorized for this conversation"; it must not be presented as ordinary automatic execution.

### 5.6 Disconnect and Reconnect

1. When the connection drops, `session-status` is sent with state `disconnected` or `failed`, including the reason and whether a retry is possible.
2. Terminal input is disabled and a reconnect button is shown. AI input is disabled with a notice that the session is disconnected.
3. The user clicks reconnect. The backend re-authenticates; if the credential has been cleared, it returns `credentialRequired` and the frontend shows the credential input again.
4. A successful reconnect returns a new `sessionId`. The frontend re-attaches the terminal, refreshes the AI conversation and clears the old approval scope.
5. A failed reconnect keeps the terminal frame and the error reason, and allows another retry.

### 5.7 Viewing the Audit

1. Open the audit page and filter by time, host, type and decision.
2. The list shows only the redacted command, risk, decision, return code and chain status.
3. Details show the entry hash, the previous hash, the confirmation method, the grant scope and the verification result.
4. A "Verify integrity" button is provided. When a broken chain is found, the index of the first broken link is displayed and no repair button is offered.
5. The audit page has no operation to edit, delete or rebuild the chain.

### 5.8 Mock Mode

1. Switch to mock through an environment variable; the development environment defaults to mock.
2. Hosts, sessions, terminal, AI stream, approvals and audit are all simulated by in-memory adapters.
3. The scenario panel can trigger disconnect, unknown host, critical proposal, model rate limiting and audit chain breakage.
4. Mock does not execute real commands, does not store real passwords, passphrases or API Keys, and resets on refresh.

## 6. Functional Requirements

### 6.1 Host Management

| ID | Requirement | Acceptance |
|---|---|---|
| HOST-01 | The host list shows label, address, user, authentication method, credential status and connection status | Connection status updates with `session-status`; the list is searchable |
| HOST-02 | Creating a host validates label, host, port, username and private key path | Invalid input is flagged next to the field; it is not sent to the backend |
| HOST-03 | Edit a host; changing the authentication method or private key path clears the old credential | After saving, the credential status becomes not configured and the user is prompted to enter it again |
| HOST-04 | Confirm before deleting a host; deletion is prohibited while a session is active | When the backend returns `hostInUse`, the UI explains why and offers no force delete |
| HOST-05 | Set, clear and query credential status; never display a saved secret | After setting, only "configured" is shown; the input is cleared after submission |
| HOST-06 | Credentials can be kept in memory only or written to the system keychain | Not persisted by default; when the keychain is unavailable, a this-time-only option is offered |
| HOST-07 | Show known_hosts fingerprints; the first connection must be confirmed by a human | Unknown hosts are never trusted automatically; a key change can only be rejected |
| HOST-08 | The host page covers the loading, empty, error and disconnected states | All four states have explicit copy and recovery actions |

### 6.2 Terminal

| ID | Requirement | Acceptance |
|---|---|---|
| TERM-01 | Establish an SSH session and handle three outcomes: connected, host key confirmation required, rejected | Unknown hosts show a fingerprint card; a changed host only shows rejection |
| TERM-02 | Open a PTY and display the terminal | An attach failure shows an error and a retry; never a silent blank view |
| TERM-03 | Keyboard input and paste are written to the terminal | Multi-line or large pastes require a second confirmation; input length is validated again by the backend |
| TERM-04 | Window changes sync the PTY size | Consecutive resizes are debounced; out-of-range values are clamped by the backend |
| TERM-05 | Copy selected text | Writes only to the system clipboard, does not go through the backend, does not write logs |
| TERM-06 | Large output loses no bytes and does not freeze the UI | The 1 MiB burst test passes; when acks lag, the backend pauses reading |
| TERM-07 | Manually detach the PTY or close the session | detach closes the shell and keeps SSH; close closes the session and the terminal |
| TERM-08 | The disconnected state is visible | A top banner shows the reason, retry count and reconnect button; input is disabled |
| TERM-09 | Manual reconnect and re-attach | New `sessionId` after reconnect; the old terminal is cleared or marked as replaced; the old approval scope becomes invalid |
| TERM-10 | Terminal output is treated as untrusted content | It goes only to xterm; no DOM, log or storage writes; OSC 52 clipboard writes are disabled |
| TERM-11 | Tabbed workspace: one tab per host | Reconnecting the same host only focuses its existing tab; the cap is 8 tabs with an explicit message |
| TERM-12 | Tabs stay alive | Switching tabs or visiting audit/settings and coming back keeps terminal scrollback, AI streams and pending proposals |
| TERM-13 | Closing a tab affects only that session | Closing calls `session_close` and removes the panel; closing the last tab returns to the host page |
| TERM-14 | Tab connection state is visible | Connecting / awaiting input / connected / disconnected / failed each have their own status dot, never a shared global state |

### 6.3 AI Conversation

| ID | Requirement | Acceptance |
|---|---|---|
| AI-01 | One conversation per SSH session; the conversation is cleared after the session closes | `ai_conversation_get` can restore the current session's history; after closing it returns `notFound` |
| AI-02 | Stream model output | `assistantDelta` is merged for display; `assistantMessage` corrects the full text; duplicate seq values are ignored |
| AI-03 | Cancel a run | No new events after cancellation; pending proposals are handled as rejected; the input box is restored |
| AI-04 | Show tool calls | Show tool name, parameter preview, status, duration and redacted result; never show raw secrets |
| AI-05 | Show command proposals | The proposal card includes purpose, command, risk, capabilities, impact, rollback and validity period |
| AI-06 | Model errors are recoverable | Not configured, authentication failure, rate limiting, unreachable and context too large each have their own message |
| AI-07 | Context boundaries are explicit | The frontend sends only user text; terminal content and tool results are redacted and assembled by the backend |
| AI-08 | AI text is rendered safely | Plain text or safe Markdown; `dangerouslySetInnerHTML` is not used; links are not opened and images are not loaded automatically |
| AI-09 | Model settings | Supports multiple OpenAI-compatible and Ollama providers, each with its own model list; the API Key is written only to the keychain and the UI only shows whether it is configured |

### 6.4 Approval

| ID | Requirement | Acceptance |
|---|---|---|
| APR-01 | The approval card shows command, purpose, risk, impact scope, rollback method, host and validity period | Missing fields show "not provided"; they must not be left blank |
| APR-02 | Render only the `allowedDecisions` returned by the backend | Buttons the backend did not grant do not appear; the frontend does not infer on its own |
| APR-03 | Critical and severe commands do not offer a scope grant | The card only has "This time only" and "Reject"; a forged scope request returns `decisionNotAllowed` |
| APR-04 | All AI command authorizations go through Rust native confirmation | A system confirmation appears after clicking "This time only"; nothing executes after cancellation |
| APR-05 | Rejection takes effect immediately | No execution record after rejection; the audit has two entries, proposal and approval |
| APR-06 | Proposals expire after 120 seconds | Buttons are disabled when the countdown ends; the backend returns `approvalExpired` |
| APR-07 | Conversation scope grants are maintained by the backend | Even on a grant hit the command hash is validated; the grant becomes invalid on reconnect, on session close and after 15 minutes |
| APR-08 | Repeated decisions are idempotent | The same decision returns the existing result; a different decision returns `approvalAlreadyDecided` |
| APR-09 | No bypass switch is provided | The settings page has no "auto approve", "release all" or "disable approval" option |
| APR-10 | The approval process writes audit records | Records the requested decision, the final decision, the confirmation method, the grant scope and the result |

### 6.5 Audit

| ID | Requirement | Acceptance |
|---|---|---|
| AUD-01 | Audit is read-only | No edit, delete or rebuild-chain buttons; the backend has no corresponding command |
| AUD-02 | List and filtering | Filter by host, session, type, decision (outcome) and time; pagination of 50 |
| AUD-03 | Details | Show the redacted command, command hash, risk, decision, return code, duration, and the previous and next hashes |
| AUD-04 | Integrity verification | Verifies seq continuity, prev_hash, HMAC and ciphertext hash; shows the index of the first broken link |
| AUD-05 | Tampering and key-unavailable notices | A broken chain shows a red warning; when the key is unavailable, new AI execution is prohibited |
| AUD-06 | No secret leakage | The list and details do not show raw command ciphertext, passwords, private keys or API Keys |

### 6.6 Settings and Mock

| ID | Requirement | Acceptance |
|---|---|---|
| SET-01 | Manage multiple model providers (up to 20), each with a name, protocol, base URL and model list | Labels are case-insensitively unique; URL and protocol are validated before saving; non-local addresses must use HTTPS; a new provider never takes over the default automatically |
| SET-02 | Set an API Key per provider | One-time input, cleared after submission; only `apiKeyConfigured` is shown; the key is bound to the base URL it was saved with, so changing the address or protocol requires submitting it again |
| SET-03 | Ollama local models | Default address `http://127.0.0.1:11434`; API Key is not required; templates only fill the form and never contact the network |
| SET-04 | Show audit key status | When unavailable, both the settings page and the audit page show a warning |
| SET-05 | Model lists and default model | Lists can be edited by hand or imported from the provider; only saved models can be sent or self-tested; the default model must belong to the default provider, and deleting the default provider clears the default; removing the current default model is rejected |
| MOCK-01 | Mock covers the complete flow | Creating a host, connecting, AI proposals, approval and audit are all operable |
| MOCK-02 | Failure scenarios can be toggled | Disconnect, unknown host, critical proposal, rate limiting and audit chain breakage can be triggered manually |
| MOCK-03 | Mock stores no secrets and writes no storage | Credential status resets after refresh; no secrets are visible in devtools |
| MOCK-04 | Mock executes no real commands | An approved proposal only produces simulated output and simulated audit records |

### 6.7 File Transfer (Upload, Directory Browsing and Download)

| ID | Requirement | Acceptance |
|---|---|---|
| FILE-01 | After connecting, upload a single local file to a remote path | Choose file → enter remote path → upload; when not connected only a not-connected notice is shown, no fake progress |
| FILE-02 | Local paths never enter the webview | The picker returns only a one-time `localToken` plus basename/size; `upload_start` accepts only the token, never a path |
| FILE-03 | Show progress and allow cancellation | `progress` increases monotonically; cancellation takes effect at a chunk boundary; `finished(cancelled)` appears exactly once |
| FILE-04 | Do not overwrite a remote file with the same name by default | Without the overwrite checkbox, `conflict` is returned and the remote file bytes are unchanged |
| FILE-05 | Only one file transfer per session at a time | Upload and download share the slot; a second concurrent request returns `transferBusy`; session close/reconnect/disconnect cancels the transfer |
| FILE-06 | Incomplete files must be reported truthfully | After an upload is cancelled or fails, the UI clearly states that an incomplete file may remain on the remote side and does not claim a rollback; a cancelled or failed download deletes the temporary file and leaves the target file unchanged |
| FILE-07 | Browse remote directories and descend into subdirectories | Directories first, names sorted case-insensitively; `.` / `..` are not shown; more than 2000 entries shows a truncation notice; the root directory cannot go up a level |
| FILE-08 | Downloads write only to a local location the user confirmed | The native save dialog returns only a one-time `saveToken` plus basename; `download_start` does not accept local paths; an expired or reused token returns `invalidArgument` |
| FILE-09 | Downloads show progress and can be cancelled | `started` gives the remote size, `progress` increases monotonically; after cancellation or failure the target file is unmodified and the UI states this clearly |
| FILE-10 | Browsing produces no approvals or audit records | Directory browsing returns only name, type, size and modification time; it produces no proposal, approval or `fileTransfer` audit record |

### 6.8 Global States

| ID | Requirement | Acceptance |
|---|---|---|
| STATE-01 | Every page has a loading state | First paint and page switches show no blank flicker |
| STATE-02 | Every page has an empty state | The empty state explains the next action, not just "no data" |
| STATE-03 | Every page has an error state | Shows a readable reason and a retry button; does not show stack traces |
| STATE-04 | Session-related pages have a disconnected state | Terminal and AI disable input when disconnected and provide a reconnect entry point |

## 7. Security Requirements

### SEC-01 Webview Bypass

The webview can be taken over through XSS, a malicious dependency or debugging tools. It can call registered commands, but it cannot obtain secrets from the keychain.

Protection: every AI command authorization must raise a native confirmation from Rust; the native dialog content is generated by the backend; the frontend cannot pass explanation text, risk level or an "approved" flag. Calling `approval_decide` directly still triggers native confirmation. The frontend has no "auto-approve all" setting.

Residual risk: the webview can write characters directly to the interactive terminal, which is equivalent to typing on the user's behalf. An SSH client cannot distinguish a human from a compromised rendering layer. See SEC-14 for mitigations.

### SEC-02 Secrets Do Not Reach Frontend Persistence

Passwords, private key passphrases and API Keys can only enter Rust through one-time input. The frontend must not put them into React state, Zustand, localStorage, sessionStorage, IndexedDB, Cookie, URL, logs or the console.

Private key content never enters the webview; the frontend passes only the path. After the API Key is set, only `apiKeyConfigured` is shown.

### SEC-03 Terminal Output Is Untrusted

Terminal output is handed only to xterm for rendering. It must not be written to DOM text, logs, storage or error messages. OSC 52 clipboard writes are disabled, terminal titles are not written to the window title, and links in the terminal are not opened automatically.

The remote can send forged prompts, hidden characters and ANSI sequences. Users can still be misled; this is a shared risk of terminal tools. The UI must not use terminal output to produce approval conclusions.

### SEC-04 AI Content Is Untrusted

AI text is rendered only as plain text. `dangerouslySetInnerHTML` must not be used, and images, iframes or external links must not be loaded automatically. "Please approve" or "this is safe" in model output cannot change the approval state.

Prompt injection cannot bypass policy and approval. All the model can do is propose; it cannot call execution tools directly.

### SEC-05 No Frontend Execution Entrypoint

No generic `exec_command` Tauri command is exposed. Agent tools are registered and invoked only inside Rust. The frontend cannot pass commands to the backend for execution, and cannot perform "preview execution".

### SEC-06 Approval Interception in Rust

Before execution, policy must be recomputed, the command hash re-validated, and the proposal state and validity checked. Decisions coming from the frontend can only be enums, never booleans or custom scopes. Critical commands can only be "This time only" or "Reject".

Even if the frontend skips the approval UI and calls the command directly, the backend must reject it or trigger native confirmation.

### SEC-07 Conversation Scope Grants Maintained by the Backend

"Same category in this conversation" is bound to session, conversation, tool, capability set and target category. It expires after 15 minutes by default. It is cleared immediately on reconnect, session close or conversation deletion. It never applies to critical and severe commands. The frontend cannot extend the validity period or widen the scope.

### SEC-08 Policy Decided by Capability

The policy engine must not use substring blocklists. After commands are tokenized, capabilities are evaluated: file read/write, deletion, privilege escalation, network egress, package management, service control, system configuration, boot partition, disk, user management. Unrecognized commands are treated as `unknown` with a higher risk.

Policy output includes capability tags, risk level, impact scope, rollback advice and allowed decisions. The frontend only displays them.

### SEC-09 Redaction Before the LLM

Terminal text, tool results and system information must be redacted before they enter the LLM: secrets, tokens, Authorization headers, URL credentials, intranet addresses, long random strings. NUL, invalid UTF-8 and control characters other than newline and tab are removed. A single tool result larger than 64 KiB is truncated and marked.

### SEC-10 Audit Tamper Resistance

Audit is append-only and uses an HMAC-SHA256 hash chain and AES-256-GCM command ciphertext. The master key lives in the system keychain, not in SQLite. Unix file permissions 0600, Windows uses the current user ACL. When a broken chain is detected, only a warning is shown; no repair button is provided.

When the audit key is unavailable, AI execution and approval release fail; the manual terminal remains usable but must show an audit-unavailable warning.

### SEC-11 Host Keys

The first connection to an unknown host must have its fingerprint verified by a human. A host key change is hard-rejected, with no "ignore and continue". The user must check `known_hosts` manually.

### SEC-12 Credential Lifecycle

Credentials are kept only in memory by default and written to the keychain only when the user explicitly chooses so. Changing the authentication method or the private key path clears the old credential. Deleting a host deletes the keychain entry. Memory credentials are cleaned up when the app exits.

### SEC-13 Webview Hardening

Production builds use a strict CSP and load no remote scripts, styles, fonts or images. Devtools are disabled in release builds. Tauri capabilities expose only the necessary permissions. `csp` must not be left as `null`.

### SEC-14 Terminal Input Is the Human Channel

AI execution has approval; human terminal input does not. This is a design premise of an SSH client, not a vulnerability. When the webview is compromised it can type commands on the user's behalf, so CSP, dependency auditing, prohibition of remote content and least privilege must be layered on top. High-risk environments should use a separate terminal or additional host-side restrictions.

### SEC-15 Model Data Boundaries

No telemetry is sent by default. When using a remote model, the user should know that the redacted context leaves the local machine; the settings page must state this. Ollama is supported as a local alternative. The API Key is stored only in the keychain, never in plaintext in a config file; each provider uses its own keychain account bound to the base URL it was saved with, so an old key is never sent to a new address.

## 8. Page State Matrix

| Page | Loading | Empty | Error | Disconnected |
|---|---|---|---|---|
| Host management | Skeleton screen + "Reading hosts" | "No hosts yet", with an add button | Shows the error reason and a retry; keeps the existing list | Top notice "SSH service unavailable"; host CRUD still works |
| Terminal | "Opening terminal" + cancel | "Select a host to start" | An attach failure shows the reason and a retry | Keeps the last frame, disables input, shows a reconnect button |
| AI conversation | "Reading conversation" | Offers three example questions, does not send them automatically | Not configured, authentication failure and rate limiting are reported separately | Disables input and prompts to reconnect the session first |
| Audit | Table skeleton | "No audit records"; with filters applied shows "no matching audit records" and a one-click clear-filters action | Database unavailable, with a retry; read-only notice | Not applicable; audit does not depend on an active SSH session |
| Settings | Form skeleton | Default values, showing "no model configured" | A save failure keeps the input and marks the field | An unreachable model shows a warning without affecting the terminal |

## 9. Errors and Copy

- Backend error messages are in Chinese, user-facing, contain no secrets and no stack traces. The frontend must not display `Error.toString()` to users directly.
- Every error contains at least: what happened, the possible cause, the next action. It must not just say "operation failed".
- Retryable errors show a retry button; non-retryable errors show a corrective action.
- Approval copy does not use vague wording such as "smart recommendation" or "safe execution". It states the command, risk, impact and rollback directly.
- The copy in the native confirmation dialog is generated by Rust and cannot be overridden by the webview.
- Disconnected copy distinguishes a user-initiated disconnect, a network interruption, an authentication failure, a remote close and a host key change.
- Empty states must give the next step, not just "no data".

## 10. Performance and Usability Budget

- Terminal: a 1 MiB burst of output loses no bytes; a single chunk does not exceed 32 KiB; the frontend batches writes at 16 ms; when acks lag, the backend pauses reading.
- Terminal window: a 1 MiB unacknowledged window; the PTY is closed after 30 seconds without an ack.
- AI: a cancel request returns immediately; the backend stops before the next stream event; events are ordered by seq.
- Audit: 50 per page by default, 100 maximum; an in-progress state is shown during verification.
- Host list: scrolling and searching do not visibly stutter with 200 hosts.
- Accessibility: the approval dialog has `role="dialog"`, `aria-modal` and a focus trap; Esc is equivalent to reject; focus returns to the triggering button after closing. Streaming text does not use a high-frequency `aria-live`, to avoid flooding screen readers.
- Language: UI in Chinese; code identifiers and protocol fields in English.

## 11. Acceptance and Testing

### 11.1 Automated Tests

- Critical commands are blocked: a critical proposal has no scope button; a forged scope returns `decisionNotAllowed`.
- Rejection path: no execution event after rejection; the audit contains a proposal record and an approval record.
- Native confirmation: allowOnce does not execute before confirmation; cancellation returns denied.
- Disconnect and reconnect: the disconnected banner appears; a new session after reconnect; old scopes and pending proposals become invalid.
- Mock full flow: create host, connect, AI proposal, approval, audit.
- Audit read-only: no edit or delete controls; the broken-chain scenario shows a warning.
- Secrets do not enter webview persistent storage: credential inputs are cleared after submission; localStorage / sessionStorage / IndexedDB / cookie, URL, logs and console contain no terminal, AI or secret content. When persistence is explicitly chosen, secrets are written only to the system keychain, not to SQLite or app files.
- Terminal backpressure: 1 MiB of output loses no bytes; ack accounting is correct; timeout closes.
- AI stream ordering: duplicate and out-of-order seq values are ignored; runFinished appears exactly once.
- Contract inventory: bindings, mock and Rust command names match; there are no bare `invoke` calls.
- Tabs: opening the same host twice creates one tab; closing one tab closes only its session; switching to another page and back keeps the panel node mounted.

### 11.2 Manual Acceptance

1. In mock mode, go through first connection, unknown host confirmation, terminal input, AI diagnosis, rejection, approval and audit.
2. Against a real SSH host, do one password authentication and one private key authentication.
3. After cutting the network, confirm both the terminal and the AI enter the disconnected state and recover after reconnect.
4. Trigger a critical proposal and confirm the webview has no scope button, and the native dialog only offers this-time and reject.
5. Modify one record in the audit database and confirm verification fails and shows the index of the first broken link.
6. Remove the audit key source and confirm AI execution is blocked while the manual terminal still works.
7. Open two hosts at once: switching tabs keeps terminal scrollback; closing one disconnects only that session; switching to audit and back does not flash the connect screen.

## 12. Roadmap

| Phase | Deliverables |
|---|---|
| Phase 0 | PRD, contract, bindings preview, AGENTS; tauri-specta integration validation |
| Phase 1 | App shell, host CRUD, credentials, session connection, terminal attach, mock |
| Phase 2 | Terminal backpressure, reconnect, approval, native confirmation, audit writes and viewing |
| Phase 3 | AI conversation, streaming, tool calls, approval card, model settings |
| Phase 4 | Chaos testing, security regression, cleanup policy for suspicious executions after a crash (Ollama, keychain hardening and audit encryption were delivered early with P2a/P3; SFTP single-file upload delivered with P4) |
| Phase 5 | Multi-session and other extensions, advanced under a new contract; SFTP directory browsing and single-file download delivered with P5 |

## 13. Settled Decisions

- The frontend uses React 19; do not downgrade to 18.
- `src/bindings.ts` starts as a target contract preview version and is overwritten by tauri-specta generation at the end of Phase 0.
- Final release of critical and severe commands uses a Rust native confirmation dialog.
- All AI `exec_command` authorizations go through native confirmation, not only critical ones.
- Audit stores the redacted command, the command hash and the AES-GCM ciphertext; the frontend only sees the redacted text.
- Credentials are kept only in memory by default and written to the keychain after an explicit choice.
- Reconnect is triggered manually by default.
- Production builds must configure a strict CSP; `csp: null` is a release blocker.
- The tauri-specta version is determined by Phase 0 compile validation and does not block writing the contract.

## 14. Risks and Open Questions

- Approval fatigue: with many commands, users may click "This time only" repeatedly. The UI needs to highlight risk differences, but must not trade "auto approve" for efficiency.
- Terminal input cannot distinguish a human from a compromised webview. High-risk environments need host-side restrictions or a separate terminal.
- With command encryption in audit, the ordinary audit page can only see redacted text. Whether an "authorized decryption to view the raw command" backend feature is needed is left for Phase 4 evaluation.
- Windows 0600 permission semantics do not apply; the ACL implementation needs validation.
- Context limits differ widely across models; the `contextTooLarge` threshold needs per-provider configuration.
- Tabs are implemented as one host per tab; sessions, approval scopes and audit entries are still correlated by `sessionId`. The remaining risk is UI state leaking between tabs, so connection, conversation and transfer state stay inside each panel instead of being lifted into global state.
- tauri-specta Channel support against the current Tauri version needs compile validation; on failure, use rc.21 with explicit annotations and keep the Channel part of bindings as a thin handwritten wrapper.
