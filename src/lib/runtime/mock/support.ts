import { commandError } from "../../errors";

export const TERMINAL_WINDOW_BYTES = 1024 * 1024;
export const TERMINAL_CHUNK_BYTES = 32 * 1024;
export const ACK_TIMEOUT_MS = 30_000;
export const APPROVAL_TTL_MS = 120_000;

export function clone<T>(value: T): T {
  return structuredClone(value);
}

export function id(): string {
  return crypto.randomUUID();
}

export function timestamp(): string {
  return new Date().toISOString();
}

/** Match Rust's deny_unknown_fields without retaining input or rejected values. */
export function assertKnownFields(value: unknown, fields: readonly string[]): void {
  if (typeof value !== "object" || value === null || Array.isArray(value) ||
    Object.keys(value).some((field) => !fields.includes(field))) {
    throw commandError("invalidArgument");
  }
}

export function validateInteger(
  value: number,
  min: number,
  max: number,
  field: string,
): number {
  if (!Number.isInteger(value) || value < min || value > max) {
    throw commandError("invalidArgument", false, { field });
  }
  return value;
}

export function clampDimension(value: number, min: number, max: number): number {
  if (!Number.isFinite(value)) throw commandError("invalidArgument");
  return Math.min(max, Math.max(min, Math.trunc(value)));
}

export function createScheduler() {
  const tasks = new Set<ReturnType<typeof setTimeout>>();
  let disposed = false;

  return {
    schedule(delay: number, task: () => void) {
      if (disposed) return () => {};
      const timer = setTimeout(() => {
        tasks.delete(timer);
        if (!disposed) task();
      }, delay);
      tasks.add(timer);
      return () => {
        clearTimeout(timer);
        tasks.delete(timer);
      };
    },
    dispose() {
      disposed = true;
      for (const task of tasks) clearTimeout(task);
      tasks.clear();
    },
  };
}

export type Scheduler = ReturnType<typeof createScheduler>;

export function createEmitter<T>() {
  const listeners = new Set<(payload: T) => void>();
  let disposed = false;

  return {
    async listen(handler: (payload: T) => void) {
      if (disposed) throw commandError("unavailable", true);
      listeners.add(handler);
      return () => {
        listeners.delete(handler);
      };
    },
    emit(payload: T) {
      if (disposed) return;
      for (const listener of [...listeners]) {
        try {
          listener(clone(payload));
        } catch {
          // Listener failures neither expose payloads nor corrupt the mock state.
        }
      }
    },
    dispose() {
      disposed = true;
      listeners.clear();
    },
  };
}
