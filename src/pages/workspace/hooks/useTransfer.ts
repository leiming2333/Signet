import { useCallback, useEffect, useRef, useState } from "react";
import type { RefObject } from "react";
import type {
  DownloadEvent,
  DownloadInfo,
  DownloadOutcome,
  LocalFileSelection,
  LocalSaveSelection,
  RemoteDirEntry,
  RemoteDirListing,
  UploadEvent,
  UploadInfo,
  UploadOutcome,
} from "../../../bindings";
import { toErrorView, type ErrorView } from "../../../lib/errors";
import type { BackendClient, RuntimeChannel } from "../../../lib/runtime/types";

export type TransferPhase =
  | "idle"
  | "picking"
  | "ready"
  | "uploading"
  | "done";

export type DownloadPhase = "idle" | "saving" | "downloading" | "done";

type TransferState = {
  phase: TransferPhase;
  /** The file the user picked; `null` until a pick succeeds. */
  selection: LocalFileSelection | null;
  info: UploadInfo | null;
  remotePath: string;
  overwrite: boolean;
  transferredBytes: number;
  outcome: UploadOutcome | null;
  error: ErrorView | null;

  /** Directory currently requested or shown, e.g. `~` or `/var/log`. */
  browsePath: string;
  listing: RemoteDirListing | null;
  browseLoading: boolean;
  browseError: ErrorView | null;

  downloadPhase: DownloadPhase;
  downloadSave: LocalSaveSelection | null;
  downloadInfo: DownloadInfo | null;
  downloadPath: string;
  downloadTotalBytes: number;
  downloadBytes: number;
  downloadOutcome: DownloadOutcome | null;
  downloadError: ErrorView | null;

  /**
   * Tree view state, keyed by absolute remote directory path.
   *
   * Each expanded directory owns its own children, loading flag and error, so a
   * permission failure on one branch cannot blank out the rest of the tree. The
   * root itself is stored under the key of the path the user opened.
   */
  treeRoot: string | null;
  treeChildren: Record<string, RemoteDirEntry[]>;
  treeLoading: Record<string, boolean>;
  treeErrors: Record<string, ErrorView | null>;
  treeExpanded: Record<string, boolean>;
};

const initial: TransferState = {
  phase: "idle",
  selection: null,
  info: null,
  remotePath: "",
  overwrite: false,
  transferredBytes: 0,
  outcome: null,
  error: null,

  browsePath: "~",
  listing: null,
  browseLoading: false,
  browseError: null,

  downloadPhase: "idle",
  downloadSave: null,
  downloadInfo: null,
  downloadPath: "",
  downloadTotalBytes: 0,
  downloadBytes: 0,
  downloadOutcome: null,
  downloadError: null,

  treeRoot: null,
  treeChildren: {},
  treeLoading: {},
  treeErrors: {},
  treeExpanded: {},
};

type Options = {
  client: BackendClient;
  /** `null` when no session is connected; the panel then shows an empty state. */
  sessionId: string | null;
  /** Increments on disconnect / reconnect so the panel cannot show stale state. */
  resetToken: number;
  /** True while the connection is being established or replaced. */
  busy: boolean;
  onError: (error: ErrorView) => void;
  /** A ref, so notices can be routed before `chat` finishes initialising. */
  notify: RefObject<(text: string, tone?: "info" | "error") => void>;
};

/**
 * File transfer state machine for one session: upload, remote browsing and
 * download.
 *
 * Deliberately does not persist anything: a transfer is per-session and the
 * backend cancels it on disconnect, so carrying it across sessions would show a
 * transfer that no longer exists. Upload and download share one backend slot,
 * so starting either disables the other until it finishes.
 *
 * Security posture:
 * - local paths never exist here: both pickers return opaque tokens;
 * - remote paths are user/listing input sent verbatim; the backend re-validates
 *   and the mock enforces the same rules;
 * - a cancelled or failed upload leaves a partial remote file, and the UI says
 *   so; a cancelled or failed download leaves the local target untouched.
 */
