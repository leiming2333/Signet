import type { EventCallback } from "@tauri-apps/api/event";
import { describe, expect, it, vi } from "vitest";

import type { SessionStatusEvent, TerminalClosedEvent } from "../../bindings";
import { listenForPayload } from "./event-adapter";

describe("v1.2 Event<T> adaptation", () => {
  it("unwraps exactly payload and does not forward envelope metadata", async () => {
    let callback: EventCallback<TerminalClosedEvent> | null = null;
    const unlisten = vi.fn();
    const payload: TerminalClosedEvent = { sessionId: "opaque-session", terminalId: "opaque-terminal", reason: "remoteEof", message: null };
    const receiver = vi.fn();
    const stop = await listenForPayload<TerminalClosedEvent>(async (handler) => { callback = handler; return unlisten; }, receiver, () => false);
    callback!({ event: "terminal-closed", id: 7, payload });
    expect(receiver).toHaveBeenCalledWith(payload);
    expect(receiver.mock.calls[0][0]).not.toHaveProperty("payload");
    stop();
    stop();
    callback!({ event: "terminal-closed", id: 7, payload });
    expect(receiver).toHaveBeenCalledTimes(1);
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("cleans up a listener that resolves after runtime disposal", async () => {
    let disposed = false;
    let complete: (() => void) | null = null;
    const unlisten = vi.fn();
    const listener = listenForPayload<SessionStatusEvent>(() => new Promise((resolve) => { complete = () => resolve(unlisten); }), vi.fn(), () => disposed);
    disposed = true;
    complete!();
    const stop = await listener;
    expect(unlisten).toHaveBeenCalledTimes(1);
    stop();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("swallows consumer exceptions without writing an event or secret to console", async () => {
    let callback: EventCallback<TerminalClosedEvent> | null = null;
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    const stop = await listenForPayload<TerminalClosedEvent>(async (handler) => { callback = handler; return () => {}; }, () => { throw new Error("untrusted-event-fixture"); }, () => false);
    expect(() => callback!({ event: "terminal-closed", id: 1, payload: { sessionId: "opaque", terminalId: "opaque", reason: "backendError", message: null } })).not.toThrow();
    expect(log).not.toHaveBeenCalled();
    stop();
  });
});
