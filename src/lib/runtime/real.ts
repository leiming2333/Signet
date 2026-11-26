import { Channel, isTauri } from "@tauri-apps/api/core";

import { commands as bindings, events as bindingEvents } from "../../bindings";
import type { AiEvent } from "../../bindings";
import { commandError } from "../errors";
import { orderedAiReceiver } from "./ai-sequence";
import { createLocalChannel, type ChannelController } from "./channels";
import { listenForPayload } from "./event-adapter";
import type { BackendClient, BackendCommands, BackendEvents, RuntimeChannel } from "./types";

/** Explicit release blocker: target commands are not yet implemented in Rust. */
export const REAL_CONTRACT_READY: boolean = false;

export function createRealClient(): BackendClient {
  const terminalChannels = new WeakMap<RuntimeChannel<ArrayBuffer>, Channel<ArrayBuffer>>();
  const aiChannels = new WeakMap<RuntimeChannel<AiEvent>, Channel<AiEvent>>();
  const localChannels = new Set<RuntimeChannel<unknown>>();
  const stops = new Set<() => void>();
  let disposed = false;

  const requireReady = () => {
    if (disposed || !REAL_CONTRACT_READY || !isTauri()) throw commandError("unavailable", true);
  };
  const terminalBinding = (handle: RuntimeChannel<ArrayBuffer>) => {
    requireReady();
    const channel = terminalChannels.get(handle);
    if (!channel || handle.closed) throw commandError("invalidArgument");
    terminalChannels.delete(handle);
    return channel;
  };
  const aiBinding = (handle: RuntimeChannel<AiEvent>) => {
    requireReady();
    const channel = aiChannels.get(handle);
    if (!channel || handle.closed) throw commandError("invalidArgument");
    aiChannels.delete(handle);
    return channel;
  };

  const handlers = {
    ...bindings,
    terminalAttach: (sessionId, cols, rows, output, options) => bindings.terminalAttach(sessionId, cols, rows, terminalBinding(output), options),
    aiSendMessage: (sessionId, text, onEvent, options) => bindings.aiSendMessage(sessionId, text, aiBinding(onEvent), options),
  } satisfies BackendCommands;

  const commands = Object.fromEntries(Object.entries(handlers).map(([name, handler]) => [name, (...args: unknown[]) => {
    try {
      requireReady();
      return Reflect.apply(handler, undefined, args);
    } catch (error) {
      return Promise.reject(error);
    }
  }])) as BackendCommands;

  const events = Object.fromEntries(Object.entries(bindingEvents).map(([name, binding]) => [name, {
    listen: async (handler: (payload: unknown) => void) => {
      requireReady();
      // v1.2 bindings provide Event<T>; only payload reaches BackendClient.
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

  function link<T>(local: ChannelController<T>, remote: Channel<T>) {
    localChannels.add(local.handle);
    local.onClose(() => {
      remote.onmessage = () => {};
      localChannels.delete(local.handle);
    });
    return local.handle;
  }

  return {
    mode: "real", commands, events,
    channels: {
      terminal(handler) {
        requireReady();
        const local = createLocalChannel(handler);
        const remote = new Channel<ArrayBuffer>((payload) => local.send(payload));
        terminalChannels.set(local.handle, remote);
        return link(local, remote);
      },
      ai(handler) {
        requireReady();
        const local = createLocalChannel(orderedAiReceiver(handler));
        const remote = new Channel<AiEvent>((payload) => local.send(payload));
        aiChannels.set(local.handle, remote);
        return link(local, remote);
      },
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      for (const stop of [...stops]) stop();
      for (const channel of [...localChannels]) channel.dispose();
    },
  };
}
