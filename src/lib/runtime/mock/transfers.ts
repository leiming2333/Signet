import type { CommandError, LocalFileSelection, UploadEvent, UploadInfo } from "../../../bindings";
import { commandError } from "../../errors";
import type { ChannelController } from "../channels";
import type { RuntimeChannel } from "../types";
import type { MockAudit } from "./audit";
import type { MockSessions } from "./sessions";
import { clone, id, timestamp, type Scheduler } from "./support";

/** Chunk reported per tick: small enough that progress is visible immediately. */
const MOCK_CHUNK_BYTES = 32 * 1024;
const MOCK_TICK_MS = 40;
/** Fixture size for a picked file. The mock never reads a real file. */
const MOCK_FILE_SIZE = 1024 * 1024;

type ActiveUpload = {
  info: UploadInfo;
  channel: ChannelController<UploadEvent>;
  /** Captured at start: the session may be gone by the time the row is written. */
  hostId: string;
  transferred: number;
  seq: number;
  cancelTick: (() => void) | null;
  cancelled: boolean;
  finished: boolean;
};

export function createTransfers(options: {
  sessions: MockSessions;
  audit: MockAudit;
  scheduler: Scheduler;
  channel: (handle: RuntimeChannel<UploadEvent>) => ChannelController<UploadEvent>;
}) {
  /** One issued token per "pick". The mock has no filesystem, so it is fake. */
  const tokens = new Map<string, LocalFileSelection>();
  const active = new Map<string, ActiveUpload>();

  /**
   * Validates the same rules the Rust side enforces. Kept in sync with
   * `types/transfer.rs::validate_remote_path` so the mock cannot accept a path
   * the real backend would reject.
   */
  function validateRemotePath(path: unknown): string {
    if (typeof path !== "string" || path.length === 0) {
      throw commandError("invalidArgument", false, { field: "remotePath" });
    }
    if (path.length > 4096) throw commandError("invalidArgument", false, { field: "remotePath" });
    if (/[\0\r\n]/.test(path)) throw commandError("invalidArgument", false, { field: "remotePath" });
    if (path.endsWith("/") || path.endsWith("/.") || path.endsWith("/..")) {
      throw commandError("invalidArgument", false, { field: "remotePath" });
    }
    if (path === "~" || (path.startsWith("~") && !path.startsWith("~/"))) {
      throw commandError("invalidArgument", false, { field: "remotePath" });
    }
    if (!path.startsWith("/") && !path.startsWith("~/")) {
      throw commandError("invalidArgument", false, { field: "remotePath" });
    }
    return path;
  }

  function emit(upload: ActiveUpload, event: UploadEvent) {
    if (upload.finished) return;
    upload.seq += 1;
    if (event.type === "finished") upload.finished = true;
    upload.channel.send({ ...event, seq: upload.seq } as UploadEvent);
  }

  function finish(
    upload: ActiveUpload,
    outcome: "completed" | "cancelled" | "failed",
    error: CommandError | null,
  ) {
    if (upload.finished) return;
    upload.cancelTick?.();
    upload.cancelTick = null;
    active.delete(upload.info.transferId);
    emit(upload, {
      type: "finished",
      transferId: upload.info.transferId,
      seq: 0,
      at: timestamp(),
      outcome,
      transferredBytes: upload.transferred,
      error,
    });
    // Closing audit row, mirroring the real backend: `transferred` on success,
    // `cancelled` / `failed` otherwise. An upload never has an approval row.
    options.audit.append({
      kind: "fileTransfer",
      actor: "human",
      outcome: outcome === "completed" ? "transferred" : outcome,
      sessionId: upload.info.sessionId,
      hostId: upload.hostId,
      command: `${upload.info.fileName} -> ${upload.info.remotePath}`,
      capabilities: ["writeFile"],
    });
    upload.channel.handle.dispose();
  }

  function tick(upload: ActiveUpload) {
    if (upload.finished || active.get(upload.info.transferId) !== upload) return;
    if (upload.cancelled) {
      finish(upload, "cancelled", commandError("cancelled", true));
      return;
    }
    upload.transferred = Math.min(upload.info.sizeBytes, upload.transferred + MOCK_CHUNK_BYTES);
    emit(upload, {
      type: "progress",
      transferId: upload.info.transferId,
      seq: 0,
      at: timestamp(),
      transferredBytes: upload.transferred,
    });
    if (upload.transferred >= upload.info.sizeBytes) {
      finish(upload, "completed", null);
      return;
    }
    upload.cancelTick = options.scheduler.schedule(MOCK_TICK_MS, () => tick(upload));
  }

  return {
    dispose() {
      for (const upload of [...active.values()]) {
        upload.cancelTick?.();
        upload.channel.handle.dispose();
      }
      active.clear();
      tokens.clear();
    },
    cancelSession(sessionId: string) {
      for (const upload of [...active.values()]) {
        if (upload.info.sessionId !== sessionId) continue;
        upload.cancelled = true;
      }
    },
    commands: {
      transferPickLocalFile: async (): Promise<LocalFileSelection | null> => {
        // The mock has no filesystem: it hands back a fixed fake selection and
        // never touches a real path. `null` would mean "user cancelled".
        const selection: LocalFileSelection = {
          localToken: id(),
          fileName: "mock-upload.bin",
          sizeBytes: MOCK_FILE_SIZE,
        };
        tokens.set(selection.localToken, selection);
        return clone(selection);
      },
      uploadStart: async (
        sessionId: string,
        localToken: string,
        remotePath: string,
        overwrite: boolean,
        progress: RuntimeChannel<UploadEvent>,
      ): Promise<UploadInfo> => {
        const session = options.sessions.requireConnected(sessionId);
        validateRemotePath(remotePath);
        if (typeof overwrite !== "boolean") throw commandError("invalidArgument", false, { field: "overwrite" });
        // Same order as the backend: claim the session slot *before* consuming
        // the one-shot token, so a `transferBusy` refusal does not burn the
        // user's selection and force them to reopen the picker.
        if ([...active.values()].some((upload) => upload.info.sessionId === sessionId)) {
          throw commandError("transferBusy", true, { sessionId });
        }

        const selection = tokens.get(localToken);
        if (!selection) throw commandError("invalidArgument", false, { field: "localToken" });
        // Single use, exactly like the backend.
        tokens.delete(localToken);
        if (progress.closed) throw commandError("unavailable", true);

        const channel = options.channel(progress);
        const info: UploadInfo = {
          transferId: id(),
          sessionId,
          remotePath,
          fileName: selection.fileName,
          sizeBytes: selection.sizeBytes,
          startedAt: timestamp(),
        };
        const upload: ActiveUpload = {
          info,
          channel,
          hostId: session.hostId,
          transferred: 0,
          seq: 0,
          cancelTick: null,
          cancelled: false,
          finished: false,
        };
        active.set(info.transferId, upload);
        options.audit.append({
          kind: "fileTransfer",
          actor: "human",
          outcome: "started",
          sessionId,
          hostId: session.hostId,
          command: `mock-upload.bin -> ${remotePath}`,
          capabilities: ["writeFile"],
        });

        emit(upload, {
          type: "started",
          transferId: info.transferId,
          seq: 0,
          at: timestamp(),
          remotePath,
          sizeBytes: info.sizeBytes,
        });
        upload.cancelTick = options.scheduler.schedule(MOCK_TICK_MS, () => tick(upload));
        return clone(info);
      },
      uploadCancel: async (transferId: string) => {
        const upload = active.get(transferId);
        // Cancelling an unknown or finished transfer is a no-op (§6.7).
        if (upload) upload.cancelled = true;
        return null;
      },
    },
  };
}

export type MockTransfers = ReturnType<typeof createTransfers>;
