import { useCallback, useEffect, useRef, useState } from "react";

import type {
  AiEvent,
  AuditEntry,
  CommandProposal,
  CredentialInput,
  HostKeyChallenge,
  HostSummary,
  SessionInfo,
} from "../../bindings";
import { toErrorView, type ErrorView } from "../../lib/errors";
import { isCommandDelivered } from "../../lib/runtime/real";
import type { BackendClient } from "../../lib/runtime/types";
import type { RuntimeChannel } from "../../lib/runtime/types";
import ChatPanel, { type ChatEntry } from "../../components/workspace/ChatPanel";
import TerminalView from "../../components/workspace/TerminalView";
import ApprovalPanel from "../runtime/ApprovalPanel";
import MockConfirmationHost from "../runtime/MockConfirmationHost";
import CredentialDialog from "../../components/hosts/CredentialDialog";
import type { MockConfirmation } from "../../lib/runtime/mock/confirmation";

type Phase =
  | "connecting"
  | "challenging"
  | "needs-credential"
  | "connected"
  | "disconnected"
  | "failed";

let entrySeq = 0;
const nextId = () => `e${++entrySeq}`;

type Props = {
  /** Shared backend client. This component never creates or disposes a runtime. */
  client: BackendClient;
  host: HostSummary;
  /** Present only in dev/mock; production has no simulated confirmation. */
  confirmation?: MockConfirmation | null;
  onExit: () => void;
};

/**
 * Connected workspace for one host: terminal + AI conversation + approvals.
 *
 * The runtime client is injected rather than created here, so the main app keeps
 * a single backend instance and this panel can also be used by the standalone
 * `/workspace.html` entry.
 *
 * Security posture:
 * - the terminal path is human input only; AI output never reaches PTY write
 * - approvals render through `ApprovalPanel`, which only shows backend decisions
 * - no secret is collected on this panel
 */
