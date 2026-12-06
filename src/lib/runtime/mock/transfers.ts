import type {
  CommandError,
  DownloadEvent,
  DownloadInfo,
  LocalFileSelection,
  LocalSaveSelection,
  RemoteDirEntry,
  RemoteDirListing,
  UploadEvent,
  UploadInfo,
} from "../../../bindings";
import { commandError } from "../../errors";
import type { ChannelController } from "../channels";
import type { RuntimeChannel } from "../types";
import type { MockAudit } from "./audit";
import type { MockSessions } from "./sessions";
import { clone, id, timestamp, type Scheduler } from "./support";

/** Chunk reported per tick: small enough that progress is visible immediately. */
const MOCK_CHUNK_BYTES = 32 * 1024;
const MOCK_TICK_MS = 40;
/** Fixture size for a picked upload. The mock never reads a real file. */
const MOCK_FILE_SIZE = 1024 * 1024;
const MOCK_HOME = "/home/demo";
const FIXTURE_MTIME = "2026-12-01T09:30:00.000Z";

type MockEntry = {
  name: string;
  kind: "file" | "directory";
  sizeBytes?: number;
};

/**
 * In-memory directory tree. The mock never touches a filesystem; this is the
 * smallest fixture that exercises navigation, parent links and downloads.
 */
const TREE: Record<string, MockEntry[]> = {
  "/": [
    { name: "etc", kind: "directory" },
    { name: "home", kind: "directory" },
  ],
  "/etc": [{ name: "hosts", kind: "file", sizeBytes: 220 }],
  "/home": [{ name: "demo", kind: "directory" }],
  [MOCK_HOME]: [
    { name: "documents", kind: "directory" },
    { name: "logs", kind: "directory" },
    { name: "backup.tar", kind: "file", sizeBytes: 1024 * 1024 },
    { name: "deploy.sh", kind: "file", sizeBytes: 4096 },
    { name: "notes.txt", kind: "file", sizeBytes: 1200 },
  ],
  [`${MOCK_HOME}/documents`]: [
    { name: "readme.md", kind: "file", sizeBytes: 2400 },
  ],
  [`${MOCK_HOME}/logs`]: [
    { name: "app.log", kind: "file", sizeBytes: 256 * 1024 },
    { name: "error.log", kind: "file", sizeBytes: 512 },
  ],
};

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

