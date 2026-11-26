import { useCallback, useEffect, useRef, useState } from "react";

import type {
  AiEvent,
  AuditEntry,
  CommandProposal,
  HostKeyChallenge,
  HostSummary,
  SessionInfo,
} from "../../bindings";
import { toErrorView, type ErrorView } from "../../lib/errors";
import type { BackendClient } from "../../lib/runtime/types";
import type { RuntimeChannel } from "../../lib/runtime/types";
import ChatPanel, { type ChatEntry } from "../../components/workspace/ChatPanel";
import TerminalView from "../../components/workspace/TerminalView";
import ApprovalPanel from "../runtime/ApprovalPanel";
import MockConfirmationHost from "../runtime/MockConfirmationHost";
import type { MockConfirmation } from "../../lib/runtime/mock/confirmation";

type Phase = "connecting" | "challenging" | "connected" | "disconnected" | "failed";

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
  const [session, setSession] = useState<SessionInfo | null>(null);
  const [entries, setEntries] = useState<ChatEntry[]>([]);
  const [proposals, setProposals] = useState<CommandProposal[]>([]);
  const [audit, setAudit] = useState<AuditEntry[]>([]);
  const [composer, setComposer] = useState("");
  const [busy, setBusy] = useState(false);

  const channelRef = useRef<RuntimeChannel<AiEvent> | null>(null);

  const pushNotice = useCallback((text: string, tone: "info" | "error" = "info") => {
    setEntries((current) => [...current, { kind: "notice", id: nextId(), tone, text }]);
  }, []);

  // --- session status + terminal lifecycle ----------------------------------
  useEffect(() => {
    let active = true;
    let stopStatus: (() => void) | null = null;
    let stopClosed: (() => void) | null = null;

    void (async () => {
      try {
        stopStatus = await client.events.sessionStatus.listen((event) => {
          if (!active) return;
          if (event.state === "disconnected" || event.state === "failed") {
            setPhase("disconnected");
            setStatusLine("会话已断开。旧提议与旧终端 attachment 已失效，只能手动重连。");
            setProposals([]);
            channelRef.current?.dispose();
            channelRef.current = null;
          }
        });
        if (!active) {
          stopStatus?.();
          return;
        }
        stopClosed = await client.events.terminalClosed.listen((event) => {
          if (!active) return;
          if (event.reason === "ackTimeout" || event.reason === "backendError") {
            pushNotice(`终端已关闭（${event.reason}）。不会自动重连。`, "error");
          }
        });
        if (!active) {
          stopClosed?.();
        }
      } catch (reason) {
        if (active) setError(toErrorView(reason));
      }
    })();

    return () => {
      active = false;
      stopStatus?.();
      stopClosed?.();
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
      setStatusLine(`已连接 ${result.session.host}:${result.session.port}（mock 会话）。`);
    } catch (reason) {
      setError(toErrorView(reason));
      setPhase("failed");
      setStatusLine("连接失败。没有建立会话。");
    }
  }, [client, host]);

  // Auto-connect on mount and whenever the target host changes.
  useEffect(() => {
    void connect();
  }, [connect]);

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
          setStatusLine("已信任该指纹并建立会话（mock）。");
          return;
        }
        setPhase("failed");
        setStatusLine("已取消。没有保存主机指纹，也没有建立会话。");
      } catch (reason) {
        setError(toErrorView(reason));
        setChallenge(null);
        setPhase("failed");
        setStatusLine("挑战处理失败，未建立会话。");
      } finally {
        setBusy(false);
      }
    },
    [client, busy, challenge],
  );

  // --- AI run --------------------------------------------------------------
  const send = useCallback(async () => {
    if (!session || busy) return;
    const text = composer.trim();
    if (!text) return;
    setComposer("");
    setBusy(true);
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

      if (event.type === "toolCallStarted") {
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

      if (event.type === "runFinished" && event.status !== "completed" && event.error) {
        pushNotice(`本轮结束：${event.error.message}`, "error");
      }
    });

    channelRef.current = channel;
    try {
      await client.commands.aiSendMessage(session.sessionId, text, channel);
      const latest = await client.commands.auditList({ sessionId: session.sessionId, limit: 20 });
      setAudit(latest.entries);
    } catch (reason) {
      setError(toErrorView(reason));
      pushNotice("本轮请求失败。前端不会自动重试。", "error");
      channel.dispose();
    } finally {
      channelRef.current = null;
      setBusy(false);
    }
  }, [client, session, busy, composer, pushNotice]);

  const disconnect = useCallback(async () => {
    if (!session) return;
    channelRef.current?.dispose();
    channelRef.current = null;
    await client.commands.sessionClose(session.sessionId).catch(() => {});
    setSession(null);
    setProposals([]);
    onExit();
  }, [client, session, onExit]);

  const reconnect = useCallback(async () => {
    if (!session) return;
    setBusy(true);
    setError(null);
    try {
      const fresh = await client.commands.sessionReconnect(session.sessionId);
      setSession(fresh);
      setProposals([]);
      setEntries([]);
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
      <main className="workspace-body">
        <section className="workspace-pane workspace-pane-terminal">
          <header className="pane-head">
            <h2>终端</h2>
            <div className="pane-head-actions">
              <span className="pane-hint">人工输入 · mock 不执行命令</span>
              <button type="button" className="ghost-button small" onClick={() => void disconnect()}>
                断开
              </button>
            </div>
          </header>
          <TerminalView
            client={client}
            sessionId={session.sessionId}
            disabled={busy}
            onDetached={() => setPhase("disconnected")}
            onError={(reason) => setError(toErrorView(reason))}
          />
        </section>

        <section className="workspace-pane workspace-pane-chat">
          <header className="pane-head">
            <h2>AI 对话</h2>
            <span className="pane-hint">提议需审批 · 不自动执行</span>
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
              placeholder="描述要诊断的问题（mock 固定场景，不调用真实模型）"
              rows={2}
              maxLength={2000}
              disabled={busy}
            />
            <button type="submit" className="primary-button" disabled={busy || !composer.trim()}>
              {busy ? "处理中…" : "发送"}
            </button>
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
                  onResolved={(result) =>
                    pushNotice(
                      result.status === "approved"
                        ? "后端已记录批准；mock 无真实执行。"
                        : "已拒绝：不会执行。",
                    )
                  }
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
