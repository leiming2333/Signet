import { afterEach, beforeEach, describe, expect, it } from "vitest";

import type { HostInput } from "../bindings";
import { createMockRuntime, type MockRuntime } from "../lib/runtime/mock";
import { useHostsStore } from "./hosts";
import { useRuntimeStore } from "./runtime";

const baseInput: HostInput = {
  label: "测试主机",
  host: "test.example",
  port: 22,
  username: "tester",
  authKind: "privateKey",
  keyPath: "~/.ssh/test-fixture",
};

function install(runtime: MockRuntime) {
  useRuntimeStore.setState({
    status: "ready",
    error: null,
    runtime: {
      mode: "mock",
      client: runtime.client,
      mockConfirmation: runtime.confirmation,
      mockControls: runtime.controls,
    },
  });
}

describe("hosts store", () => {
  let runtime: MockRuntime;

  beforeEach(() => {
    useRuntimeStore.getState().dispose();
    useHostsStore.getState().reset();
    runtime = createMockRuntime({ seed: false, development: true });
    install(runtime);
  });

  afterEach(() => {
    useRuntimeStore.getState().dispose();
    useHostsStore.getState().reset();
  });

  it("loads host metadata from the backend", async () => {
    await runtime.client.commands.hostsCreate(baseInput);
    await useHostsStore.getState().load();
    const state = useHostsStore.getState();
    expect(state.status).toBe("ready");
    expect(state.hosts).toHaveLength(1);
    expect(state.hosts[0]).toMatchObject({ label: "测试主机", host: "test.example", port: 22 });
    expect(state.error).toBeNull();
  });

  it("creates a host without collecting or storing a secret", async () => {
    await useHostsStore.getState().load();
    const ok = await useHostsStore.getState().create({
      ...baseInput,
      label: "密码主机",
      host: "password.example",
      authKind: "password",
      keyPath: null,
    });
    const state = useHostsStore.getState();
    expect(ok).toBe(true);
    expect(state.hosts).toHaveLength(1);
    expect(state.hosts[0].authKind).toBe("password");
    expect(state.error).toBeNull();
    expect(JSON.stringify(state)).not.toContain("password=");
  });

  it("surfaces a backend conflict without adding a duplicate", async () => {
    await useHostsStore.getState().create(baseInput);
    const ok = await useHostsStore.getState().create({ ...baseInput, host: "other.example" });
    const state = useHostsStore.getState();
    expect(ok).toBe(false);
    expect(state.error?.code).toBe("conflict");
    expect(state.hosts).toHaveLength(1);
  });

  it("updates host metadata from the backend result", async () => {
    await useHostsStore.getState().create(baseInput);
    const hostId = useHostsStore.getState().hosts[0].hostId;
    const ok = await useHostsStore.getState().update(hostId, {
      ...baseInput,
      label: "改名后的主机",
      port: 2222,
    });
    const state = useHostsStore.getState();
    expect(ok).toBe(true);
    expect(state.hosts).toHaveLength(1);
    expect(state.hosts[0]).toMatchObject({ hostId, label: "改名后的主机", port: 2222 });
    expect(state.hosts[0].knownHostFingerprint).toBeNull();
  });

  it("deletes a host without an active session", async () => {
    await useHostsStore.getState().create(baseInput);
    const hostId = useHostsStore.getState().hosts[0].hostId;
    const ok = await useHostsStore.getState().remove(hostId);
    const state = useHostsStore.getState();
    expect(ok).toBe(true);
    expect(state.hosts).toHaveLength(0);
  });

  it("keeps the host when the backend refuses deletion during a session", async () => {
    await useHostsStore.getState().create(baseInput);
    const hostId = useHostsStore.getState().hosts[0].hostId;
    const challenge = await runtime.client.commands.sessionConnect(hostId);
    if (challenge.status !== "hostKeyChallenge") throw new Error("Expected mock challenge");
    await runtime.client.commands.sessionResolveHostKey(challenge.challenge.challengeId, "trustAndSave");

    const ok = await useHostsStore.getState().remove(hostId);
    const state = useHostsStore.getState();
    expect(ok).toBe(false);
    expect(state.error?.code).toBe("hostInUse");
    expect(state.hosts).toHaveLength(1);
  });

  it("fails closed when no runtime is selected", async () => {
    useRuntimeStore.getState().dispose();
    await useHostsStore.getState().load();
    expect(useHostsStore.getState().status).toBe("error");
    expect(useHostsStore.getState().error?.code).toBe("unavailable");
    const created = await useHostsStore.getState().create(baseInput);
    expect(created).toBe(false);
    expect(useHostsStore.getState().error?.code).toBe("unavailable");
  });

  it("resets all host state", async () => {
    await useHostsStore.getState().create(baseInput);
    useHostsStore.getState().reset();
    const state = useHostsStore.getState();
    expect(state.status).toBe("idle");
    expect(state.hosts).toEqual([]);
    expect(state.error).toBeNull();
    expect(state.mutation).toBeNull();
  });
});
