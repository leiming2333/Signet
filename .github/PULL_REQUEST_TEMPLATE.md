<!-- Chinese version: .github/PULL_REQUEST_TEMPLATE.zh-CN.md -->
<!--
Thanks for your contribution. Please fill in every item honestly.
Do not replace explanations with "done" or "no problems". See CONTRIBUTING.md.
-->

## What this PR does

<!-- One sentence, plus motivation if needed -->

## Module and phase

- Module:
- Phase (P1b / P2a / P3 / P4 / P5 …):

## Type of change

- [ ] Bug fix
- [ ] New feature
- [ ] Contract change (`contract.md` updated and `src/bindings.ts` regenerated)
- [ ] Refactor (no behavior change)
- [ ] Documentation
- [ ] Tests

## Commands / events / stores involved

<!-- List the IPC surface added or changed; write "none" if there is none -->

## Not implemented in this PR

<!-- Draw the boundary explicitly to avoid scope creep -->

## How it was verified

- [ ] `pnpm typecheck`
- [ ] `pnpm test`
- [ ] `cd src-tauri && cargo test --lib`
- [ ] `cd src-tauri && cargo clippy --all-targets -- -D warnings`
- [ ] `cd src-tauri && cargo fmt --check`
- [ ] Manual acceptance (say which `PRD.md` §11.2 items were covered)

<!-- Add details, especially the full mock flow and any differences in real mode -->

## Security impact

<!--
Does this touch any of the following? If so, explain why the security boundary is not weakened.
- Approval / allowedDecisions / conversation scope grants
- Credentials / keychain / API key
- Audit chain / key derivation / redaction
- CSP / capabilities / devtools
- Host key verification
-->

- [ ] This change does not affect the security boundary
- [ ] This change affects the security boundary, explained below:

## Residual risk

<!-- Unverified paths, known limitations, follow-up work. Write "none" if there is none -->

## Self-check

- [ ] No bare `invoke("...")`; everything goes through `src/bindings.ts` and `src/lib/runtime/real.ts`
- [ ] The generated part of `src/bindings.ts` was not edited by hand
- [ ] No secret entered state / storage / logs / URLs / the console
- [ ] New pages or modules implement loading / empty / error / disconnected states
- [ ] New behavior has tests, including failure paths
- [ ] No files unrelated to this task were modified
