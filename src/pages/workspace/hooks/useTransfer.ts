import { useCallback, useEffect, useRef, useState } from "react";
import type { RefObject } from "react";

import type { LocalFileSelection, UploadEvent, UploadInfo, UploadOutcome } from "../../../bindings";
import { toErrorView, type ErrorView } from "../../../lib/errors";
import type { BackendClient, RuntimeChannel } from "../../../lib/runtime/types";

export type TransferPhase =
  | "idle"
  | "picking"
  | "ready"
  | "uploading"
  | "done";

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
 * Upload state machine for one session.
 *
 * Deliberately does not persist anything: a transfer is per-session and the
 * backend cancels it on disconnect, so carrying it across sessions would show a
 * transfer that no longer exists.
 *
 * Security posture:
 * - the local file path never exists here: the picker returns an opaque token;
 * - the remote path is user input sent verbatim; the backend re-validates and
 *   the mock enforces the same rules;
 * - a cancelled or failed transfer leaves a partial remote file, and the UI says
 *   so instead of implying a clean rollback.
 */
export function useTransfer({ client, sessionId, resetToken, busy, onError, notify }: Options) {
  const [state, setState] = useState<TransferState>(initial);
  const channelRef = useRef<RuntimeChannel<UploadEvent> | null>(null);
  const transferRef = useRef<string | null>(null);
  const lastSeqRef = useRef(0);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const disposeChannel = useCallback(() => {
    channelRef.current?.dispose();
    channelRef.current = null;
    transferRef.current = null;
    lastSeqRef.current = 0;
  }, []);

  /**
   * A reset happens on disconnect, detach and reconnect. The backend has already
   * cancelled the transfer, so the panel drops its copy rather than showing a
   * progress bar that will never move again.
   */
  useEffect(() => {
    disposeChannel();
    setState(initial);
  }, [resetToken, disposeChannel]);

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

    lastSeqRef.current = 0;
    const channel = client.channels.upload(handleEvent);
    channelRef.current = channel;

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
      transferRef.current = info.transferId;
      setState((current) => ({ ...current, info }));
    } catch (error) {
      // Nothing was started, so the channel has no owner and must be dropped
      // here; leaving it alive would leak a backend listener.
      disposeChannel();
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
      if (event.seq <= lastSeqRef.current) return;
      lastSeqRef.current = event.seq;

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
      transferRef.current = null;
      channelRef.current = null;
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
  }, [client, disposeChannel, notify, onError, sessionId, state]);

  const cancel = useCallback(async () => {
    const transferId = transferRef.current ?? state.info?.transferId ?? null;
    if (!transferId) return;
    try {
      await client.commands.uploadCancel(transferId);
    } catch (error) {
      onError(toErrorView(error));
    }
  }, [client, onError, state.info]);

  const reset = useCallback(() => {
    disposeChannel();
    setState(initial);
  }, [disposeChannel]);

  const percent = state.info && state.info.sizeBytes > 0
    ? Math.min(100, Math.round((state.transferredBytes / state.info.sizeBytes) * 100))
    : 0;

  return {
    ...state,
    percent,
    canPick: !busy && Boolean(sessionId) && state.phase !== "uploading" && state.phase !== "picking",
    canStart:
      !busy &&
      Boolean(sessionId) &&
      state.selection !== null &&
      state.remotePath.trim().length > 0 &&
      state.phase !== "uploading",
    pick,
    setRemotePath,
    setOverwrite,
    start,
    cancel,
    reset,
  };
}
