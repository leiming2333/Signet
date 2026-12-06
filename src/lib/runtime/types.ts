import type { Channel } from "@tauri-apps/api/core";

import type { AiEvent, DownloadEvent, UploadEvent, commands, events } from "../../bindings";

export type RuntimeMode = "mock" | "real";

/** A local, adapter-owned handle. It is never serialized to Rust. */
export interface RuntimeChannel<T> {
  readonly closed: boolean;
  // The optional type-only member keeps channels for different payloads distinct.
  readonly payloadType?: T;
  dispose(): void;
}

/** Extracts the payload type a generated event binding delivers to a listener. */
type BindingPayload<Binding> = Binding extends {
  listen: (callback: (event: { payload: infer Payload }) => void) => unknown;
}
  ? Payload
  : never;

type EventKeys = keyof typeof events;

/**
 * Event subscriptions as the frontend consumes them.
 *
 * `contract.md` §7 (v1.2): the generated binding hands the listener a full Tauri
 * `Event<T>`; `real.ts` unwraps `payload` so components and stores only ever see
 * the contract payload type.
 */
export type BackendEvents = {
  [Name in EventKeys]: {
    listen(handler: (payload: BindingPayload<(typeof events)[Name]>) => void): Promise<
      () => void
    >;
  };
};

/**
 * Compile-time guard: the event names above must be exactly the generated ones.
 * Adding an event in Rust without touching this file (or the reverse) fails here.
 */
const _eventSurfaceGuard: Record<EventKeys, keyof BackendEvents> = {
  sessionStatus: "sessionStatus",
  terminalClosed: "terminalClosed",
  auditAppended: "auditAppended",
};
void _eventSurfaceGuard;

/**
 * Adapts one generated command to the local surface: a `Channel<T>` argument
 * becomes a `RuntimeChannel<T>` (adapter-owned handle). Everything else is left
 * exactly as the generator emits it, including the trailing
 * `options?: InvokeOptions` and the `null` result of commands that return
 * nothing.
 *
 * Keeping the generated result type means the runtime surface cannot silently
 * drift from `src/bindings.ts`: renaming, reordering or retyping an IPC
 * argument or return value breaks both adapters at compile time.
 */
type AdaptCommand<Command> = Command extends (
  ...args: infer Args
) => infer Result
  ? (
      ...args: {
        [Index in keyof Args]: Args[Index] extends Channel<infer Payload>
          ? RuntimeChannel<Payload>
          : Args[Index];
      }
    ) => Result
  : never;

/** Derived from bindings: changing an IPC signature breaks both adapters. */
export type BackendCommands = {
  [Name in keyof typeof commands]: AdaptCommand<(typeof commands)[Name]>;
};

export interface BackendClient {
  readonly mode: RuntimeMode;
  readonly commands: BackendCommands;
  readonly events: BackendEvents;
  readonly channels: {
    terminal(handler: (payload: ArrayBuffer) => void): RuntimeChannel<ArrayBuffer>;
    ai(handler: (payload: AiEvent) => void): RuntimeChannel<AiEvent>;
    /**
     * Progress channel for one upload (`contract.md` §8.3). Created by the
     * component that starts the transfer; the backend sends `started`,
     * `progress` and exactly one `finished`.
     */
    upload(handler: (payload: UploadEvent) => void): RuntimeChannel<UploadEvent>;
    /**
     * Progress channel for one download (`contract.md` §8.3). Same shape and
     * ordering rules as `upload`, but bytes flow from SFTP to a local file
     * selected in the native save dialog.
     */
    download(handler: (payload: DownloadEvent) => void): RuntimeChannel<DownloadEvent>;
  };
  /**
   * Whether this backend actually delivers a command.
   *
   * The UI asks the client, not the adapter module: importing `real.ts` to read
   * its delivered-command list would pull the Tauri adapter into every chunk
   * and defeat the dynamic split in `index.ts`.
   */
  supports(name: keyof BackendCommands): boolean;
  dispose(): void;
}