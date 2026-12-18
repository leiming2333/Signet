import type { AiEvent, AuditAppendedEvent, DownloadEvent, SessionStatusEvent, TerminalClosedEvent, UploadEvent } from "../../bindings";
import { commandError } from "../errors";
import { orderedAiReceiver } from "./ai-sequence";
import { createLocalChannel, type ChannelController } from "./channels";
import { createAgent, type MockAgent } from "./mock/agent";
import { createAudit } from "./mock/audit";
import { createMockConfirmation } from "./mock/confirmation";
import { createFaults, type MockFaults } from "./mock/faults";
import { createHosts } from "./mock/hosts";
import { createSessions, type MockSessions } from "./mock/sessions";
import { createSettings } from "./mock/settings";
import { createEmitter, createScheduler } from "./mock/support";
import { createTerminal, type MockTerminal } from "./mock/terminal";
import { createTransfers, type MockTransfers } from "./mock/transfers";
import { createUpdate } from "./mock/update";
import type { BackendClient, BackendCommands, RuntimeChannel } from "./types";

export function createMockRuntime(options: { seed?: boolean; development?: boolean } = {}) {
  const scheduler = createScheduler();
  const faults = createFaults();
  const confirmation = createMockConfirmation();
  const sessionStatus = createEmitter<SessionStatusEvent>();
  const terminalClosed = createEmitter<TerminalClosedEvent>();
  const auditAppended = createEmitter<AuditAppendedEvent>();
  const terminalChannels = new WeakMap<RuntimeChannel<ArrayBuffer>, ChannelController<ArrayBuffer>>();
  const aiChannels = new WeakMap<RuntimeChannel<AiEvent>, ChannelController<AiEvent>>();
  const uploadChannels = new WeakMap<RuntimeChannel<UploadEvent>, ChannelController<UploadEvent>>();
  const downloadChannels = new WeakMap<RuntimeChannel<DownloadEvent>, ChannelController<DownloadEvent>>();
  const openChannels = new Set<
    | RuntimeChannel<ArrayBuffer>
    | RuntimeChannel<AiEvent>
    | RuntimeChannel<UploadEvent>
    | RuntimeChannel<DownloadEvent>
  >();
  let disposed = false;
  let sessions: MockSessions;
  let terminal: MockTerminal;
  let agent: MockAgent;
  let transfers: MockTransfers;

  const audit = createAudit({ faults: faults.get, appended: auditAppended.emit });
  const settings = createSettings(faults.get);
  const update = createUpdate(faults.get);
  const hosts = createHosts({
    seed: options.seed ?? true,
    faults: faults.get,
    connectionForHost: (hostId) => sessions?.connectionForHost(hostId) ?? { state: "idle", sessionId: null, errorCode: null, errorMessage: null },
    inUse: (hostId) => sessions?.inUse(hostId) ?? false,
    onChanged: (hostId) => sessions?.invalidateChallenges(hostId),
  });
  sessions = createSessions({
    hosts, faults: faults.get, scheduler, audit, status: sessionStatus.emit,
    invalidate: (sessionId, reason) => {
      terminal?.close(sessionId, reason === "replaced" ? "replaced" : reason === "closed" ? "userDetach" : "connectionLost");
      agent?.invalidate(sessionId, reason);
      // A transfer cannot outlive its transport (§5.6), so it is cancelled.
      transfers?.cancelSession(sessionId);
    },
  });

  const requireChannel = <T>(map: WeakMap<RuntimeChannel<T>, ChannelController<T>>, handle: RuntimeChannel<T>) => {
    const channel = map.get(handle);
    if (!channel || handle.closed) throw commandError("invalidArgument");
    // A channel belongs to exactly one attachment/run. Sharing would silently
    // mix sessions and defeat per-channel ordering and cleanup.
    map.delete(handle);
    return channel;
  };
  terminal = createTerminal({ sessions, scheduler, channel: (handle) => requireChannel(terminalChannels, handle), closed: terminalClosed.emit });
  agent = createAgent({ sessions, hosts, audit, settings, faults: faults.get, scheduler, confirmation, channel: (handle) => requireChannel(aiChannels, handle) });
  transfers = createTransfers({
    sessions,
    audit,
    scheduler,
    uploadChannel: (handle) => requireChannel(uploadChannels, handle),
    downloadChannel: (handle) => requireChannel(downloadChannels, handle),
  });

  const handlers = {
    ...hosts.commands, ...sessions.commands, ...terminal.commands,
    ...agent.commands, ...audit.commands, ...settings.commands,
    ...transfers.commands, ...update.commands,
  } satisfies BackendCommands;

  // A descriptor wrapper only checks lifetime. It never records arguments,
  // especially one-shot credentials and terminal input.
  const commands = Object.fromEntries(Object.entries(handlers).map(([name, handler]) => [
    name,
    (...args: unknown[]) => disposed
      ? Promise.reject(commandError("unavailable", true))
      : Reflect.apply(handler, undefined, args) as Promise<unknown>,
  ])) as BackendCommands;

  const client: BackendClient = {
    mode: "mock",
    commands,
    events: {
      sessionStatus: { listen: sessionStatus.listen },
      terminalClosed: { listen: terminalClosed.listen },
      auditAppended: { listen: auditAppended.listen },
    },
    channels: {
      terminal(handler) {
        if (disposed) throw commandError("unavailable", true);
        const channel = createLocalChannel(handler);
        terminalChannels.set(channel.handle, channel);
        openChannels.add(channel.handle);
        channel.onClose(() => openChannels.delete(channel.handle));
        return channel.handle;
      },
      ai(handler) {
        if (disposed) throw commandError("unavailable", true);
        const channel = createLocalChannel(orderedAiReceiver(handler));
        aiChannels.set(channel.handle, channel);
        openChannels.add(channel.handle);
        channel.onClose(() => openChannels.delete(channel.handle));
        return channel.handle;
      },
      upload(handler) {
        if (disposed) throw commandError("unavailable", true);
        const channel = createLocalChannel(handler);
        uploadChannels.set(channel.handle, channel);
        openChannels.add(channel.handle);
        channel.onClose(() => openChannels.delete(channel.handle));
        return channel.handle;
      },
      download(handler) {
        if (disposed) throw commandError("unavailable", true);
        const channel = createLocalChannel(handler);
        downloadChannels.set(channel.handle, channel);
        openChannels.add(channel.handle);
        channel.onClose(() => openChannels.delete(channel.handle));
        return channel.handle;
      },
    },
    // The mock implements the whole contract surface.
    supports: () => true,
    dispose() {
      if (disposed) return;
      disposed = true;
      agent.dispose();
      terminal.dispose();
      transfers.dispose();
      confirmation.dispose();
      for (const channel of [...openChannels]) channel.dispose();
      scheduler.dispose();
      sessionStatus.dispose();
      terminalClosed.dispose();
      auditAppended.dispose();
      hosts.dispose();
      sessions.dispose();
      audit.dispose();
      settings.dispose();
      update.dispose();
    },
  };

  return {
    client,
    confirmation,
    // This object is local dev tooling, never part of BackendClient/IPC. A
    // production build cannot expose the fixture switches through this factory.
    controls: import.meta.env.DEV && options.development ? {
      setFaults: (patch: Partial<MockFaults>) => faults.set(patch),
      disconnect: sessions.disconnect,
      terminalBurst: terminal.burst,
      terminalMetadata: terminal.metadata,
    } : null,
  };
}

export type MockRuntime = ReturnType<typeof createMockRuntime>;
