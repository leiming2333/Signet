import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { connected, mockRuntime } from "../../test/runtime-helpers";
import type { TerminalClosedEvent } from "../../bindings";
import type { MockRuntime } from "./mock";
import { TERMINAL_WINDOW_BYTES } from "./mock/support";

describe("mock terminal flow control", () => {
  let runtime: MockRuntime;
  beforeEach(() => { vi.useFakeTimers(); runtime = mockRuntime(); });
  afterEach(() => { runtime.client.dispose(); vi.useRealTimers(); });

  it("stops at 1 MiB outstanding, resumes on cumulative ack, and ignores old ack", async () => {
    const { session } = await connected(runtime);
    const chunks: number[] = [];
    const channel = runtime.client.channels.terminal((bytes) => chunks.push(bytes.byteLength));
    await runtime.client.commands.terminalAttach(session.sessionId, 80, 24, channel);
    await vi.advanceTimersByTimeAsync(16);
    let metadata = runtime.controls!.terminalMetadata(session.sessionId)!;
    await runtime.client.commands.terminalAck(session.sessionId, metadata.sentBytes);
    const baseline = metadata.sentBytes;
    runtime.controls!.terminalBurst(session.sessionId, 2 * TERMINAL_WINDOW_BYTES);
    await vi.advanceTimersByTimeAsync(300);
    metadata = runtime.controls!.terminalMetadata(session.sessionId)!;
    expect(metadata.sentBytes - metadata.ackedBytes).toBe(TERMINAL_WINDOW_BYTES);
    expect(chunks.every((bytes) => bytes <= 32768)).toBe(true);
    await runtime.client.commands.terminalAck(session.sessionId, metadata.sentBytes);
    await runtime.client.commands.terminalAck(session.sessionId, baseline);
    await vi.advanceTimersByTimeAsync(300);
    metadata = runtime.controls!.terminalMetadata(session.sessionId)!;
    expect(metadata.sentBytes - baseline).toBe(2 * TERMINAL_WINDOW_BYTES);
    await runtime.client.commands.terminalAck(session.sessionId, Number.MAX_SAFE_INTEGER);
    expect(runtime.controls!.terminalMetadata(session.sessionId)!.ackedBytes).toBe(metadata.sentBytes);
  });

  it("closes only the PTY after 30 seconds without progress", async () => {
    const { session } = await connected(runtime);
    const events: TerminalClosedEvent[] = [];
    await runtime.client.events.terminalClosed.listen((event) => events.push(event));
    await runtime.client.commands.terminalAttach(session.sessionId, 1, 9999, runtime.client.channels.terminal(() => {}));
    await vi.advanceTimersByTimeAsync(30_100);
    expect(events).toHaveLength(1);
    expect(events[0].reason).toBe("ackTimeout");
    expect((await runtime.client.commands.sessionsList())[0].state).toBe("connected");
    await expect(runtime.client.commands.terminalWrite(session.sessionId, "x")).rejects.toMatchObject({ code: "terminalNotAttached" });
    const next = await runtime.client.commands.terminalAttach(session.sessionId, 1, 9999, runtime.client.channels.terminal(() => {}));
    expect(next).toMatchObject({ cols: 20, rows: 500, windowBytes: TERMINAL_WINDOW_BYTES });
  });

  it("detaches on channel close and retires the attachment on reconnect", async () => {
    const { session } = await connected(runtime);
    const events: TerminalClosedEvent[] = [];
    await runtime.client.events.terminalClosed.listen((event) => events.push(event));
    const channel = runtime.client.channels.terminal(() => {});
    await runtime.client.commands.terminalAttach(session.sessionId, 80, 24, channel);
    channel.dispose();
    expect(events[0].reason).toBe("backendError");
    await runtime.client.commands.terminalAttach(session.sessionId, 80, 24, runtime.client.channels.terminal(() => {}));
    const next = await runtime.client.commands.sessionReconnect(session.sessionId);
    expect(events.at(-1)?.reason).toBe("replaced");
    expect(next.sessionId).not.toBe(session.sessionId);
    expect(runtime.controls!.terminalMetadata(session.sessionId)).toBeNull();
  });

  it("rejects oversized UTF-8 input and does not echo user input", async () => {
    const { session } = await connected(runtime);
    const output: string[] = [];
    await runtime.client.commands.terminalAttach(session.sessionId, 80, 24, runtime.client.channels.terminal((bytes) => output.push(new TextDecoder().decode(bytes))));
    await expect(runtime.client.commands.terminalWrite(session.sessionId, "界".repeat(22000))).rejects.toMatchObject({ code: "invalidArgument" });
    await runtime.client.commands.terminalWrite(session.sessionId, "private-user-input");
    await vi.advanceTimersByTimeAsync(20);
    expect(output.join("")).not.toContain("private-user-input");
  });

  it("will not reuse an attachment channel for a second terminal", async () => {
    const { session } = await connected(runtime);
    const channel = runtime.client.channels.terminal(() => {});
    await runtime.client.commands.terminalAttach(session.sessionId, 80, 24, channel);
    await runtime.client.commands.terminalDetach(session.sessionId);
    await expect(runtime.client.commands.terminalAttach(session.sessionId, 80, 24, channel)).rejects.toMatchObject({ code: "invalidArgument" });
  });
});
