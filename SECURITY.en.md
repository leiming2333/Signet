# Security Policy

[中文版](SECURITY.md)

Signet is a local desktop SSH client that stores host credentials and brokers command proposals initiated by an AI. Security is the first constraint of this project, and we take any report that bypasses it seriously.

## Reporting a vulnerability

**Do not disclose vulnerabilities through public issues, discussions, pull requests or social media.**

Use GitHub's private reporting channel:

- Open the repository's **Security** tab → **Report a vulnerability** (GitHub Security Advisories)
- The channel is private and trackable, and it lets us coordinate the fix and credit with you

Please include as much of the following as you can:

- Affected version (the version in `package.json` / `tauri.conf.json`) and operating system
- Reproduction steps or a minimal reproduction project
- Affected component (see the scope below)
- The impact you believe it has, and the preconditions for exploitation
- Whether it is already public, and any sign of exploitation in the wild

We acknowledge receipt **within 7 days** and tell you the handling plan after assessment. Please do not publish details before a fix ships.

## Supported versions

| Version | Receives security fixes |
|---|---|
| 0.3.x | Yes |
| 0.1.x (SSHAI, old identifier) | No, migrate to Signet first |

## What we care about most

These are the defect classes we care about most. If a report matches any of them, file it as a vulnerability:

1. **Executing without approval**: any path that lets a command execute without `allowOnce` / conversation scope authorization and without native Rust confirmation, or that lets the frontend decide "approved" on its own
2. **Policy bypass**: bypassing the capability evaluation in `src-tauri/src/policy/`, for example crafting a command line that rates a high-risk operation as low risk, or making `allowedDecisions` include a scope grant it should not have
3. **Secret leakage**: passwords, private key passphrases, API keys or the audit master key appearing in storage, logs, URLs, window titles or the console reachable from the webview, or being written to SQLite in plaintext
4. **Audit tampering**: making audit records modifiable or deletable without the hash chain detecting it, or forging a `valid: true` verification result
5. **XSS / content injection**: executing script in the webview through untrusted content such as terminal output, AI streaming text or host metadata, or triggering remote resource loads
6. **Host key verification bypass**: making a changed host key acceptable, or trusting an unknown host automatically
7. **CSP / capability weakening**: inline script execution, remote code loading or available devtools in a release build
8. **Path and file safety**: letting the frontend specify a local path outside `LocalFiles` / `LocalSaveTargets`, or making a download overwrite an unexpected path

## Explicitly not vulnerabilities

The following are **deliberate design choices**. See `PRD.md` SEC-14 and `contract.md`:

- **The webview can write characters to the interactive terminal.** Terminal input is the human channel; there is no per-character approval. A compromised webview is equivalent to typing on the user's behalf, which is a premise shared by every SSH client. Treat this risk as a design discussion, not a vulnerability report.
- **Tool results and terminal output are redacted and then sent to the model the user chose.** With a remote model, context leaves the machine; the settings page says so. That is not data exfiltration.
- **The execution-end audit is best effort.** A process crash can leave a `started` record without an end record. The audit page shows that as it is and never fakes completeness.
- **Mock mode is not a security boundary.** The "simulated system confirmation" in `/runtime.html` is only webview UI. Real interception happens in Rust; bypassing mock is not a vulnerability.
- **High-risk commands only offer "once" and "deny"**, with no scope grant. That is intentional tightening, not a missing feature.
- **Old data survives uninstall / reinstall** (`%APPDATA%\com.sshai.app`). Keeping it is what preserves the ability to roll back.

## Security design highlights

The formal invariants are in [`contract.md` §11](contract.en.md) and [`PRD.md` §7](PRD.en.md). The core ones:

- **Execution authority lives in the backend**: the AI can only propose. Policy recomputation, command hash checks, proposal state and the 120-second window, native confirmation, execution and audit all happen in Rust
- **Fail closed**: if the audit key is unavailable, the native dialog cannot open, or the approval audit write fails, execution is refused instead of "run first and sort it out later"
- **Secret boundaries**: private key contents never enter the webview; the API key only goes to the system keychain and is only read back as a boolean; credentials stay in memory by default
- **Audit is append-only**: SQLite triggers reject UPDATE/DELETE, backed by an HMAC-SHA256 chain, AES-256-GCM command ciphertext and an anchor file
- **Webview hardening**: production CSP sets `script-src` to `'self'` (no inline or remote scripts); `style-src` still allows `'unsafe-inline'` (inline styles, which do not form a script execution surface); `connect-src` is limited to `ipc:` and the local IPC origin; devtools are off in release builds

## Known residual risk

These risks are documented but not eliminated in the current version (see "Known limits" in `README.md` and `AGENTS.md` §2):

- The "Allow" button in the native confirmation dialog is treated as cancel by rfd under some synthetic input; the real execution path needs a human click, and full real-machine acceptance is not complete
- Multi-line paste and clipboard copy are human channels and are not approved item by item
- Cross-session chat history, remote delete, resume and recursive directory download are not implemented, so they carry no transfer security constraints yet
- Overwriting an existing download target on Windows has a brief non-atomic window that the contract permits
- The installed MSI desktop window and the warning-by-warning CSP check have not been manually accepted

If any of these has a more serious impact than described, report it as a vulnerability and we will re-rate it.

## Credits

Contributors who report responsibly are listed in the release notes after the fix ships, with their consent.
