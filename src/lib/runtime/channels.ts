import type { RuntimeChannel } from "./types";

export interface ChannelController<T> {
  readonly handle: RuntimeChannel<T>;
  send(payload: T): boolean;
  onClose(listener: () => void): () => void;
}

/** No Tauri globals are touched here, so mock works in an ordinary browser. */
export function createLocalChannel<T>(
  handler: (payload: T) => void,
): ChannelController<T> {
  let receiver: ((payload: T) => void) | null = handler;
  const listeners = new Set<() => void>();

  const handle: RuntimeChannel<T> = Object.freeze({
    get closed() {
      return receiver === null;
    },
    dispose() {
      if (receiver === null) return;
      receiver = null;
      for (const listener of [...listeners]) {
        // Consumer exceptions must never leak payloads to an uncaught error log.
        try {
          listener();
        } catch {
          // Closing a local channel is best-effort and always fail-closed.
        }
      }
      listeners.clear();
    },
  });

  return {
    handle,
    send(payload) {
      if (!receiver) return false;
      try {
        receiver(payload);
        return !handle.closed;
      } catch {
        handle.dispose();
        return false;
      }
    },
    onClose(listener) {
      if (handle.closed) {
        listener();
        return () => {};
      }
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}
