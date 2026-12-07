import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { mockRuntime, connected } from "../../test/runtime-helpers";
import { toErrorView } from "../errors";
import { redactForDisplay } from "../redaction";
import type { MockRuntime } from "./mock";

describe("runtime secret and output boundaries", () => {
  let runtime: MockRuntime;
  beforeEach(() => { vi.useFakeTimers(); runtime = mockRuntime(); });
  afterEach(() => { runtime.client.dispose(); vi.useRealTimers(); vi.unstubAllGlobals(); });

  it("stores only credential flags and never persists or logs supplied secrets", async () => {
    const storage = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {});
    const logs = ["log", "info", "warn", "error", "debug"] .map((name) => vi.spyOn(console, name as "log").mockImplementation(() => {}));
    const cookie = vi.spyOn(Document.prototype, "cookie", "set").mockImplementation(() => {});
    const indexed = { open: vi.fn(() => { throw new Error("Forbidden storage"); }) };
    vi.stubGlobal("indexedDB", indexed);
    const secret = "test-secret-never-retain";
    const host = await runtime.client.commands.hostsCreate({ label: "密码测试", host: "password.example", port: 22, username: "tester", authKind: "password", keyPath: null });
    await runtime.client.commands.hostsCredentialsSet(host.hostId, { type: "password", password: secret }, true);
    // Only booleans are retained; the mock cannot connect, so it never needs
    // the secret again after the call returns.
    expect(await runtime.client.commands.hostsCredentialsStatus(host.hostId)).toEqual({ configured: true, persisted: true });
    await runtime.client.commands.hostsCredentialsSet(host.hostId, { type: "password", password: secret }, false);
    expect(await runtime.client.commands.hostsCredentialsStatus(host.hostId)).toEqual({ configured: true, persisted: false });
    const provider = (await runtime.client.commands.settingsGet()).llm.providers[0];
    await runtime.client.commands.settingsSetProviderApiKey(provider.providerId, secret);
    const data = JSON.stringify([await runtime.client.commands.hostsList(), await runtime.client.commands.hostsGet(host.hostId), await runtime.client.commands.settingsGet(), await runtime.client.commands.auditList({})]);
    expect(data).not.toContain(secret);
    expect(storage).not.toHaveBeenCalled();
    expect(cookie).not.toHaveBeenCalled();
    expect(indexed.open).not.toHaveBeenCalled();
    for (const log of logs) expect(log).not.toHaveBeenCalled();
    await runtime.client.commands.hostsCredentialsClear(host.hostId);
    expect((await runtime.client.commands.hostsCredentialsStatus(host.hostId)).configured).toBe(false);
    await runtime.client.commands.settingsClearProviderApiKey(provider.providerId);
    expect(
      (await runtime.client.commands.settingsGet()).llm.providers.find(
        (candidate) => candidate.providerId === provider.providerId,
      )?.apiKeyConfigured,
    ).toBe(false);
    vi.unstubAllGlobals();
  });

  it("does not retain terminal input in output, conversation or error views", async () => {
    const { session } = await connected(runtime);
    const output: string[] = [];
    await runtime.client.commands.terminalAttach(session.sessionId, 80, 24, runtime.client.channels.terminal((bytes) => output.push(new TextDecoder().decode(bytes))));
    await runtime.client.commands.terminalWrite(session.sessionId, "sensitive-input-fixture");
    await vi.advanceTimersByTimeAsync(20);
    expect(output.join("")).not.toContain("sensitive-input-fixture");
    const snapshot = await runtime.client.commands.aiConversationGet(session.sessionId);
    expect(JSON.stringify(snapshot)).not.toContain("sensitive-input-fixture");
    expect(JSON.stringify(toErrorView(new Error("sensitive-input-fixture")))).not.toContain("sensitive-input-fixture");
    expect(JSON.stringify(toErrorView({ code: "invalidArgument", message: "sensitive-input-fixture", retryable: false, details: { field: "password=secret" } }))).not.toContain("secret");
  });

  it("rejects remote HTTP and URL credentials without fetching a provider", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const provider = (await runtime.client.commands.settingsGet()).llm.providers[0];
    for (const baseUrl of ["http://remote.example/v1", "https://user:secret@remote.example/v1", "https://remote.example/v1?api_key=secret"]) {
      await expect(runtime.client.commands.settingsUpdateProvider(provider.providerId, {
        label: provider.label, kind: provider.kind, baseUrl,
      })).rejects.toMatchObject({ code: "invalidArgument", details: { field: "baseUrl" } });
    }
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("clears credentials when authentication metadata changes", async () => {
    const { host } = await connected(runtime);
    await runtime.client.commands.hostsCredentialsSet(host.hostId, { type: "privateKeyPassphrase", passphrase: "one-shot-fixture" }, false);
    const updated = await runtime.client.commands.hostsUpdate(host.hostId, { label: host.label, host: host.host, port: host.port, username: host.username, authKind: "privateKey", keyPath: "~/.ssh/different-fixture" });
    expect(updated.credential).toEqual({ configured: false, persisted: false });
  });

  it("removes known secret forms and misleading control sequences only as display fallback", () => {
    const displayed = redactForDisplay("password=fixture\nAuthorization: Bearer fixture-token\nhttps://u:p@example.test\n\x1b[31mtext\x1b[0m\u202e");
    expect(displayed).not.toContain("fixture-token");
    expect(displayed).not.toContain("password=fixture");
    expect(displayed).not.toContain("u:p");
    expect(displayed).toContain("text");
    expect(displayed).toContain("方向控制符");
  });

  it("rejects extra fields without retaining secret values in metadata or errors", async () => {
    const input = { label: "拒绝多余字段", host: "fields.example", port: 22, username: "tester", authKind: "password" as const, keyPath: null, password: "extra-secret-fixture" };
    await expect(runtime.client.commands.hostsCreate(input)).rejects.toMatchObject({ code: "invalidArgument" });
    const provider = (await runtime.client.commands.settingsGet()).llm.providers[0];
    await expect(runtime.client.commands.settingsUpdateProvider(provider.providerId, {
      label: provider.label,
      kind: "ollama",
      baseUrl: "http://localhost:11434",
      ...{ apiKey: "extra-secret-fixture" },
    })).rejects.toMatchObject({ code: "invalidArgument" });
    expect(await runtime.client.commands.hostsList()).toEqual([]);
  });
});