type ActiveDownload = {
  info: DownloadInfo;
  channel: ChannelController<DownloadEvent>;
  hostId: string;
  sizeBytes: number;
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
  uploadChannel: (handle: RuntimeChannel<UploadEvent>) => ChannelController<UploadEvent>;
  downloadChannel: (handle: RuntimeChannel<DownloadEvent>) => ChannelController<DownloadEvent>;
}) {
  /** One issued token per "pick". The mock has no filesystem, so it is fake. */
  const uploadTokens = new Map<string, LocalFileSelection>();
  const saveTokens = new Map<string, string>();
  const activeUploads = new Map<string, ActiveUpload>();
  const activeDownloads = new Map<string, ActiveDownload>();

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

  /** Mirrors `validate_remote_dir_path`: root, trailing slash and `~` are legal. */
  function validateRemoteDirectory(path: unknown): string {
    if (typeof path !== "string" || path.length === 0) {
      throw commandError("invalidArgument", false, { field: "path" });
    }
    if (path.length > 4096) throw commandError("invalidArgument", false, { field: "path" });
    if (/[\0\r\n]/.test(path)) throw commandError("invalidArgument", false, { field: "path" });
    if (path !== "~") {
      if (path.startsWith("~") && !path.startsWith("~/")) {
        throw commandError("invalidArgument", false, { field: "path" });
      }
      if (!path.startsWith("/") && !path.startsWith("~/")) {
        throw commandError("invalidArgument", false, { field: "path" });
      }
    }
    return path;
  }

  function resolveDirectory(path: string): string {
    let resolved = path;
    if (path === "~") resolved = MOCK_HOME;
    else if (path.startsWith("~/")) resolved = `${MOCK_HOME}/${path.slice(2)}`;
    resolved = resolved.replace(/\/+$/, "") || "/";
    if (!TREE[resolved]) {
      throw commandError("remotePathDenied", false, { field: "path" });
    }
    return resolved;
  }

  function parentOf(path: string): string | null {
    if (path === "/") return null;
    const index = path.lastIndexOf("/");
    return index === 0 ? "/" : path.slice(0, index);
  }

  function joinChild(directory: string, name: string): string {
    return directory === "/" ? `/${name}` : `${directory}/${name}`;
  }

  function resolveRemoteFile(path: string): { path: string; sizeBytes: number } {
    const resolved = path.startsWith("~/") ? `${MOCK_HOME}/${path.slice(2)}` : path;
    const index = resolved.lastIndexOf("/");
    const directory = index === 0 ? "/" : resolved.slice(0, index);
    const name = resolved.slice(index + 1);
    const entry = TREE[directory]?.find((item) => item.name === name);
    if (!entry || entry.kind !== "file") {
      throw commandError("remotePathDenied", false, { field: "remotePath" });
    }
    return { path: resolved, sizeBytes: entry.sizeBytes ?? 0 };
  }

  function sessionBusy(sessionId: string): boolean {
    return (
      [...activeUploads.values()].some((upload) => upload.info.sessionId === sessionId) ||
      [...activeDownloads.values()].some((download) => download.info.sessionId === sessionId)
    );
  }

  function emitUpload(upload: ActiveUpload, event: UploadEvent) {
    if (upload.finished) return;
    upload.seq += 1;
    if (event.type === "finished") upload.finished = true;
    upload.channel.send({ ...event, seq: upload.seq } as UploadEvent);
  }

  function finishUpload(
    upload: ActiveUpload,
    outcome: "completed" | "cancelled" | "failed",
    error: CommandError | null,
  ) {
    if (upload.finished) return;
    upload.cancelTick?.();
    upload.cancelTick = null;
    activeUploads.delete(upload.info.transferId);
    emitUpload(upload, {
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

  function tickUpload(upload: ActiveUpload) {
    if (upload.finished || activeUploads.get(upload.info.transferId) !== upload) return;
    if (upload.cancelled) {
      finishUpload(upload, "cancelled", commandError("cancelled", true));
      return;
    }
    upload.transferred = Math.min(upload.info.sizeBytes, upload.transferred + MOCK_CHUNK_BYTES);
    emitUpload(upload, {
      type: "progress",
      transferId: upload.info.transferId,
      seq: 0,
      at: timestamp(),
      transferredBytes: upload.transferred,
    });
    if (upload.transferred >= upload.info.sizeBytes) {
      finishUpload(upload, "completed", null);
      return;
    }
    upload.cancelTick = options.scheduler.schedule(MOCK_TICK_MS, () => tickUpload(upload));
  }

  function emitDownload(download: ActiveDownload, event: DownloadEvent) {
    if (download.finished) return;
    download.seq += 1;
    if (event.type === "finished") download.finished = true;
    download.channel.send({ ...event, seq: download.seq } as DownloadEvent);
  }

  function finishDownload(
    download: ActiveDownload,
    outcome: "completed" | "cancelled" | "failed",
    error: CommandError | null,
  ) {
    if (download.finished) return;
    download.cancelTick?.();
    download.cancelTick = null;
    activeDownloads.delete(download.info.transferId);
    emitDownload(download, {
      type: "finished",
      transferId: download.info.transferId,
      seq: 0,
      at: timestamp(),
      outcome,
      transferredBytes: download.transferred,
      error,
    });
    // Same `fileTransfer` shelf as uploads, with the direction reversed and a
    // read capability. Directory browsing itself writes no audit row.
    options.audit.append({
      kind: "fileTransfer",
      actor: "human",
      outcome: outcome === "completed" ? "transferred" : outcome,
      sessionId: download.info.sessionId,
      hostId: download.hostId,
      command: `${download.info.remotePath} -> ${download.info.fileName}`,
      capabilities: ["readFile"],
    });
    download.channel.handle.dispose();
  }

  function tickDownload(download: ActiveDownload) {
    if (download.finished || activeDownloads.get(download.info.transferId) !== download) return;
    if (download.cancelled) {
      finishDownload(download, "cancelled", commandError("cancelled", true));
      return;
    }
    download.transferred = Math.min(
      download.sizeBytes,
      download.transferred + MOCK_CHUNK_BYTES,
    );
    emitDownload(download, {
      type: "progress",
      transferId: download.info.transferId,
      seq: 0,
      at: timestamp(),
      transferredBytes: download.transferred,
    });
    if (download.transferred >= download.sizeBytes) {
      finishDownload(download, "completed", null);
      return;
    }
    download.cancelTick = options.scheduler.schedule(MOCK_TICK_MS, () => tickDownload(download));
  }

  return {
    dispose() {
      for (const upload of [...activeUploads.values()]) {
        upload.cancelTick?.();
        upload.channel.handle.dispose();
      }
      for (const download of [...activeDownloads.values()]) {
        download.cancelTick?.();
        download.channel.handle.dispose();
      }
      activeUploads.clear();
      activeDownloads.clear();
      uploadTokens.clear();
      saveTokens.clear();
    },
    cancelSession(sessionId: string) {
      for (const upload of [...activeUploads.values()]) {
        if (upload.info.sessionId !== sessionId) continue;
        upload.cancelled = true;
      }
      for (const download of [...activeDownloads.values()]) {
        if (download.info.sessionId !== sessionId) continue;
        download.cancelled = true;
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
        uploadTokens.set(selection.localToken, selection);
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
        if (sessionBusy(sessionId)) {
          throw commandError("transferBusy", true, { sessionId });
        }

        const selection = uploadTokens.get(localToken);
        if (!selection) throw commandError("invalidArgument", false, { field: "localToken" });
        // Single use, exactly like the backend.
        uploadTokens.delete(localToken);
        if (progress.closed) throw commandError("unavailable", true);

        const channel = options.uploadChannel(progress);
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
        activeUploads.set(info.transferId, upload);
        options.audit.append({
          kind: "fileTransfer",
          actor: "human",
          outcome: "started",
          sessionId,
          hostId: session.hostId,
          command: `${selection.fileName} -> ${remotePath}`,
          capabilities: ["writeFile"],
        });

        emitUpload(upload, {
          type: "started",
          transferId: info.transferId,
          seq: 0,
          at: timestamp(),
          remotePath,
          sizeBytes: info.sizeBytes,
        });
        upload.cancelTick = options.scheduler.schedule(MOCK_TICK_MS, () => tickUpload(upload));
        return clone(info);
      },
      uploadCancel: async (transferId: string) => {
        const upload = activeUploads.get(transferId);
        // Cancelling an unknown or finished transfer is a no-op (§6.7).
        if (upload) upload.cancelled = true;
        return null;
      },

      remoteListDir: async (sessionId: string, path: string): Promise<RemoteDirListing> => {
        options.sessions.requireConnected(sessionId);
        validateRemoteDirectory(path);
        const directory = resolveDirectory(path);
        const entries: RemoteDirEntry[] = (TREE[directory] ?? []).map((entry) => ({
          name: entry.name,
          path: joinChild(directory, entry.name),
          kind: entry.kind,
          sizeBytes: entry.kind === "file" ? (entry.sizeBytes ?? 0) : null,
          modifiedAt: FIXTURE_MTIME,
        }));
        entries.sort((left, right) => {
          const leftDir = left.kind === "directory";
          const rightDir = right.kind === "directory";
          return (
            Number(rightDir) - Number(leftDir) ||
            left.name.toLowerCase().localeCompare(right.name.toLowerCase()) ||
            left.name.localeCompare(right.name)
          );
        });
        return {
          sessionId,
          path: directory,
          parentPath: parentOf(directory),
          entries,
          truncated: false,
        };
      },
      transferPickSavePath: async (
        suggestedName: string | null,
      ): Promise<LocalSaveSelection | null> => {
        if (suggestedName !== null) {
          if (typeof suggestedName !== "string") {
            throw commandError("invalidArgument", false, { field: "suggestedName" });
          }
          if (
            suggestedName.length > 255 ||
            /[/\\\0\r\n]/.test(suggestedName) ||
            suggestedName === "." ||
            suggestedName === ".."
          ) {
            throw commandError("invalidArgument", false, { field: "suggestedName" });
          }
        }
        // No native dialog in the mock: a fixed fake selection stands in for it.
        const selection: LocalSaveSelection = {
          saveToken: id(),
          fileName: suggestedName?.trim() || "mock-download.bin",
        };
        saveTokens.set(selection.saveToken, selection.fileName);
        return clone(selection);
      },
      downloadStart: async (
        sessionId: string,
        remotePath: string,
        saveToken: string,
        progress: RuntimeChannel<DownloadEvent>,
      ): Promise<DownloadInfo> => {
        const session = options.sessions.requireConnected(sessionId);
        validateRemotePath(remotePath);
        if (sessionBusy(sessionId)) {
          throw commandError("transferBusy", true, { sessionId });
        }
        const file = resolveRemoteFile(remotePath);
        const fileName = saveTokens.get(saveToken);
        if (!fileName) throw commandError("invalidArgument", false, { field: "saveToken" });
        saveTokens.delete(saveToken);
        if (progress.closed) throw commandError("unavailable", true);

        const channel = options.downloadChannel(progress);
        const info: DownloadInfo = {
          transferId: id(),
          sessionId,
          remotePath,
          fileName,
          startedAt: timestamp(),
        };
        const download: ActiveDownload = {
          info,
          channel,
          hostId: session.hostId,
          sizeBytes: file.sizeBytes,
          transferred: 0,
          seq: 0,
          cancelTick: null,
          cancelled: false,
          finished: false,
        };
        activeDownloads.set(info.transferId, download);
        options.audit.append({
          kind: "fileTransfer",
          actor: "human",
          outcome: "started",
          sessionId,
          hostId: session.hostId,
          command: `${remotePath} -> ${fileName}`,
          capabilities: ["readFile"],
        });

        emitDownload(download, {
          type: "started",
          transferId: info.transferId,
          seq: 0,
          at: timestamp(),
          remotePath,
          sizeBytes: file.sizeBytes,
        });
        download.cancelTick = options.scheduler.schedule(MOCK_TICK_MS, () =>
          tickDownload(download),
        );
        return clone(info);
      },
      downloadCancel: async (transferId: string) => {
        const download = activeDownloads.get(transferId);
        if (download) download.cancelled = true;
        return null;
      },
    },
  };
}

export type MockTransfers = ReturnType<typeof createTransfers>;
