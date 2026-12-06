import type { TerminalClosedEvent, TerminalCloseReason, TerminalInfo } from "../../../bindings";
import { commandError } from "../../errors";
import type { ChannelController } from "../channels";
import type { RuntimeChannel } from "../types";
import type { MockSessions } from "./sessions";
import { ACK_TIMEOUT_MS, clampDimension, clone, id, TERMINAL_CHUNK_BYTES, TERMINAL_WINDOW_BYTES, type Scheduler } from "./support";

type Source = { bytes: Uint8Array | null; remaining: number; offset: number };
type Attachment = {
  info: TerminalInfo;
  channel: ChannelController<ArrayBuffer>;
  queue: Source[];
  sent: number;
  acked: number;
  pumping: boolean;
  cancelPump: (() => void) | null;
  cancelTimeout: (() => void) | null;
  stopClose: () => void;
};

export function createTerminal(options: {
  sessions: MockSessions;
  scheduler: Scheduler;
  channel: (handle: RuntimeChannel<ArrayBuffer>) => ChannelController<ArrayBuffer>;
  closed: (event: TerminalClosedEvent) => void;
}) {
  const attachments = new Map<string, Attachment>();

  function close(sessionId: string, reason: TerminalCloseReason) {
    const attachment = attachments.get(sessionId);
    if (!attachment) return;
    attachments.delete(sessionId);
    attachment.cancelPump?.();
    attachment.cancelTimeout?.();
    attachment.stopClose();
    attachment.queue.length = 0;
    attachment.channel.handle.dispose();
    options.closed({ sessionId, terminalId: attachment.info.terminalId, reason, message: null });
  }

  function armTimeout(attachment: Attachment) {
    attachment.cancelTimeout?.();
    attachment.cancelTimeout = attachment.sent > attachment.acked
      ? options.scheduler.schedule(ACK_TIMEOUT_MS, () => close(attachment.info.sessionId, "ackTimeout"))
      : null;
  }

  function queuePump(attachment: Attachment) {
    if (attachment.cancelPump || attachment.pumping || attachments.get(attachment.info.sessionId) !== attachment) return;
    attachment.cancelPump = options.scheduler.schedule(16, () => {
      attachment.cancelPump = null;
      pump(attachment);
    });
  }

  function pump(attachment: Attachment) {
    if (attachment.pumping || attachments.get(attachment.info.sessionId) !== attachment) return;
    attachment.pumping = true;
    try {
      // Bound each batch. Queued burst data is a byte count, not an unbounded
      // preallocated buffer; new fixture bytes are generated only when consumed.
      for (let count = 0; count < 4 && attachment.queue.length; count += 1) {
        const capacity = TERMINAL_WINDOW_BYTES - (attachment.sent - attachment.acked);
        if (capacity <= 0) break;
        const source = attachment.queue[0];
        const size = Math.min(source.remaining, TERMINAL_CHUNK_BYTES, capacity);
        const bytes = new Uint8Array(size);
        if (source.bytes) bytes.set(source.bytes.subarray(source.offset, source.offset + size));
        else bytes.fill(120);
        source.remaining -= size;
        source.offset += size;
        if (!source.remaining) attachment.queue.shift();
        const previouslyIdle = attachment.sent === attachment.acked;
        attachment.sent += size;
        if (previouslyIdle) armTimeout(attachment);
        if (!attachment.channel.send(bytes.buffer)) {
          close(attachment.info.sessionId, "backendError");
          break;
        }
        // A receiver may dispose, detach or reconnect synchronously. Do not
        // continue sending the rest of the batch to a retired attachment.
        if (attachments.get(attachment.info.sessionId) !== attachment) break;
      }
    } finally {
      attachment.pumping = false;
    }
    if (attachment.queue.length && attachment.sent - attachment.acked < TERMINAL_WINDOW_BYTES) queuePump(attachment);
  }

  function get(sessionId: string) {
    options.sessions.requireConnected(sessionId);
    const attachment = attachments.get(sessionId);
    if (!attachment) throw commandError("terminalNotAttached", true, { sessionId });
    return attachment;
  }

  function fixedOutput(attachment: Attachment, text: string) {
    const bytes = new TextEncoder().encode(text);
    attachment.queue.push({ bytes, remaining: bytes.byteLength, offset: 0 });
    queuePump(attachment);
  }

  return {
    close,
    burst(sessionId: string, bytes: number) {
      const attachment = get(sessionId);
      if (!Number.isSafeInteger(bytes) || bytes < 1 || bytes > 8 * TERMINAL_WINDOW_BYTES) throw commandError("invalidArgument");
      attachment.queue.push({ bytes: null, remaining: bytes, offset: 0 });
      queuePump(attachment);
    },
    metadata(sessionId: string) {
      const attachment = attachments.get(sessionId);
      return attachment ? { sentBytes: attachment.sent, ackedBytes: attachment.acked, windowBytes: attachment.info.windowBytes } : null;
    },
    commands: {
      terminalAttach: async (sessionId: string, cols: number, rows: number, output: RuntimeChannel<ArrayBuffer>) => {
        options.sessions.requireConnected(sessionId);
        if (attachments.has(sessionId)) throw commandError("terminalAlreadyAttached");
        const channel = options.channel(output);
        if (output.closed) throw commandError("unavailable", true);
        const info: TerminalInfo = { sessionId, terminalId: id(), cols: clampDimension(cols, 20, 1000), rows: clampDimension(rows, 5, 500), windowBytes: TERMINAL_WINDOW_BYTES };
        const attachment: Attachment = { info, channel, queue: [], sent: 0, acked: 0, pumping: false, cancelPump: null, cancelTimeout: null, stopClose: () => {} };
        attachments.set(sessionId, attachment);
        attachment.stopClose = channel.onClose(() => close(sessionId, "backendError"));
        fixedOutput(attachment, "Signet 模拟终端：不会执行任何真实命令。\r\ndemo$ ");
        return clone(info);
      },
      terminalWrite: async (sessionId: string, data: string) => {
        const attachment = get(sessionId);
        if (typeof data !== "string" || !data || new TextEncoder().encode(data).byteLength > 65536) throw commandError("invalidArgument", false, { field: "data" });
        // Do not echo, parse, retain, log or execute the supplied input.
        fixedOutput(attachment, "\r\n[模拟终端：输入已接收，未执行命令]\r\ndemo$ ");
        return null;
      },
      terminalResize: async (sessionId: string, cols: number, rows: number) => {
        const attachment = get(sessionId);
        attachment.info.cols = clampDimension(cols, 20, 1000);
        attachment.info.rows = clampDimension(rows, 5, 500);
        return null;
      },
      terminalAck: async (sessionId: string, bytes: number) => {
        const attachment = attachments.get(sessionId);
        if (!attachment) return null;
        if (!Number.isSafeInteger(bytes) || bytes < 0) throw commandError("invalidArgument");
        const acked = Math.min(bytes, attachment.sent);
        if (acked <= attachment.acked) return null;
        attachment.acked = acked;
        armTimeout(attachment);
        queuePump(attachment);
        return null;
      },
      terminalDetach: async (sessionId: string) => {
        close(sessionId, "userDetach");
        return null;
      },
    },
    dispose() {
      for (const sessionId of [...attachments.keys()]) close(sessionId, "userDetach");
    },
  };
}

export type MockTerminal = ReturnType<typeof createTerminal>;
