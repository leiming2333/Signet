import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { connected, mockRuntime } from "../../../test/runtime-helpers";
import type { BackendClient } from "../../../lib/runtime/types";
import { useTransfer } from "./useTransfer";

/**
 * The remote tree is per-session state (`contract.md` §14.28).
 *
 * These tests exercise the hook directly: the workspace's "断开" button leaves
 * the workspace entirely, so a reconnect cannot be driven through the panel.
 * The hook contract is what matters here — new session means new tree.
 */
function setup(client: BackendClient, sessionId: string | null) {
  return renderHook(
    ({ sessionId, resetToken }: { sessionId: string | null; resetToken: number }) =>
      useTransfer({
        client,
        sessionId,
        resetToken,
        busy: false,
        onError: vi.fn(),
        notify: { current: vi.fn() },
      }),
    { initialProps: { sessionId, resetToken: 0 } },
  );
}

describe("useTransfer tree lifecycle", () => {
  let runtime: ReturnType<typeof mockRuntime> | null = null;

  afterEach(() => {
    runtime?.client.dispose();
    runtime = null;
    vi.restoreAllMocks();
  });

  it("loads a tree root and keeps expanded branches", async () => {
    runtime = mockRuntime();
    const { session } = await connected(runtime);
    const { result } = setup(runtime.client, session.sessionId);

    await act(async () => {
      result.current.openTree("/home/demo");
    });
    await act(async () => {
      await vi.waitFor(() => expect(result.current.treeChildren["/home/demo"]).toBeTruthy());
    });
    expect(result.current.treeRoot).toBe("/home/demo");

    await act(async () => {
      result.current.toggleTreeNode("/home/demo/logs");
    });
    await act(async () => {
      await vi.waitFor(() => expect(result.current.treeChildren["/home/demo/logs"]).toBeTruthy());
    });
    expect(result.current.treeExpanded["/home/demo/logs"]).toBe(true);
  });

  it("drops the whole tree when the session resets", async () => {
    runtime = mockRuntime();
    const { session } = await connected(runtime);
    const { result, rerender } = setup(runtime.client, session.sessionId);

    await act(async () => {
      result.current.openTree("/home/demo");
    });
    await act(async () => {
      await vi.waitFor(() => expect(result.current.treeRoot).toBe("/home/demo"));
    });

    // A reconnect hands the hook a new session generation.
    rerender({ sessionId: "new-session-id", resetToken: 1 });

    // Stale paths from the old session must never be reused: the new session
    // may have different permissions and a different home directory.
    expect(result.current.treeRoot).toBeNull();
    expect(result.current.treeChildren).toEqual({});
    expect(result.current.treeExpanded).toEqual({});
    expect(result.current.treeErrors).toEqual({});
  });

  it("does not refetch a node that is already loaded", async () => {
    runtime = mockRuntime();
    const { session } = await connected(runtime);
    const calls: string[] = [];
    const original = runtime.client.commands.remoteListDir.bind(runtime.client.commands);
    vi.spyOn(runtime.client.commands, "remoteListDir").mockImplementation(
      async (sessionId: string, path: string) => {
        calls.push(path);
        return original(sessionId, path);
      },
    );

    const { result } = setup(runtime.client, session.sessionId);
    await act(async () => {
      result.current.openTree("/home/demo");
    });
    await act(async () => {
      await vi.waitFor(() => expect(result.current.treeChildren["/home/demo"]).toBeTruthy());
    });

    await act(async () => {
      result.current.toggleTreeNode("/home/demo");
    });
    await act(async () => {
      result.current.toggleTreeNode("/home/demo");
    });

    expect(calls.filter((path) => path === "/home/demo")).toHaveLength(1);
  });
});
