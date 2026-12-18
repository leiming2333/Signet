import { Channel, isTauri } from "@tauri-apps/api/core";

import { commands as bindings, events as bindingEvents } from "../../bindings";
import type { AiEvent, DownloadEvent, UploadEvent } from "../../bindings";
import { commandError } from "../errors";
import { orderedAiReceiver } from "./ai-sequence";
import { listenForPayload } from "./event-adapter";
import type { BackendClient, BackendCommands, BackendEvents, RuntimeChannel } from "./types";

/**
 * Commands whose Rust implementation actually exists.
 *
 * Real mode is opened **per capability**, not globally. P1b delivered the host
 * layer, P1c the SSH session layer, P1d the PTY layer, P2 the audit ledger,
 * settings and approvals, and P3 the AI conversation with tool execution. Every
 * command in the 43-command contract is now listed here; the gate remains so a
 * future command cannot silently become callable before its backend lands.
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
  // Native file picker for `keyPath`. Returns a path string only; the backend
  // never opens or reads the file (contract v1.6).
  "hostsPickKeyFile",
  // v2.1: read-only preview of `~/.ssh/config`. The backend reads a fixed path
  // and returns metadata only; importing still goes through `hostsCreate`.
  "hostsImportSshConfig",
  // File upload (contract v1.7). The picker returns an opaque token, never a
  // local path; `uploadStart` moves bytes from disk to SFTP inside Rust.
  "transferPickLocalFile",
  "uploadStart",
  "uploadCancel",
  // File browsing and download (contract v1.8). The save dialog returns an
  // opaque token; `downloadStart` writes the remote file to a local target
  // inside Rust without exposing the path to the webview.
  "remoteListDir",
  "transferPickSavePath",
  "downloadStart",
  "downloadCancel",
  // P1c: SSH transport, host-key challenge, session lifecycle.
  "sessionsList",
  "sessionConnect",
  "sessionResolveHostKey",
  "sessionClose",
  // P2b: reconnect retires the old session and opens a new one.
  "sessionReconnect",
  // P1d: PTY attach, input, resize, flow-control ack, detach.
  "terminalAttach",
  "terminalWrite",
  "terminalResize",
  "terminalAck",
  "terminalDetach",
  // P2: append-only audit ledger, hash-chain verification.
  "auditList",
  "auditGet",
  "auditVerify",
  // Settings v2.0: multiple saved providers, per-provider keys and model lists.
  "settingsGet",
  "settingsCreateProvider",
  "settingsUpdateProvider",
  "settingsDeleteProvider",
  "settingsSetProviderApiKey",
  "settingsClearProviderApiKey",
  "settingsUpdateProviderModels",
  "settingsUpdateLlm",
  // One-shot connectivity self-test against a saved provider + saved model.
  "settingsTestLlm",
  // Read-only discovery of the models one provider advertises.
  "settingsListModels",
  // P3: AI conversation. Tool calls create proposals that require a human
  // decision; the run loop executes only after the approval and its audit row.
  "aiConversationGet",
  "aiSendMessage",
  "aiCancelRun",
  // Approval state machine, native confirmation and conversation-scope grants.
  "approvalDecide",
  // v2.3: fixed-target update check (GitHub Releases) and fixed release page.
  "appCheckUpdate",
  "appOpenReleasePage",
]);

/**
 * Events the backend actually emits.
 *
 * `audit-appended` and `session-status` are delivered; AI channel events are
 * part of the AI channel itself, not this event surface.
 */
const DELIVERED_EVENTS = new Set<keyof BackendEvents>([
  "terminalClosed",
  "auditAppended",
  "sessionStatus",
]);

/**
 * Whether the real backend covers a whole user flow.
 *
 * True since the approval service, the native confirmation dialog and the AI
 * tool execution loop are wired. This is not a claim that every manual
 * acceptance step has been run; `contract.md` §14 and the release checklist
 * still track CSP and the manual desktop pass.
 */
export const REAL_CONTRACT_READY: boolean = true;

/** Same question for events; the panel must not subscribe to a dead feed. */
export function isEventDelivered(name: keyof BackendEvents): boolean {
  return DELIVERED_EVENTS.has(name);
}

