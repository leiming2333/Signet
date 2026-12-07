import { useCallback, useEffect, useRef, useState, type RefObject } from "react";

import type {
  CredentialInput,
  HostKeyChallenge,
  HostSummary,
  SessionInfo,
} from "../../../bindings";
import { toErrorView, type ErrorView } from "../../../lib/errors";
import type { BackendClient } from "../../../lib/runtime/types";

export type Phase =
  | "connecting"
  | "challenging"
  | "needs-credential"
  | "connected"
  | "disconnected"
  | "failed";

type Options = {
  client: BackendClient;
  host: HostSummary;
  /**
   * Routes notices into the conversation pane. A mutable ref is used instead of
   * a callback so this hook never imports the conversation hook — the
   * conversation hook already depends on the session this hook owns.
   */
  notify: RefObject<(text: string, tone?: "info" | "error") => void>;
};

/**
 * Owns the connection state machine for one host: connect, credential retry,
 * host-key challenge, disconnect and reconnect.
 *
 * Nothing here executes commands or stores secrets. The credential is a
 * one-shot `CredentialInput` handed straight back to the backend; the prompt is
 * only a boolean, and the secret never enters this state.
 */
export function useConnectionFlow({ client, host, notify }: Options) {
  const [phase, setPhase] = useState<Phase>("connecting");
  const [error, setError] = useState<ErrorView | null>(null);
  const [statusLine, setStatusLine] = useState(`正在连接 ${host.label}…`);
  const [challenge, setChallenge] = useState<HostKeyChallenge | null>(null);
  const [credentialPrompt, setCredentialPrompt] = useState(false);
  const [session, setSession] = useState<SessionInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [terminalDead, setTerminalDead] = useState(false);

  /**
   * Bumped whenever the previous session may no longer be used: transport lost,
   * terminal detached, or a reconnect that produced a new `sessionId`. The
   * conversation pane watches it and drops its channel, run id, entries,
   * proposals and cached history. A counter rather than a callback keeps the
   * two hooks acyclic.
   */
  const [resetToken, setResetToken] = useState(0);

  /**
   * Current session id, readable from event handlers without making them depend
   * on `session` (a new closure per render would resubscribe on every change).
   */
  const sessionIdRef = useRef<string | null>(null);
  useEffect(() => {
    sessionIdRef.current = session?.sessionId ?? null;
  }, [session]);

  const abandonSession = useCallback(() => {
    setPhase("disconnected");
    setStatusLine("会话已断开。旧提议与旧终端 attachment 已失效，只能手动重连。");
    setResetToken((current) => current + 1);
  }, []);

  /** An intentional detach still ends the session's usefulness for AI runs. */
  const markDetached = useCallback(() => {
    setPhase("disconnected");
    setResetToken((current) => current + 1);
  }, []);

  // --- session status + terminal lifecycle ----------------------------------
  useEffect(() => {
    let active = true;
    const stops: Array<() => void> = [];

    // Each feed is subscribed independently: `session-status` is still
    // fail-closed (P2), and its rejection must not prevent the PTY lifecycle
    // subscription that P1d actually delivers.
    const subscribe = async <T,>(
      listen: (handler: (payload: T) => void) => Promise<() => void>,
      handler: (payload: T) => void,
    ) => {
      try {
        const stop = await listen(handler);
        if (!active) stop();
        else stops.push(stop);
      } catch (reason) {
        const view = toErrorView(reason);
        // A missing feed is not a connection failure; P2 adds the producers.
        if (active && view.code !== "unavailable") setError(view);
      }
    };

    void subscribe(client.events.sessionStatus.listen, (event) => {
      if (!active) return;
      // Events are broadcast per session. Without this check, any other
      // session's disconnect (another window, another host) tears down this
      // workspace: conversation, pending proposals and terminal state.
      if (event.sessionId !== sessionIdRef.current) return;
      if (event.state === "disconnected" || event.state === "failed") abandonSession();
    });

    void subscribe(client.events.terminalClosed.listen, (event) => {
      if (!active) return;
      // Same rule: a PTY on another session closing says nothing about this one.
      if (event.sessionId !== sessionIdRef.current) return;
      setTerminalDead(true);
      if (event.reason === "connectionLost") {
        // The transport is gone: no PTY, no approvals, no reuse of the session.
        abandonSession();
        return;
      }
      // `userDetach` is an intentional teardown; `replaced` means reconnect is
      // already opening a new session. Neither is an error worth a warning.
      if (event.reason !== "userDetach" && event.reason !== "replaced") {
        notify.current(`终端已关闭（${event.reason}）。不会自动重连。`, "error");
      }
    });

    return () => {
      active = false;
      for (const stop of stops) stop();
    };
  }, [client, abandonSession, notify]);

  // --- connect -------------------------------------------------------------
  const connect = useCallback(async () => {
    setError(null);
    setPhase("connecting");
    setStatusLine(`正在连接 ${host.label}…`);
    try {
      const result = await client.commands.sessionConnect(host.hostId);
      if (result.status === "hostKeyChallenge") {
        // Unknown host is never trusted silently.
        setChallenge(result.challenge);
        setPhase("challenging");
        setStatusLine("该主机尚未被信任。核对指纹后由你决定，不会自动保存。");
        return;
      }
      if (result.status === "rejected") {
        setPhase("failed");
        setStatusLine("已拒绝该主机的密钥。没有建立会话。");
        return;
      }
      setSession(result.session);
      setPhase("connected");
      setTerminalDead(false);
      setStatusLine(`已连接 ${result.session.host}:${result.session.port}。`);
    } catch (reason) {
      const view = toErrorView(reason);
      // A missing or unreadable credential is not a dead end: it is the next
      // required step. `credentialStoreUnavailable` means a saved keychain entry
      // could not be read, so offer the same prompt and let the user choose
      // memory-only instead. `authFailed` reopens the prompt so a wrong saved
      // password can be overwritten instead of being retried forever.
      if (
        view.code === "credentialRequired" ||
        view.code === "credentialStoreUnavailable" ||
        view.code === "authFailed"
      ) {
        setCredentialPrompt(true);
        setPhase("needs-credential");
        setStatusLine(
          view.code === "credentialRequired"
            ? "该主机需要连接凭据，请先输入。"
            : view.code === "credentialStoreUnavailable"
              ? "系统钥匙串不可用，无法读取已保存的凭据。请重新输入；可选择仅本次。"
              : "认证失败。请检查密码或私钥口令后重新输入。",
        );
        setError(view.code === "credentialRequired" ? null : view);
        return;
      }
      setError(view);
      setPhase("failed");
      setStatusLine("连接失败。没有建立会话。");
    }
  }, [client, host]);

  // Auto-connect on mount and whenever the target host changes.
  useEffect(() => {
    void connect();
  }, [connect]);

  const submitCredential = useCallback(
    async (credential: CredentialInput, persist: boolean) => {
      setBusy(true);
      setError(null);
      try {
        const status = await client.commands.hostsCredentialsSet(host.hostId, credential, persist);
        if (!status.configured) {
          setError({
            title: "凭据未被接受",
            recovery: "后端没有保存该凭据，请重试。",
            code: "credentialInvalid",
            retryable: false,
            field: null,
            retryAfterMs: null,
          });
          return false;
        }
        // Retry the connection now that a credential exists. The dialog stays
        // mounted (busy) until the attempt resolves, so a rejected secret can be
        // re-entered without unmount/remount and a lost error message.
        setPhase("connecting");
        setStatusLine(`正在连接 ${host.label}…`);
        try {
          const result = await client.commands.sessionConnect(host.hostId);
          if (result.status === "hostKeyChallenge") {
            setCredentialPrompt(false);
            setChallenge(result.challenge);
            setPhase("challenging");
            setStatusLine("该主机尚未被信任。核对指纹后由你决定，不会自动保存。");
            return true;
          }
          if (result.status === "connected") {
            setCredentialPrompt(false);
            setSession(result.session);
            setPhase("connected");
            setTerminalDead(false);
            setStatusLine(`已连接 ${result.session.host}:${result.session.port}。`);
            return true;
          }
          setCredentialPrompt(false);
          setPhase("failed");
          setStatusLine("已拒绝该主机的密钥。没有建立会话。");
          return true;
        } catch (reason) {
          const view = toErrorView(reason);
          setError(view);
          // A rejected credential must not leave the user stuck with the same
          // secret: keep the prompt open so the next attempt overwrites it.
          if (view.code === "authFailed" || view.code === "credentialStoreUnavailable") {
            setCredentialPrompt(true);
            setPhase("needs-credential");
            setStatusLine(
              view.code === "authFailed"
                ? "认证失败。请检查密码或私钥口令后重试。"
                : "系统钥匙串不可用。请重新输入凭据，或取消勾选「保存到系统钥匙串」。",
            );
            return false;
          }
          setCredentialPrompt(false);
          setPhase("failed");
          setStatusLine("认证失败或连接中断。没有建立会话。");
          return true;
        }
      } catch (reason) {
        setError(toErrorView(reason));
        return false;
      } finally {
        setBusy(false);
      }
    },
    [client, host],
  );

  const resolveChallenge = useCallback(
    async (decision: "trustAndSave" | "reject") => {
      if (busy || !challenge) return;
      if (!challenge.allowedDecisions.includes(decision)) return;
      setBusy(true);
      setError(null);
      try {
        const result = await client.commands.sessionResolveHostKey(challenge.challengeId, decision);
        setChallenge(null);
        if (result.status === "connected") {
          setSession(result.session);
          setPhase("connected");
          setTerminalDead(false);
          setStatusLine("已信任该指纹并建立会话（mock）。");
          return;
        }
        setPhase("failed");
        setStatusLine("已取消。没有保存主机指纹，也没有建立会话。");
      } catch (reason) {
        const view = toErrorView(reason);
        setError(view);
        setChallenge(null);
        if (view.code === "authFailed") {
          // Trust is only recorded after a successful login, so the next
          // attempt will ask for the fingerprint again.
          setCredentialPrompt(true);
          setPhase("needs-credential");
          setStatusLine("认证失败。主机尚未被信任；输入新凭据后需要再次确认指纹。");
          return;
        }
        setPhase("failed");
        setStatusLine("挑战处理失败，未建立会话。");
      } finally {
        setBusy(false);
      }
    },
    [client, busy, challenge],
  );

  const cancelCredential = useCallback(() => {
    setCredentialPrompt(false);
    setPhase("failed");
    setStatusLine("已取消输入凭据，没有建立会话。");
  }, []);

  /**
   * Closes the session on the backend and drops it locally. The caller decides
   * whether to leave the workspace; see `WorkspacePanel`.
   */
  const disconnect = useCallback(async () => {
    if (!session) return;
    await client.commands.sessionClose(session.sessionId).catch(() => {});
    setSession(null);
    setResetToken((current) => current + 1);
  }, [client, session]);

  const reconnect = useCallback(async () => {
    if (!session) return;
    setBusy(true);
    setError(null);
    setStatusLine("正在重连…");
    try {
      const fresh = await client.commands.sessionReconnect(session.sessionId);
      setSession(fresh);
      setTerminalDead(false);
      setPhase("connected");
      // The old session, its pending proposals and its scope grants are void.
      setResetToken((current) => current + 1);
      setStatusLine("已创建新会话。旧会话、旧提议和旧授权范围全部作废。");
    } catch (reason) {
      setError(toErrorView(reason));
      setPhase("disconnected");
      setStatusLine("重连失败。旧会话不会恢复；请重新连接主机。");
    } finally {
      setBusy(false);
    }
  }, [client, session]);

  return {
    phase,
    error,
    statusLine,
    challenge,
    credentialPrompt,
    session,
    busy,
    terminalDead,
    resetToken,
    connect,
    submitCredential,
    resolveChallenge,
    cancelCredential,
    disconnect,
    reconnect,
    markDetached,
    setPhase,
    setError,
  };
}