export function useTransfer({ client, sessionId, resetToken, busy, onError, notify }: Options) {
  const [state, setState] = useState<TransferState>(initial);
  const uploadChannelRef = useRef<RuntimeChannel<UploadEvent> | null>(null);
  const uploadTransferRef = useRef<string | null>(null);
  const uploadSeqRef = useRef(0);
  const downloadChannelRef = useRef<RuntimeChannel<DownloadEvent> | null>(null);
  const downloadTransferRef = useRef<string | null>(null);
  const downloadSeqRef = useRef(0);
  const mounted = useRef(true);
  /**
   * Latest committed state, readable synchronously inside event handlers.
   *
   * React may defer a `setState` updater, so assigning to an outer variable from
   * inside one and reading it on the next line is not reliable: the write can
   * land after the read. Tree expand/collapse decisions need the committed value
   * ("is this node already expanded/loaded?"), so they read this mirror instead.
   */
  const stateRef = useRef(state);
  stateRef.current = state;

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      // Closing the drawer (or leaving the workspace) used to leave the channel
      // objects alive: progress frames kept arriving for a component that was
      // gone, and the backend kept the session's single transfer slot.
      uploadChannelRef.current?.dispose();
      uploadChannelRef.current = null;
      downloadChannelRef.current?.dispose();
      downloadChannelRef.current = null;
    };
  }, []);

  const disposeUploadChannel = useCallback(() => {
    uploadChannelRef.current?.dispose();
    uploadChannelRef.current = null;
    uploadTransferRef.current = null;
    uploadSeqRef.current = 0;
  }, []);

  const disposeDownloadChannel = useCallback(() => {
    downloadChannelRef.current?.dispose();
    downloadChannelRef.current = null;
    downloadTransferRef.current = null;
    downloadSeqRef.current = 0;
  }, []);

  /**
   * A reset happens on disconnect, detach and reconnect. The backend has already
   * cancelled the transfer, so the panel drops its copy rather than showing a
   * progress bar that will never move again.
   */
  useEffect(() => {
    disposeUploadChannel();
    disposeDownloadChannel();
    setState(initial);
  }, [resetToken, disposeUploadChannel, disposeDownloadChannel]);

  const pick = useCallback(async () => {
    if (busy) return;
    setState((current) => ({
      ...current,
      phase: "picking",
      error: null,
      outcome: null,
      // A new pick supersedes the previous selection; its token is now dead
      // server-side, so keeping it would only confuse the next upload.
      selection: current.selection,
    }));
    try {
      const selection = await client.commands.transferPickLocalFile();
      if (!mounted.current) return;
      if (!selection) {
        // Cancel is not an error: return to whatever state we were in.
        setState((current) => ({
          ...current,
          phase: current.selection ? "ready" : "idle",
        }));
        return;
      }
      setState((current) => ({
        ...current,
        phase: "ready",
        selection,
        info: null,
        transferredBytes: 0,
        outcome: null,
        error: null,
        // Pre-fill the file name so the user only fills the directory part.
        remotePath: current.remotePath || `~/uploads/${selection.fileName}`,
      }));
    } catch (error) {
      if (!mounted.current) return;
      const view = toErrorView(error);
      // A failed picker leaves no usable selection, so the phase must fall back
      // to `idle` rather than claiming the panel is ready to upload.
      setState((current) => ({
        ...current,
        phase: current.selection ? "ready" : "idle",
        error: view,
      }));
      onError(view);
    }
  }, [busy, client, onError]);

  const setRemotePath = useCallback((remotePath: string) => {
    setState((current) => ({ ...current, remotePath, error: null }));
  }, []);

  const setOverwrite = useCallback((overwrite: boolean) => {
    setState((current) => ({ ...current, overwrite }));
  }, []);

  const start = useCallback(async () => {
    const { selection, remotePath, overwrite } = state;
    if (!sessionId || !selection || !remotePath.trim() || state.phase === "uploading") return;
    if (state.downloadPhase === "saving" || state.downloadPhase === "downloading") return;

    uploadSeqRef.current = 0;
    const channel = client.channels.upload(handleEvent);
    uploadChannelRef.current = channel;

    setState((current) => ({
      ...current,
      phase: "uploading",
      transferredBytes: 0,
      outcome: null,
      error: null,
    }));

    try {
      const info = await client.commands.uploadStart(
        sessionId,
        selection.localToken,
        remotePath.trim(),
        overwrite,
        channel,
      );
      if (!mounted.current) return;
      uploadTransferRef.current = info.transferId;
      setState((current) => ({ ...current, info }));
    } catch (error) {
      // Nothing was started, so the channel has no owner and must be dropped
      // here; leaving it alive would leak a backend listener.
      disposeUploadChannel();
      if (!mounted.current) return;
      const view = toErrorView(error);
      setState((current) => ({ ...current, phase: "ready", error: view, outcome: null }));
      onError(view);
    }

    /**
     * Ordering guard (§8.3): the backend numbers events per transfer and the UI
     * ignores anything it has already seen. `finished` is handled once even if a
     * duplicate frame arrives.
     */
    function handleEvent(event: UploadEvent) {
      if (!mounted.current) return;
      if (event.seq <= uploadSeqRef.current) return;
      uploadSeqRef.current = event.seq;

      if (event.type === "started") {
        return;
      }
      if (event.type === "progress") {
        setState((current) => ({
          ...current,
          transferredBytes: event.transferredBytes,
        }));
        return;
      }

      // Terminal event. The channel is single-use, so it is disposed here.
      const outcome = event.outcome;
      uploadTransferRef.current = null;
      uploadChannelRef.current = null;
      channel.dispose();
      setState((current) => ({
        ...current,
        phase: "done",
        transferredBytes: event.transferredBytes,
        outcome,
        error: event.error ? toErrorView(event.error) : null,
        // The token was consumed by `upload_start`; a retry must re-pick.
        selection: null,
      }));
      if (outcome === "completed") {
        notify.current("上传完成。");
      } else if (outcome === "cancelled") {
        notify.current("上传已取消，远端可能留下部分文件。", "error");
      } else {
        notify.current("上传失败，远端可能留下部分文件。", "error");
      }
    }
  }, [
    client,
    disposeUploadChannel,
    notify,
    onError,
    sessionId,
    state,
  ]);

  const cancel = useCallback(async () => {
    const transferId = uploadTransferRef.current ?? state.info?.transferId ?? null;
    if (!transferId) return;
    try {
      await client.commands.uploadCancel(transferId);
    } catch (error) {
      onError(toErrorView(error));
    }
  }, [client, onError, state.info]);

  // --- remote directory browsing -------------------------------------------

  const openDirectory = useCallback(
    async (path: string) => {
      if (!sessionId) return;
      const target = path.trim();
      if (!target) return;
      setState((current) => ({
        ...current,
        browsePath: target,
        browseLoading: true,
        browseError: null,
      }));
      try {
        const listing = await client.commands.remoteListDir(sessionId, target);
        if (!mounted.current) return;
        setState((current) => ({
          ...current,
          browsePath: listing.path,
          listing,
          browseLoading: false,
        }));
      } catch (error) {
        if (!mounted.current) return;
        // Browsing is a local pane: the error stays inline with a retry, it is
        // not a global alert and it never blocks the terminal.
        setState((current) => ({
          ...current,
          browseLoading: false,
          browseError: toErrorView(error),
          listing: null,
        }));
      }
    },
    [client, sessionId],
  );

  const setBrowsePath = useCallback((browsePath: string) => {
    setState((current) => ({ ...current, browsePath, browseError: null }));
  }, []);

  const refreshDirectory = useCallback(() => {
    void openDirectory(state.listing?.path ?? state.browsePath);
  }, [openDirectory, state.browsePath, state.listing?.path]);

  /**
   * Called when the drawer opens: load the default directory once, without
   * overriding an existing listing, an in-flight request or an error the user
   * needs to read. Browsing is outside the transfer slot, so this is safe even
   * while an upload or download runs.
   */
  const ensureBrowse = useCallback(() => {
    if (!sessionId) return;
    if (state.listing || state.browseLoading || state.browseError) return;
    void openDirectory(state.browsePath);
  }, [
    openDirectory,
    sessionId,
    state.browseError,
    state.browseLoading,
    state.browsePath,
    state.listing,
  ]);

  const goToParent = useCallback(() => {
    const parent = state.listing?.parentPath;
    if (parent) void openDirectory(parent);
  }, [openDirectory, state.listing?.parentPath]);

  const openEntry = useCallback(
    (entry: RemoteDirEntry) => {
      if (entry.kind === "directory") void openDirectory(entry.path);
    },
    [openDirectory],
  );

  // --- tree view ------------------------------------------------------------

  /**
   * Loads one directory's children into the tree.
   *
   * Reuses the same `remote_list_dir` call as the flat browser: the contract has
   * no separate tree command, and a tree is just lazy per-node expansion.
   *
   * Guards that matter:
   * - an already-loaded node is not re-fetched (expand/collapse stays instant);
   * - an in-flight node is not fetched twice by a double click;
   * - a failure is recorded on that node only, so the rest of the tree stays
   *   usable and the user can retry just that branch.
   */
  const loadTreeNode = useCallback(
    async (path: string) => {
      if (!sessionId) return;
      // Read the committed state: an already-loaded or in-flight node must not
      // be fetched again (expand/collapse has to stay instant).
      const current = stateRef.current;
      if (current.treeChildren[path] || current.treeLoading[path]) return;

      setState((previous) => ({
        ...previous,
        treeLoading: { ...previous.treeLoading, [path]: true },
        treeErrors: { ...previous.treeErrors, [path]: null },
      }));

      try {
        const listing = await client.commands.remoteListDir(sessionId, path);
        if (!mounted.current) return;
        setState((previous) => ({
          ...previous,
          treeChildren: { ...previous.treeChildren, [path]: listing.entries },
          treeLoading: { ...previous.treeLoading, [path]: false },
          treeErrors: { ...previous.treeErrors, [path]: null },
        }));
      } catch (error) {
        if (!mounted.current) return;
        setState((previous) => ({
          ...previous,
          treeLoading: { ...previous.treeLoading, [path]: false },
          treeErrors: { ...previous.treeErrors, [path]: toErrorView(error) },
        }));
      }
    },
    [client, sessionId],
  );

  /** Opens a tree at `path` from scratch (used when the tree tab is opened). */
  const openTree = useCallback(
    (path: string) => {
      if (!sessionId) return;
      const target = path.trim();
      if (!target) return;
      setState((current) => ({
        ...current,
        treeRoot: target,
        treeChildren: {},
        treeLoading: {},
        treeErrors: {},
        // The root starts expanded: an empty tree with a collapsed root looks
        // like "nothing loaded" even though the request succeeded.
        treeExpanded: { [target]: true },
      }));
      void loadTreeNode(target);
    },
    [loadTreeNode, sessionId],
  );

  /** Expands or collapses one node, loading children on first expand. */
  const toggleTreeNode = useCallback(
    (path: string) => {
      const expanding = !stateRef.current.treeExpanded[path];
      setState((previous) => ({
        ...previous,
        treeExpanded: { ...previous.treeExpanded, [path]: expanding },
      }));
      if (expanding) void loadTreeNode(path);
    },
    [loadTreeNode],
  );

  /**
   * Click handler for a tree caret.
   *
   * A double click is a real gesture, not an edge case: click one expands the
   * node and starts loading, click two would immediately collapse it, so the
   * directory looks empty and the whole interaction seems broken.
   *
   * The guard is "ignore the click while this node's children are still
   * loading". That is the precise condition a double click creates, and it needs
   * no timer: once the listing is on screen, a click is an intentional collapse
   * and is always honoured — including a fast one.
   */
  const toggleTreeNodeOnce = useCallback(
    (path: string) => {
      const current = stateRef.current;
      // Expanded but still loading: this is the second half of a double click.
      if (current.treeExpanded[path] && current.treeLoading[path]) return;
      toggleTreeNode(path);
    },
    [toggleTreeNode],
  );

  /** Re-reads one node, replacing its children (or retrying a failure). */
  const refreshTreeNode = useCallback(
    async (path: string) => {
      if (!sessionId) return;
      setState((current) => ({
        ...current,
        treeLoading: { ...current.treeLoading, [path]: true },
        treeErrors: { ...current.treeErrors, [path]: null },
      }));
      try {
        const listing = await client.commands.remoteListDir(sessionId, path);
        if (!mounted.current) return;
        setState((current) => ({
          ...current,
          treeChildren: { ...current.treeChildren, [path]: listing.entries },
          treeLoading: { ...current.treeLoading, [path]: false },
        }));
      } catch (error) {
        if (!mounted.current) return;
        setState((current) => ({
          ...current,
          treeLoading: { ...current.treeLoading, [path]: false },
          treeErrors: { ...current.treeErrors, [path]: toErrorView(error) },
        }));
      }
    },
    [client, sessionId],
  );

  // --- download -------------------------------------------------------------

  const startDownload = useCallback(
    async (remotePath: string, suggestedName: string) => {
      if (!sessionId) return;
      if (state.phase === "uploading" || state.phase === "picking") return;
      if (state.downloadPhase === "saving" || state.downloadPhase === "downloading") return;

      setState((current) => ({
        ...current,
        downloadPhase: "saving",
        downloadSave: null,
        downloadInfo: null,
        downloadPath: remotePath,
        downloadTotalBytes: 0,
        downloadBytes: 0,
        downloadOutcome: null,
        downloadError: null,
      }));

      let selection: LocalSaveSelection | null;
      try {
        selection = await client.commands.transferPickSavePath(suggestedName);
      } catch (error) {
        if (!mounted.current) return;
        const view = toErrorView(error);
        setState((current) => ({
          ...current,
          downloadPhase: "idle",
          downloadPath: "",
          downloadError: view,
        }));
        onError(view);
        return;
      }
      if (!mounted.current) return;
      if (!selection) {
        // Cancelling the save dialog is not an error.
        setState((current) => ({
          ...current,
          downloadPhase: "idle",
          downloadPath: "",
        }));
        return;
      }

      downloadSeqRef.current = 0;
      const channel = client.channels.download(handleEvent);
      downloadChannelRef.current = channel;
      setState((current) => ({
        ...current,
        downloadPhase: "downloading",
        downloadSave: selection,
      }));

      try {
        const info = await client.commands.downloadStart(
          sessionId,
          remotePath,
          selection.saveToken,
          channel,
        );
        if (!mounted.current) return;
        downloadTransferRef.current = info.transferId;
        setState((current) => ({
          ...current,
          downloadInfo: info,
          downloadPath: info.remotePath,
        }));
      } catch (error) {
        // The save token was not consumed or the transfer never started: drop
        // the ownerless channel and return to an actionable state.
        disposeDownloadChannel();
        if (!mounted.current) return;
        const view = toErrorView(error);
        setState((current) => ({
          ...current,
          downloadPhase: "idle",
          downloadSave: null,
          downloadError: view,
        }));
        onError(view);
      }

      function handleEvent(event: DownloadEvent) {
        if (!mounted.current) return;
        if (event.seq <= downloadSeqRef.current) return;
        downloadSeqRef.current = event.seq;

        if (event.type === "started") {
          setState((current) => ({
            ...current,
            downloadPath: event.remotePath,
            downloadTotalBytes: event.sizeBytes,
          }));
          return;
        }
        if (event.type === "progress") {
          setState((current) => ({
            ...current,
            downloadBytes: event.transferredBytes,
          }));
          return;
        }

        const outcome = event.outcome;
        downloadTransferRef.current = null;
        downloadChannelRef.current = null;
        channel.dispose();
        setState((current) => ({
          ...current,
          downloadPhase: "done",
          downloadBytes: event.transferredBytes,
          downloadOutcome: outcome,
          downloadError: event.error ? toErrorView(event.error) : null,
        }));
        if (outcome === "completed") {
          notify.current("下载完成。");
        } else if (outcome === "cancelled") {
          notify.current("下载已取消，目标文件未被修改。", "error");
        } else {
          notify.current("下载失败，目标文件未被修改。", "error");
        }
      }
    },
    [
      client,
      disposeDownloadChannel,
      notify,
      onError,
      sessionId,
      state.downloadPhase,
      state.phase,
    ],
  );

  const cancelDownload = useCallback(async () => {
    const transferId =
      downloadTransferRef.current ?? state.downloadInfo?.transferId ?? null;
    if (!transferId) return;
    try {
      await client.commands.downloadCancel(transferId);
    } catch (error) {
      onError(toErrorView(error));
    }
  }, [client, onError, state.downloadInfo]);

  const reset = useCallback(() => {
    disposeUploadChannel();
    disposeDownloadChannel();
    setState(initial);
  }, [disposeUploadChannel, disposeDownloadChannel]);

  const percent =
    state.info && state.info.sizeBytes > 0
      ? Math.min(100, Math.round((state.transferredBytes / state.info.sizeBytes) * 100))
      : 0;

  const downloadPercent =
    state.downloadTotalBytes > 0
      ? Math.min(
          100,
          Math.round((state.downloadBytes / state.downloadTotalBytes) * 100),
        )
      : state.downloadPhase === "done" && state.downloadOutcome === "completed"
        ? 100
        : 0;

  const uploading = state.phase === "uploading";
  const downloading =
    state.downloadPhase === "saving" || state.downloadPhase === "downloading";

  return {
    ...state,
    percent,
    downloadPercent,
    uploading,
    downloading,
    canPick: !busy && Boolean(sessionId) && !uploading && !downloading && state.phase !== "picking",
    canStart:
      !busy &&
      Boolean(sessionId) &&
      state.selection !== null &&
      state.remotePath.trim().length > 0 &&
      !uploading &&
      !downloading,
    canBrowse: !busy && Boolean(sessionId) && !state.browseLoading,
    canDownload:
      !busy &&
      Boolean(sessionId) &&
      !uploading &&
      !downloading &&
      state.phase !== "picking",
    pick,
    setRemotePath,
    setOverwrite,
    start,
    cancel,
    openDirectory,
    setBrowsePath,
    refreshDirectory,
    ensureBrowse,
    goToParent,
    openEntry,
    openTree,
    toggleTreeNode: toggleTreeNodeOnce,
    refreshTreeNode,
    startDownload,
    cancelDownload,
    reset,
  };
}