/**
 * Marks a local channel handle so the command wrapper can hand the underlying
 * Tauri channel to the generated binding instead of the wrapper object.
 */
const RAW_CHANNEL = Symbol("signet.raw-channel");
type RawCarrier = { [RAW_CHANNEL]: Channel<unknown> };

/**
 * Creates a runtime channel around one Tauri channel.
 *
 * The wrapper is what components hold; only the runtime may see the raw Tauri
 * channel, and `dispose` drops the local handler so late frames are ignored.
 */
function createChannel<T>(handler: (payload: T) => void): RuntimeChannel<T> {
  const channel = new Channel<T>();
  channel.onmessage = (payload) => handler(payload);
  let closed = false;
  const handle = {
    get closed() {
      return closed;
    },
    dispose() {
      if (closed) return;
      closed = true;
      channel.onmessage = () => {};
    },
    [RAW_CHANNEL]: channel,
  };
  return handle as RuntimeChannel<T>;
}

/**
 * Creates the `Channel<ArrayBuffer>` the PTY output flows through.
 *
 * Disposing stops local delivery, but a Tauri channel has no public close: the
 * backend notices a dead webview channel on its own (send failure or the 30 s
 * ack timeout) and emits `terminal-closed`.
 */
function createTerminalChannel(
  handler: (payload: ArrayBuffer) => void,
): RuntimeChannel<ArrayBuffer> {
  return createChannel(handler);
}

function unwrapChannel(value: unknown): unknown {
  if (typeof value === "object" && value !== null && RAW_CHANNEL in value) {
    return (value as RawCarrier)[RAW_CHANNEL];
  }
  return value;
}

export function createRealClient(): BackendClient {
  const stops = new Set<() => void>();
  let disposed = false;

  const requireShell = () => {
    if (disposed || !isTauri()) throw commandError("unavailable", true);
  };

  /**
   * Host, session and terminal commands are live; everything else stays
   * unavailable until its phase lands. `isTauri()` is required because the
   * bindings throw outside the shell.
   */
  const requireDelivered = (name: string) => {
    requireShell();
    if (!DELIVERED_COMMANDS.has(name as keyof BackendCommands)) {
      throw commandError("unavailable", true);
    }
  };

  const commands = Object.fromEntries(Object.entries(bindings).map(([name, handler]) => [
    name,
    (...args: unknown[]) => {
      try {
        requireDelivered(name);
        return Reflect.apply(handler as (...a: unknown[]) => unknown, undefined, args.map(unwrapChannel));
      } catch (error) {
        return Promise.reject(error);
      }
    },
  ])) as BackendCommands;

  const events = Object.fromEntries(Object.entries(bindingEvents).map(([name, binding]) => [name, {
    listen: async (handler: (payload: unknown) => void) => {
      requireShell();
      if (!DELIVERED_EVENTS.has(name as keyof BackendEvents)) {
        throw commandError("unavailable", true);
      }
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
      terminal: (handler: (payload: ArrayBuffer) => void) => createTerminalChannel(handler),
      // P3 delivers the full run stream: text deltas, tool cards, proposals,
      // approval results and one terminal `runFinished`. The ordering guard is
      // applied here, not only in the mock: a duplicated or out-of-order frame
      // from the real channel would otherwise be appended to the transcript
      // twice, and a second `runFinished` would close a run that is still live.
      ai: (handler: (payload: AiEvent) => void) =>
        createChannel<AiEvent>(orderedAiReceiver(handler)),
      // v1.7: `started` / `progress` / exactly one `finished` per upload.
      upload: (handler: (payload: UploadEvent) => void) => createChannel<UploadEvent>(handler),
      // v1.8: same contract for downloads, data flows from SFTP to disk in Rust.
      download: (handler: (payload: DownloadEvent) => void) =>
        createChannel<DownloadEvent>(handler),
    },
    supports: (name) => DELIVERED_COMMANDS.has(name),
    dispose() {
      if (disposed) return;
      disposed = true;
      for (const stop of [...stops]) stop();
    },
  };
}