export default function WorkspacePanel({ client, host, confirmation, onExit }: Props) {
  const [phase, setPhase] = useState<Phase>("connecting");
  const [error, setError] = useState<ErrorView | null>(null);
  const [statusLine, setStatusLine] = useState(`正在连接 ${host.label}…`);

  const [challenge, setChallenge] = useState<HostKeyChallenge | null>(null);
  const [credentialPrompt, setCredentialPrompt] = useState(false);
  const [session, setSession] = useState<SessionInfo | null>(null);
  const [entries, setEntries] = useState<ChatEntry[]>([]);
  const [proposals, setProposals] = useState<CommandProposal[]>([]);
  const [audit, setAudit] = useState<AuditEntry[]>([]);
  const [composer, setComposer] = useState("");
  const [busy, setBusy] = useState(false);
  /** True while an AI run is streaming; separate from connect/credential work. */
  const [streaming, setStreaming] = useState(false);

  const channelRef = useRef<RuntimeChannel<AiEvent> | null>(null);
  const runIdRef = useRef<string | null>(null);
  /** The conversation is fetched once per session; a run updates it live. */
  const historyLoadedRef = useRef<string | null>(null);
  /** True once the PTY closed: input stays disabled instead of erroring. */
  const [terminalDead, setTerminalDead] = useState(false);

  const pushNotice = useCallback((text: string, tone: "info" | "error" = "info") => {
    setEntries((current) => [...current, { kind: "notice", id: nextId(), tone, text }]);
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
      if (event.state === "disconnected" || event.state === "failed") {
        setPhase("disconnected");
        setStatusLine("会话已断开。旧提议与旧终端 attachment 已失效，只能手动重连。");
        setProposals([]);
        setStreaming(false);
        runIdRef.current = null;
        channelRef.current?.dispose();
        channelRef.current = null;
      }
    });

    void subscribe(client.events.terminalClosed.listen, (event) => {
      if (!active) return;
      setTerminalDead(true);
      if (event.reason === "connectionLost") {
        // The transport is gone: no PTY, no approvals, no reuse of the session.
        setPhase("disconnected");
        setStatusLine("会话已断开。旧提议与旧终端 attachment 已失效，只能手动重连。");
        setProposals([]);
        setStreaming(false);
        runIdRef.current = null;
        channelRef.current?.dispose();
        channelRef.current = null;
        return;
      }
      // `userDetach` is an intentional teardown; `replaced` means reconnect is
      // already opening a new session. Neither is an error worth a warning.
      if (event.reason !== "userDetach" && event.reason !== "replaced") {
        pushNotice(`终端已关闭（${event.reason}）。不会自动重连。`, "error");
      }
    });

    return () => {
      active = false;
      for (const stop of stops) stop();
      channelRef.current?.dispose();
      channelRef.current = null;
    };
  }, [client, pushNotice]);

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

  // --- AI run --------------------------------------------------------------
  const finishRun = useCallback(() => {
    setStreaming(false);
    runIdRef.current = null;
    channelRef.current?.dispose();
    channelRef.current = null;
  }, []);

  // Restore the backend conversation once per session. The view is display
  // data: pending proposals still need `approval_decide`, and old tool cards
  // never grant execution.
  useEffect(() => {
    if (phase !== "connected" || !session) return;
    if (historyLoadedRef.current === session.sessionId) return;
    historyLoadedRef.current = session.sessionId;
    let active = true;
    void client.commands
      .aiConversationGet(session.sessionId)
      .then((view) => {
        if (!active) return;
        const restored: ChatEntry[] = view.messages
          .filter((message) => message.role !== "tool")
          .map((message) => ({
            kind: "message",
            id: message.messageId,
            role: message.role === "user" ? "user" : "assistant",
            text: message.text,
          }));
        for (const call of view.toolCalls) {
          restored.push({
            kind: "tool",
            id: call.callId,
            tool: call.tool,
            title: call.title,
            argumentPreview: call.argumentPreview,
            status: call.status,
            durationMs: call.durationMs,
            resultPreview: call.resultPreview,
            exitCode: call.exitCode,
          });
        }
        setEntries((current) => (current.length > 0 ? current : restored));
        setProposals((current) => (current.length > 0 ? current : view.proposals));
      })
      .catch((reason) => {
        const view = toErrorView(reason);
        if (active && view.code !== "unavailable") setError(view);
      });
    return () => {
      active = false;
    };
  }, [client, phase, session]);

  const send = useCallback(async () => {
    if (!session || busy || streaming) return;
    const text = composer.trim();
    if (!text) return;
    setComposer("");
    setStreaming(true);
    setError(null);

    setEntries((current) => [...current, { kind: "message", id: nextId(), role: "user", text }]);

    let assistantId: string | null = null;
    let streamed = "";

    const channel = client.channels.ai((event: AiEvent) => {
      if (event.type === "assistantDelta") {
        if (!assistantId) {
          assistantId = nextId();
          const id = assistantId;
          streamed = event.text;
          setEntries((current) => [...current, { kind: "message", id, role: "assistant", text: streamed }]);
          return;
        }
        streamed += event.text;
        const id = assistantId;
        const body = streamed;
        setEntries((current) =>
          current.map((entry) =>
            entry.kind === "message" && entry.id === id ? { ...entry, text: body } : entry,
          ),
        );
        return;
      }

      if (event.type === "assistantMessage") {
        // Authoritative full text: corrects whatever the deltas accumulated.
        streamed = event.text;
        if (!assistantId) {
          assistantId = nextId();
          const id = assistantId;
          setEntries((current) => [...current, { kind: "message", id, role: "assistant", text: streamed }]);
          return;
        }
        const id = assistantId;
        const body = streamed;
        setEntries((current) =>
          current.map((entry) =>
            entry.kind === "message" && entry.id === id ? { ...entry, text: body } : entry,
          ),
        );
        return;
      }

      if (event.type === "toolCallStarted") {
        // Text before a tool call is narration for that card; the model's next
        // text after the result starts a new assistant bubble.
        assistantId = null;
        setEntries((current) => [
          ...current,
          {
            kind: "tool",
            id: event.callId,
            tool: event.tool,
            title: event.title,
            argumentPreview: event.argumentPreview,
            status: "running",
            durationMs: null,
            resultPreview: null,
            exitCode: null,
          },
        ]);
        return;
      }

      if (event.type === "toolCallFinished") {
        setEntries((current) =>
          current.map((entry) =>
            entry.kind === "tool" && entry.id === event.callId
              ? {
                  ...entry,
                  status: event.status,
                  durationMs: event.durationMs,
                  resultPreview: event.resultPreview,
                  exitCode: event.exitCode,
                }
              : entry,
          ),
        );
        return;
      }

      if (event.type === "proposalCreated") {
        // Display only: nothing is approved, cached or executed from here.
        setProposals((current) =>
          current.some((item) => item.proposalId === event.proposal.proposalId)
            ? current
            : [...current, event.proposal],
        );
        return;
      }

      if (event.type === "approvalResolved") {
        // The backend resolved this proposal (human, expiry or cancellation).
        // Mirror the status so a stale card cannot stay interactive.
        setProposals((current) =>
          current.map((item) =>
            item.proposalId === event.proposalId
              ? { ...item, status: event.result.status }
              : item,
          ),
        );
        void client.commands
          .auditList({ sessionId: session.sessionId, limit: 20 })
          .then((page) => setAudit(page.entries))
          .catch(() => {});
        return;
      }

      if (event.type === "runFinished") {
        if (event.status === "failed" && event.error) {
          pushNotice(`本轮结束：${event.error.message}`, "error");
        } else if (event.status === "cancelled") {
          pushNotice("本轮已取消，未产生新的执行提议。", "info");
        }
        finishRun();
        // Proposal / approval / execution rows were appended during the run.
        void client.commands
          .auditList({ sessionId: session.sessionId, limit: 20 })
          .then((page) => setAudit(page.entries))
          .catch(() => {});
      }
    });

    channelRef.current = channel;
    try {
      const handle = await client.commands.aiSendMessage(session.sessionId, text, channel);
      runIdRef.current = handle.runId;
      const latest = await client.commands.auditList({ sessionId: session.sessionId, limit: 20 });
      setAudit(latest.entries);
    } catch (reason) {
      setError(toErrorView(reason));
      pushNotice("本轮请求失败。前端不会自动重试。", "error");
      finishRun();
    }
  }, [client, session, busy, streaming, composer, pushNotice, finishRun]);

  /** Stops the active run. The backend still emits the single `runFinished`. */
  const cancelRun = useCallback(async () => {
    const runId = runIdRef.current;
    if (!runId) return;
    try {
      await client.commands.aiCancelRun(runId);
    } catch (reason) {
      const view = toErrorView(reason);
      // Already finished: release the composer instead of showing an error.
      if (view.code === "runNotFound") finishRun();
      else setError(view);
    }
  }, [client, finishRun]);

  const disconnect = useCallback(async () => {
    if (!session) return;
    channelRef.current?.dispose();
    channelRef.current = null;
    runIdRef.current = null;
    setStreaming(false);
    await client.commands.sessionClose(session.sessionId).catch(() => {});
    setSession(null);
    setProposals([]);
    onExit();
  }, [client, session, onExit]);

  const reconnect = useCallback(async () => {
    if (!session) return;
    setBusy(true);
    setError(null);
    setStatusLine("正在重连…");
    try {
      const fresh = await client.commands.sessionReconnect(session.sessionId);
      setSession(fresh);
      setProposals([]);
      setEntries([]);
      setTerminalDead(false);
      runIdRef.current = null;
      setStreaming(false);
      setPhase("connected");
      setStatusLine("已创建新会话。旧会话、旧提议和旧授权范围全部作废。");
    } catch (reason) {
      setError(toErrorView(reason));
      setPhase("disconnected");
      setStatusLine("重连失败。旧会话不会恢复；请重新连接主机。");
    } finally {
      setBusy(false);
    }
  }, [client, session]);

  // Mock ships a working terminal channel, and real mode has one since P1d.
  const terminalAvailable = client.mode === "mock" || isCommandDelivered("terminalAttach");

  if (phase !== "connected" || !session) {
    return (
      <section className="workspace-connect" aria-busy={busy || phase === "connecting"}>
        <div className="workspace-connect-head">
          <button type="button" className="ghost-button small" onClick={onExit}>
            返回主机
          </button>
        </div>
        <h1>{challenge ? "确认主机指纹" : host.label}</h1>
        <p role="status">{statusLine}</p>

        {/*
          The credential prompt belongs on the connect screen, not after the
          connected early-return below: without a secret the panel never reaches
          the connected branch, so a prompt rendered further down would be dead.
        */}
        {credentialPrompt && (
          <CredentialDialog
            hostLabel={host.label}
            authKind={host.authKind}
            busy={busy}
            error={error}
            onSubmit={submitCredential}
            onCancel={() => {
              setCredentialPrompt(false);
              setPhase("failed");
              setStatusLine("已取消输入凭据，没有建立会话。");
            }}
          />
        )}

        {error && (
          <div className="alert error" role="alert">
            <strong>{error.title}</strong>
            <p>{error.recovery}</p>
          </div>
        )}

        {challenge && (
          <div className="challenge-card">
            <p>未知主机不会自动信任。核对指纹后再决定；密钥变化会被后端硬拒绝。</p>
            <dl className="challenge-facts">
              <div>
                <dt>主机</dt>
                <dd>
                  {challenge.host}:{challenge.port}
                </dd>
              </div>
              <div>
                <dt>算法</dt>
                <dd>{challenge.keyType}</dd>
              </div>
              <div>
                <dt>指纹</dt>
                <dd className="mono">{challenge.fingerprintSha256}</dd>
              </div>
            </dl>
            <div className="workspace-actions">
              <button
                type="button"
                className="ghost-button"
                disabled={busy || !challenge.allowedDecisions.includes("reject")}
                onClick={() => void resolveChallenge("reject")}
              >
                取消
              </button>
              <button
                type="button"
                className="primary-button"
                disabled={busy || !challenge.allowedDecisions.includes("trustAndSave")}
                onClick={() => void resolveChallenge("trustAndSave")}
              >
                核对无误，信任并继续
              </button>
            </div>
          </div>
        )}

        {phase === "disconnected" && session && (
          <div className="workspace-actions">
            <button type="button" className="primary-button" disabled={busy} onClick={() => void reconnect()}>
              手动重连
            </button>
          </div>
        )}

        {phase === "failed" && !challenge && (
          <div className="workspace-actions">
            <button type="button" className="primary-button" onClick={() => void connect()}>
              重试连接
            </button>
          </div>
        )}
      </section>
    );
  }

  return (
    <>
      {/*
        The connected view needs its own error surface: a failed terminal attach
        or a rejected write would otherwise be invisible in real mode, where
        there is no mock banner explaining the state.
      */}
      {error && (
        <div className="alert error workspace-alert" role="alert">
          <strong>{error.title}</strong>
          <p>{error.recovery}</p>
        </div>
      )}
      <main className="workspace-body">
        <section className="workspace-pane workspace-pane-terminal">
          <header className="pane-head">
            <h2>终端</h2>
            <div className="pane-head-actions">
              <span className="pane-hint">
                {terminalDead ? "终端已关闭 · 不自动重连" : "人工输入 · AI 不经过此通道"}
              </span>
              <button type="button" className="ghost-button small" onClick={() => void disconnect()}>
                断开
              </button>
            </div>
          </header>
          {/*
            Real mode has a PTY channel since P1d; mock always had one. The
            placeholder remains for any runtime where attach is not delivered, so
            a missing capability shows an explanation instead of a blank pane.
          */}
          {terminalAvailable ? (
            <TerminalView
              client={client}
              sessionId={session.sessionId}
              disabled={busy || terminalDead}
              onDetached={() => setPhase("disconnected")}
              onError={(reason) => setError(toErrorView(reason))}
            />
          ) : (
            <div className="pane-placeholder" role="status">
              <h3>终端尚未接入</h3>
              <p>
                SSH 会话已经建立，但当前运行时没有交付 PTY 通道，这里不会显示
                伪造的终端输出。
              </p>
              <p className="pane-placeholder-note">
                会话 ID：<code>{session.sessionId.slice(0, 8)}…</code> · 主机{" "}
                <code>
                  {session.username}@{session.host}:{session.port}
                </code>
              </p>
            </div>
          )}
        </section>

        <section className="workspace-pane workspace-pane-chat">
          <header className="pane-head">
            <h2>AI 对话</h2>
            <span className="pane-hint">
              {client.mode === "mock" ? "提议需审批 · 不自动执行" : "工具调用需人工审批 · 不自动执行"}
            </span>
          </header>

          <ChatPanel entries={entries} />

          <form
            className="chat-composer"
            onSubmit={(event) => {
              event.preventDefault();
              void send();
            }}
          >
            <textarea
              value={composer}
              onChange={(event) => setComposer(event.target.value)}
              placeholder={
                client.mode === "mock"
                  ? "描述要诊断的问题（mock 固定场景，不调用真实模型）"
                  : "描述要诊断的问题；模型只能提议，命令需你逐项批准"
              }
              rows={2}
              maxLength={2000}
              disabled={streaming}
            />
            {streaming ? (
              <button type="button" className="ghost-button" onClick={() => void cancelRun()}>
                停止
              </button>
            ) : (
              <button type="submit" className="primary-button" disabled={busy || !composer.trim()}>
                发送
              </button>
            )}
          </form>

          {proposals.length > 0 && (
            <div className="proposal-strip" aria-label="待处理提议">
              <h3>提议 · 需人工审批</h3>
              {proposals.map((proposal) => (
                <ApprovalPanel
                  key={`${session.sessionId}:${proposal.proposalId}`}
                  client={client}
                  proposal={proposal}
                  host={host}
                  activeSessionId={phase === "connected" ? session.sessionId : null}
                  onResolved={(result) => {
                    pushNotice(
                      result.status === "approved"
                        ? client.mode === "mock"
                          ? "后端已记录批准；mock 无真实执行。"
                          : "后端已记录批准；执行结果以工具卡片和审计为准。"
                        : "已拒绝：不会执行。",
                    );
                    void client.commands
                      .auditList({ sessionId: session.sessionId, limit: 20 })
                      .then((page) => setAudit(page.entries))
                      .catch(() => {});
                  }}
                  onError={(view) => setError(view)}
                />
              ))}
            </div>
          )}

          {audit.length > 0 && (
            <div className="audit-strip" aria-label="审计记录">
              <h3>审计 · 只读</h3>
              <ul>
                {audit.map((entry) => (
                  <li key={entry.entryId}>
                    <span className="audit-kind">{entry.kind}</span>
                    <span className="audit-actor">{entry.actor}</span>
                    <span className="audit-outcome">{entry.outcome}</span>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </section>
      </main>

      {confirmation && <MockConfirmationHost confirmation={confirmation} />}
    </>
  );
}
