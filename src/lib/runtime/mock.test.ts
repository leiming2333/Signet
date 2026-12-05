import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { connected, mockRuntime, proposal } from "../../test/runtime-helpers";
import { createMockRuntime, type MockRuntime } from "./mock";

describe("in-memory BackendClient", () => {
  let runtime: MockRuntime;
  beforeEach(() => { vi.useFakeTimers(); runtime = mockRuntime(); });
  afterEach(() => { runtime.client.dispose(); vi.useRealTimers(); vi.unstubAllEnvs(); });

  it("connects only after a single-use unknown-host challenge", async () => {
    const { host, session } = await connected(runtime);
    expect(session.hostId).toBe(host.hostId);
    expect(session.sessionId).toMatch(/^[0-9a-f-]{36}$/);
    const listed = await runtime.client.commands.hostsList();
    expect(listed[0].connection.state).toBe("connected");
    expect(listed[0]).not.toHaveProperty("keyPath");
    await expect(runtime.client.commands.hostsDelete(host.hostId)).rejects.toMatchObject({ code: "hostInUse" });
    await runtime.client.commands.sessionClose(session.sessionId);
    await runtime.client.commands.hostsDelete(host.hostId);
    expect(await runtime.client.commands.hostsList()).toEqual([]);
  });

  it("cannot trust a changed host key or replay a used challenge", async () => {
    const host = await runtime.client.commands.hostsCreate({ label: "密钥变化", host: "changed.example", port: 22, username: "tester", authKind: "privateKey", keyPath: "~/.ssh/test" });
    runtime.controls!.setFaults({ hostKey: "changed" });
    const result = await runtime.client.commands.sessionConnect(host.hostId);
    if (result.status !== "hostKeyChallenge") throw new Error("Expected challenge");
    expect(result.challenge.allowedDecisions).toEqual(["reject"]);
    await expect(runtime.client.commands.sessionResolveHostKey(result.challenge.challengeId, "trustAndSave")).rejects.toMatchObject({ code: "decisionNotAllowed" });
    expect(await runtime.client.commands.sessionResolveHostKey(result.challenge.challengeId, "reject")).toEqual({ status: "rejected" });
    await expect(runtime.client.commands.sessionResolveHostKey(result.challenge.challengeId, "reject")).rejects.toMatchObject({ code: "challengeNotFound" });
  });

  it("blocks forged scope for critical, high and unknown fixtures", async () => {
    const { session } = await connected(runtime);
    for (const risk of ["critical", "high", "unknown"] as const) {
      const created = await proposal(runtime, session.sessionId, risk);
      expect(created.proposal.risk.allowedDecisions).toEqual(["allowOnce", "deny"]);
      await expect(runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "allowConversationScope" })).rejects.toMatchObject({ code: "decisionNotAllowed" });
      expect(runtime.confirmation.store.getState().pending).toBeNull();
      await runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "deny" });
    }
  });

  it("deny is idempotent, never creates execution, and writes proposal plus approval fixtures", async () => {
    const { session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId);
    const result = await runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "deny" });
    expect(result).toMatchObject({ status: "denied", nativeConfirmation: "notRequired" });
    expect(await runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "deny" })).toEqual(result);
    await expect(runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "allowOnce" })).rejects.toMatchObject({ code: "approvalAlreadyDecided" });
    const entries = (await runtime.client.commands.auditList({})).entries.filter((entry) => entry.proposalId === created.proposal.proposalId);
    expect(entries.map((entry) => entry.kind)).toEqual(["approval", "proposal"]);
    expect(created.events.filter((event) => event.type === "runFinished")).toHaveLength(1);
    expect(created.events.some((event) => event.type === "toolCallFinished" && event.status === "ok")).toBe(false);
  });

  it("waits for explicit simulated confirmation; cancel means denial", async () => {
    const detach = runtime.confirmation.attachHost();
    const { session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId);
    const pending = runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "allowOnce" });
    const confirmation = runtime.confirmation.store.getState().pending!;
    expect(confirmation.proposal.status).toBe("pendingConfirmation");
    expect((await runtime.client.commands.auditList({ kind: "execution" })).entries).toHaveLength(0);
    expect(runtime.confirmation.respond("unrelated-nonce", "allowOnce")).toBe(false);
    expect(runtime.confirmation.respond(confirmation.requestId, "deny")).toBe(true);
    expect(await pending).toMatchObject({ status: "denied", nativeConfirmation: "denied", confirmedBy: "nativeDialog" });
    expect((await runtime.client.commands.auditList({ kind: "execution" })).entries).toHaveLength(0);
    detach();
  });

  it("runs the adapter-level mock flow without Tauri or real command execution", async () => {
    const detach = runtime.confirmation.attachHost();
    const { session } = await connected(runtime);
    const chunks: ArrayBuffer[] = [];
    let consumed = 0;
    const output = runtime.client.channels.terminal((bytes) => {
      chunks.push(bytes);
      consumed += bytes.byteLength;
      void runtime.client.commands.terminalAck(session.sessionId, consumed);
    });
    await runtime.client.commands.terminalAttach(session.sessionId, 80, 24, output);
    await runtime.client.commands.terminalWrite(session.sessionId, "echo fixture-input\r");
    await vi.advanceTimersByTimeAsync(20);
    const terminalText = chunks.map((chunk) => new TextDecoder().decode(chunk)).join("");
    expect(terminalText).toContain("未执行命令");
    expect(terminalText).not.toContain("fixture-input");
    const created = await proposal(runtime, session.sessionId, "medium");
    const pending = runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "allowOnce" });
    runtime.confirmation.respond(runtime.confirmation.store.getState().pending!.requestId, "allowOnce");
    expect(await pending).toMatchObject({ status: "approved", nativeConfirmation: "confirmed" });
    const view = await runtime.client.commands.aiConversationGet(session.sessionId);
    expect(view.proposals[0].execution?.resultPreview).toContain("未执行任何真实命令");
    const audit = await runtime.client.commands.auditList({});
    expect(audit.entries.filter((entry) => entry.proposalId === created.proposal.proposalId).map((entry) => entry.kind)).toEqual(["execution", "execution", "approval", "proposal"]);
    expect((await runtime.client.commands.auditVerify()).valid).toBe(true);
    detach();
  });

  it("reconnects to a new session, invalidates confirmation and cannot replay old proposals", async () => {
    const detach = runtime.confirmation.attachHost();
    const { session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId);
    const pending = runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "allowOnce" });
    const rejection = expect(pending).rejects.toMatchObject({ code: "approvalNotFound" });
    const oldConfirmation = runtime.confirmation.store.getState().pending!.requestId;
    runtime.controls!.disconnect(session.sessionId);
    await rejection;
    expect(runtime.confirmation.respond(oldConfirmation, "allowOnce")).toBe(false);
    await expect(runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "allowOnce" })).rejects.toMatchObject({ code: "approvalNotFound" });
    const next = await runtime.client.commands.sessionReconnect(session.sessionId);
    expect(next.sessionId).not.toBe(session.sessionId);
    expect((await runtime.client.commands.aiConversationGet(next.sessionId)).proposals).toEqual([]);
    await expect(runtime.client.commands.aiConversationGet(session.sessionId)).rejects.toMatchObject({ code: "notFound" });
    detach();
  });

  it("does not simulate backend-owned scope reuse for a new low-risk proposal", async () => {
    const detach = runtime.confirmation.attachHost();
    const { session } = await connected(runtime);
    const first = await proposal(runtime, session.sessionId, "low");
    const result = runtime.client.commands.approvalDecide(first.proposal.proposalId, { kind: "allowConversationScope" });
    runtime.confirmation.respond(runtime.confirmation.store.getState().pending!.requestId, "allowConversationScope");
    expect(await result).toMatchObject({ effectiveScope: "conversation", nativeConfirmation: "confirmed" });
    const next = await proposal(runtime, session.sessionId, "low");
    expect(next.proposal.status).toBe("pending");
    await runtime.client.commands.approvalDecide(next.proposal.proposalId, { kind: "deny" });
    detach();
  });

  it("returns the existing connected session without creating a transport or repeating credentials", async () => {
    const { host, session } = await connected(runtime);
    runtime.controls!.setFaults({ connection: "authFailed", hostKey: "changed" });
    const next = await runtime.client.commands.sessionConnect(host.hostId);
    expect(next).toEqual({ status: "connected", session });
    expect(await runtime.client.commands.sessionsList()).toHaveLength(1);
  });

  it("hard-rejects a fingerprint change between challenge and resolution", async () => {
    const host = await runtime.client.commands.hostsCreate({ label: "钉死指纹", host: "pinned.example", port: 22, username: "tester", authKind: "privateKey", keyPath: "~/.ssh/test" });
    const challenge = await runtime.client.commands.sessionConnect(host.hostId);
    if (challenge.status !== "hostKeyChallenge") throw new Error("Expected challenge");
    runtime.controls!.setFaults({ hostKey: "changed" });
    await expect(runtime.client.commands.sessionResolveHostKey(challenge.challenge.challengeId, "trustAndSave")).rejects.toMatchObject({ code: "hostKeyChanged" });
    expect((await runtime.client.commands.hostsGet(host.hostId)).knownHostFingerprint).toBeNull();
    expect(await runtime.client.commands.sessionsList()).toEqual([]);
  });

  it("accepts generated null query options and returns null for no-result commands", async () => {
    const { session, host } = await connected(runtime);
    const query = { hostId: null, sessionId: null, kind: null, from: null, to: null, cursor: null, limit: null };
    expect((await runtime.client.commands.auditList(query)).entries.length).toBeGreaterThan(0);
    expect(await runtime.client.commands.terminalAck(session.sessionId, 0)).toBeNull();
    expect(await runtime.client.commands.terminalDetach(session.sessionId)).toBeNull();
    expect(await runtime.client.commands.sessionClose(session.sessionId)).toBeNull();
    expect(await runtime.client.commands.hostsCredentialsClear(host.hostId)).toBeNull();
    expect(await runtime.client.commands.hostsDelete(host.hostId)).toBeNull();
  });

  it("allows a failed reconnect to be retried without reviving old resources", async () => {
    const { session } = await connected(runtime);
    runtime.controls!.disconnect(session.sessionId);
    runtime.controls!.setFaults({ connection: "hostUnreachable" });
    await expect(runtime.client.commands.sessionReconnect(session.sessionId)).rejects.toMatchObject({ code: "hostUnreachable" });
    await expect(runtime.client.commands.aiSendMessage(session.sessionId, "旧会话", runtime.client.channels.ai(() => {}), null)).rejects.toMatchObject({ code: "notConnected" });
    runtime.controls!.setFaults({ connection: "none" });
    const next = await runtime.client.commands.sessionReconnect(session.sessionId);
    expect(next.sessionId).not.toBe(session.sessionId);
  });

  it("expires an open confirmation, blocks stale responses and never executes", async () => {
    const detach = runtime.confirmation.attachHost();
    const { session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId);
    const pending = runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "allowOnce" });
    const rejected = expect(pending).rejects.toMatchObject({ code: "approvalExpired" });
    const nonce = runtime.confirmation.store.getState().pending!.requestId;
    await vi.advanceTimersByTimeAsync(120_000);
    await rejected;
    expect(runtime.confirmation.respond(nonce, "allowOnce")).toBe(false);
    expect((await runtime.client.commands.auditList({ kind: "execution" })).entries).toHaveLength(0);
    detach();
  });

  it("expires proposals and cancels runs exactly once", async () => {
    const { session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId);
    await vi.advanceTimersByTimeAsync(120_000);
    await expect(runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "allowOnce" })).rejects.toMatchObject({ code: "approvalExpired" });
    expect(created.events.filter((event) => event.type === "runFinished")).toHaveLength(1);
    const next = await proposal(runtime, session.sessionId);
    await runtime.client.commands.aiCancelRun(next.run.runId);
    await vi.advanceTimersByTimeAsync(120_000);
    expect(next.events.filter((event) => event.type === "runFinished")).toHaveLength(1);
    expect((await runtime.client.commands.auditList({ kind: "execution" })).entries).toHaveLength(0);
  });

  it("fails closed when confirmation or audit keys are unavailable", async () => {
    const { session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId);
    await expect(runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "allowOnce" })).rejects.toMatchObject({ code: "unavailable" });
    runtime.controls!.setFaults({ auditKeyUnavailable: true });
    await expect(runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "allowOnce" })).rejects.toMatchObject({ code: "auditKeyUnavailable" });
    expect((await runtime.client.commands.settingsGet()).auditKeyStatus).toBe("unavailable");
    await runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "deny" });
    expect((await runtime.client.commands.auditList({ kind: "execution" })).entries).toHaveLength(0);
  });

  it("rejects simultaneous confirmations, and opening a dialog never auto-approves", async () => {
    const detach = runtime.confirmation.attachHost();
    const { session } = await connected(runtime);
    const first = await proposal(runtime, session.sessionId);
    const otherHost = await runtime.client.commands.hostsCreate({ label: "另一个主机", host: "second.example", port: 22, username: "tester", authKind: "privateKey", keyPath: "~/.ssh/test" });
    const challenge = await runtime.client.commands.sessionConnect(otherHost.hostId);
    if (challenge.status !== "hostKeyChallenge") throw new Error("Expected challenge");
    const otherSession = await runtime.client.commands.sessionResolveHostKey(challenge.challenge.challengeId, "trustAndSave");
    if (otherSession.status !== "connected") throw new Error("Expected session");
    const second = await proposal(runtime, otherSession.session.sessionId);
    const pending = runtime.client.commands.approvalDecide(first.proposal.proposalId, { kind: "allowOnce" });
    await expect(runtime.client.commands.approvalDecide(second.proposal.proposalId, { kind: "allowOnce" })).rejects.toMatchObject({ code: "conflict" });
    expect((await runtime.client.commands.auditList({ kind: "execution" })).entries).toHaveLength(0);
    runtime.confirmation.respond(runtime.confirmation.store.getState().pending!.requestId, "deny");
    expect((await pending).status).toBe("denied");
    await runtime.client.commands.approvalDecide(second.proposal.proposalId, { kind: "deny" });
    detach();
  });

  it("treats confirmation-host unmount as rejection", async () => {
    const detach = runtime.confirmation.attachHost();
    const { session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId);
    const pending = runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "allowOnce" });
    detach();
    expect(await pending).toMatchObject({ status: "denied", nativeConfirmation: "denied" });
    expect((await runtime.client.commands.auditList({ kind: "execution" })).entries).toHaveLength(0);
  });

  it("closes a throwing AI receiver without exposing an uncaught error or orphaning a run", async () => {
    const { session } = await connected(runtime);
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    const channel = runtime.client.channels.ai(() => { throw new Error("sensitive-stream-fixture"); });
    await runtime.client.commands.aiSendMessage(session.sessionId, "固定问题", channel, null);
    await vi.advanceTimersByTimeAsync(35);
    expect(channel.closed).toBe(true);
    expect(log).not.toHaveBeenCalled();
    const next = await proposal(runtime, session.sessionId);
    await runtime.client.commands.approvalDecide(next.proposal.proposalId, { kind: "deny" });
  });

  it("does not advance approved fixtures if the run is cancelled by an approval event consumer", async () => {
    const detach = runtime.confirmation.attachHost();
    const { session } = await connected(runtime);
    let proposalId = "";
    const channel = runtime.client.channels.ai((event) => {
      if (event.type === "proposalCreated") proposalId = event.proposal.proposalId;
      if (event.type === "approvalResolved") channel.dispose();
    });
    await runtime.client.commands.aiSendMessage(session.sessionId, "固定问题", channel, null);
    await vi.advanceTimersByTimeAsync(35);
    const pending = runtime.client.commands.approvalDecide(proposalId, { kind: "allowOnce" });
    runtime.confirmation.respond(runtime.confirmation.store.getState().pending!.requestId, "allowOnce");
    await pending;
    expect((await runtime.client.commands.auditList({ kind: "execution" })).entries).toHaveLength(0);
    expect((await runtime.client.commands.aiConversationGet(session.sessionId)).proposals[0].status).toBe("cancelled");
    detach();
  });

  it("supports read-only opaque pagination and simulated broken-chain results", async () => {
    const { session } = await connected(runtime);
    const created = await proposal(runtime, session.sessionId);
    await runtime.client.commands.approvalDecide(created.proposal.proposalId, { kind: "deny" });
    const first = await runtime.client.commands.auditList({ limit: 1 });
    expect(first.nextCursor).not.toBeNull();
    const second = await runtime.client.commands.auditList({ limit: 1, cursor: first.nextCursor! });
    expect(second.entries[0].seq).toBeLessThan(first.entries[0].seq);
    await expect(runtime.client.commands.auditList({ cursor: "forged" })).rejects.toMatchObject({ code: "invalidArgument" });
    expect(await runtime.client.commands.auditGet(first.entries[0].entryId)).toEqual(first.entries[0]);
    runtime.controls!.setFaults({ auditBroken: true });
    expect(await runtime.client.commands.auditVerify()).toMatchObject({ valid: false, firstBrokenSeq: 1 });
    expect(Object.keys(runtime.client.commands).some((name) => /audit.*(?:Delete|Update|Repair)/.test(name))).toBe(false);
  });

  it("input limits and validation order match the backend", async () => {
    // The backend measures the trimmed prompt in UTF-8 bytes (`ai::MAX_USER_TEXT_BYTES`
    // = 16 KiB). Counting characters here would let a long CJK prompt pass the
    // mock and fail against the real adapter.
    const { session } = await connected(runtime);
    const channel = () => runtime.client.channels.ai(() => {});
    await expect(
      runtime.client.commands.aiSendMessage(session.sessionId, "a".repeat(16 * 1024 + 1), channel(), null),
    ).rejects.toMatchObject({ code: "invalidArgument", details: { field: "text" } });
    // 6000 CJK characters are 18 000 bytes: under the old 65 536-character
    // check this was accepted.
    await expect(
      runtime.client.commands.aiSendMessage(session.sessionId, "中".repeat(6000), channel(), null),
    ).rejects.toMatchObject({ code: "invalidArgument", details: { field: "text" } });

    const run = await runtime.client.commands.aiSendMessage(
      session.sessionId,
      "中".repeat(5000), // 15 000 bytes: within the backend's limit
      channel(),
      null,
    );
    await runtime.client.commands.aiCancelRun(run.runId);
    await vi.advanceTimersByTimeAsync(50);
  });

  it("reports the text field before the model configuration", async () => {
    // `ai_send_message` validates the prompt before it resolves the provider, so
    // an empty prompt is `invalidArgument(field: text)` even when no model is
    // configured. The mock must not invert that precedence.
    await runtime.client.commands.settingsUpdateLlm({
      provider: "openaiCompatible", baseUrl: "https://api.example.com", model: "gpt-candidate",
    });
    const { session } = await connected(runtime);
    await expect(
      runtime.client.commands.aiSendMessage(session.sessionId, "   ", runtime.client.channels.ai(() => {}), null),
    ).rejects.toMatchObject({ code: "invalidArgument", details: { field: "text" } });
    await expect(
      runtime.client.commands.aiSendMessage(session.sessionId, "有效问题", runtime.client.channels.ai(() => {}), null),
    ).rejects.toMatchObject({ code: "providerNotConfigured" });
  });

  it("validates a self-test candidate before the saved configuration", async () => {
    // contract v1.5: a candidate model may be checked before it is saved, so the
    // override is validated first. Discovery needs no model at all; both still
    // fail closed on a missing OpenAI key.
    await runtime.client.commands.settingsUpdateLlm({
      provider: "openaiCompatible", baseUrl: "https://api.example.com", model: "gpt-candidate",
    });
    await expect(runtime.client.commands.settingsTestLlm("bad\u0007model"))
      .rejects.toMatchObject({ code: "invalidArgument", details: { field: "model" } });
    await expect(runtime.client.commands.settingsTestLlm(null))
      .rejects.toMatchObject({ code: "providerNotConfigured" });
    await expect(runtime.client.commands.settingsListModels())
      .rejects.toMatchObject({ code: "providerNotConfigured" });
  });

  it("does not expose development fault switches in production", () => {
    vi.stubEnv("DEV", false);
    const production = createMockRuntime({ development: true });
    expect(production.controls).toBeNull();
    production.client.dispose();
    expect(runtime.controls).not.toBeNull();
  });
});
