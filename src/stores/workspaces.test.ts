import { beforeEach, describe, expect, it } from "vitest";

import type { HostSummary } from "../bindings";
import {
  WORKSPACE_TAB_LIMIT,
  useWorkspacesStore,
} from "./workspaces";

function host(id: string): HostSummary {
  return {
    hostId: id,
    label: `主机 ${id}`,
    host: `${id}.example`,
    port: 22,
    username: "tester",
    authKind: "privateKey",
    credential: { configured: false, persisted: false },
    knownHostFingerprint: null,
    connection: { state: "idle", sessionId: null, errorCode: null, errorMessage: null },
    lastConnectedAt: null,
    updatedAt: "2026-12-17T00:00:00.000Z",
  };
}

const store = () => useWorkspacesStore.getState();

describe("workspaces store", () => {
  beforeEach(() => {
    store().reset();
  });

  it("opens a host as an active tab", () => {
    expect(store().open(host("a"))).toBe("opened");
    expect(store().tabs.map((tab) => tab.host.hostId)).toEqual(["a"]);
    expect(store().activeHostId).toBe("a");
    expect(store().tabs[0].status).toBe("connecting");
    expect(store().tabs[0].sessionId).toBeNull();
  });

  it("focuses an existing tab instead of opening the same host twice", () => {
    store().open(host("a"));
    store().open(host("b"));
    expect(store().activeHostId).toBe("b");

    expect(store().open(host("a"))).toBe("focused");
    expect(store().tabs).toHaveLength(2);
    expect(store().activeHostId).toBe("a");
  });

  it("refuses a new tab at the cap", () => {
    for (let index = 0; index < WORKSPACE_TAB_LIMIT; index += 1) {
      expect(store().open(host(`h${index}`))).toBe("opened");
    }
    expect(store().open(host("overflow"))).toBe("limit");
    expect(store().tabs).toHaveLength(WORKSPACE_TAB_LIMIT);
    expect(store().activeHostId).toBe(`h${WORKSPACE_TAB_LIMIT - 1}`);
  });

  it("activates the right neighbour when the active tab closes", () => {
    store().open(host("a"));
    store().open(host("b"));
    store().open(host("c"));
    store().activate("b");

    store().close("b");
    expect(store().tabs.map((tab) => tab.host.hostId)).toEqual(["a", "c"]);
    expect(store().activeHostId).toBe("c");
  });

  it("falls back to the left neighbour and then to no tab", () => {
    store().open(host("a"));
    store().open(host("b"));
    store().activate("b");
    store().close("b");
    expect(store().activeHostId).toBe("a");

    store().close("a");
    expect(store().tabs).toEqual([]);
    expect(store().activeHostId).toBeNull();
  });

  it("keeps the active tab when a background tab closes", () => {
    store().open(host("a"));
    store().open(host("b"));
    store().activate("b");
    store().close("a");
    expect(store().activeHostId).toBe("b");
  });

  it("records status and session id reported by the panel", () => {
    store().open(host("a"));
    store().report("a", "connected", "session-1");
    expect(store().tabs[0]).toMatchObject({ status: "connected", sessionId: "session-1" });

    store().report("a", "disconnected", "session-1");
    expect(store().tabs[0]).toMatchObject({ status: "disconnected", sessionId: "session-1" });

    // 未知主机（标签已被关闭）的上报必须被丢弃。
    store().report("missing", "connected", "session-x");
    expect(store().tabs).toHaveLength(1);
  });

  it("resets tabs and the active selection", () => {
    store().open(host("a"));
    store().report("a", "connected", "session-1");
    store().reset();
    expect(store().tabs).toEqual([]);
    expect(store().activeHostId).toBeNull();
  });
});
