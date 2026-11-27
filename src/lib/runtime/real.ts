import { isTauri } from "@tauri-apps/api/core";

import { commands as bindings, events as bindingEvents } from "../../bindings";
import type { AiEvent } from "../../bindings";
import { commandError } from "../errors";
import { listenForPayload } from "./event-adapter";
import type { BackendClient, BackendCommands, BackendEvents, RuntimeChannel } from "./types";

/**
 * Commands whose Rust implementation actually exists.
 *
 * Real mode is opened **per capability**, not globally. P1b delivered the host
 * layer; sessions, terminal, AI, approval, audit and settings are still
 * fail-closed stubs. Calling an unimplemented command must keep returning
 * `unavailable` instead of implying the whole contract is live.
 *
 * Keep this list in sync with `contract.md` §14.
 */
const DELIVERED_COMMANDS = new Set<keyof BackendCommands>([
  "hostsList",
  "hostsGet",
  "hostsCreate",
  "hostsUpdate",
  "hostsDelete",
  "hostsCredentialsSet",
  "hostsCredentialsStatus",
  "hostsCredentialsClear",
]);

/**
 * Whether the real backend covers a whole user flow.
 *
 * False because connecting also needs `session_*` and `terminal_*` (P1c/P1d).
 * Host metadata commands are individually available; see `isCommandDelivered`.
 */
export const REAL_CONTRACT_READY: boolean = false;

/** Lets the UI explain what real mode can and cannot do right now. */
export function isCommandDelivered(name: keyof BackendCommands): boolean {
  return DELIVERED_COMMANDS.has(name);
}

export function createRealClient(): BackendClient {
  const stops = new Set<() => void>();
  let disposed = false;

  /**
   * Host commands are live; everything else stays unavailable until its phase
   * lands. `isTauri()` is required because the bindings throw outside the shell.
   */
  const requireDelivered = (name: string) => {
    if (disposed || !isTauri()) throw commandError("unavailable", true);
    if (!DELIVERED_COMMANDS.has(name as keyof BackendCommands)) {
      throw commandError("unavailable", true);
    }
  };

  const commands = Object.fromEntries(Object.entries(bindings).map(([name, handler]) => [
    name,
    (...args: unknown[]) => {
      try {
        requireDelivered(name);
        return Reflect.apply(handler as (...a: unknown[]) => unknown, undefined, args);
      } catch (error) {
        return Promise.reject(error);
      }
    },
  ])) as BackendCommands;

  const events = Object.fromEntries(Object.entries(bindingEvents).map(([name, binding]) => [name, {
    listen: async (handler: (payload: unknown) => void) => {
      // Event producers (session status, terminal closed, audit appended) are not
      // delivered yet, so a real subscription would wait forever. Fail closed.
      requireDelivered("events");
      const unlisten = await listenForPayload(binding.listen, handler, () => disposed);
      let active = true;
      const stop = () => {
        if (!active) return;
        active = false;
        stops.delete(stop);
        unlisten();
      };
      if (disposed) stop();
      else stops.add(stop);
      return stop;
    },
  }])) as BackendEvents;

  return {
    mode: "real",
    commands,
    events,
    channels: {
      // PTY is P1d and LLM streaming is P3. Handing back a channel now would give
      // the caller a live-looking stream that never produces data.
      terminal(): RuntimeChannel<ArrayBuffer> {
        throw commandError("unavailable", true);
      },
      ai(): RuntimeChannel<AiEvent> {
        throw commandError("unavailable", true);
      },
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      for (const stop of [...stops]) stop();
    },
  };
}
