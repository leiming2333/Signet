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
import { createRuntime, type Runtime } from "../../lib/runtime";
import type { RuntimeChannel } from "../../lib/runtime/types";
import ChatPanel, { type ChatEntry } from "../../components/workspace/ChatPanel";
import TerminalView from "../../components/workspace/TerminalView";
import ApprovalPanel from "../runtime/ApprovalPanel";
import MockConfirmationHost from "../runtime/MockConfirmationHost";

type Phase = "loading" | "idle" | "challenging" | "connected" | "disconnected" | "failed";

let entrySeq = 0;
const nextId = () => `e${++entrySeq}`;

/**
 * Post-connection workspace: terminal + AI conversation + proposals + audit.
 *
 * Standalone entry (`/workspace.html`) so this module can be reviewed without
 * touching the main app shell. Every backend call goes through the runtime
 * client; no component here calls `invoke` or `listen` directly.
 *
 * Security posture:
 * - the terminal path is human input only; AI output never reaches PTY write
 * - approvals reuse `ApprovalPanel`, which renders only backend decisions
 * - no secret is collected on this page
 */
export default function WorkspacePage() {
  const [runtime, setRuntime] = useState<Runtime | null>(null);
  const [phase, setPhase] = useState<Phase>("loading");
  const [error, setError] = useState<ErrorView | null>(null);
  const [statusLine, setStatusLine] = useState("正在初始化 mock 运行时…");

  const [hosts, setHosts] = useState<HostSummary[]>([]);
  const [host, setHost] = useState<HostSummary | null>(null);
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

  // --- runtime lifecycle ---------------------------------------------------
  useEffect(() => {
    let active = true;
    let created: Runtime | null = null;
    let stopStatus: (() => void) | null = null;
    let stopClosed: (() => void) | null = null;

    void (async () => {
      try {
        const value = await createRuntime();
        created = value;
        if (!active) {
          value.client.dispose();
          return;
        }
        setRuntime(value);

        stopStatus = await value.client.events.sessionStatus.listen((event) => {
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
          stopStatus();
          return;
        }

        stopClosed = await value.client.events.terminalClosed.listen((event) => {
          if (!active) return;
          if (event.reason === "ackTimeout" || event.reason === "backendError") {
            pushNotice(`终端已关闭（${event.reason}）。不会自动重连。`, "error");
          }
        });
        if (!active) {
          stopClosed();
          return;
        }

        const list = await value.client.commands.hostsList();
        if (!active) return;
        setHosts(list);
        setPhase("idle");
        setStatusLine(
          value.mode === "mock"
            ? "选择一台主机连接。当前是内存 mock，不建立真实 SSH，也不执行任何命令。"
            : "真实后端尚未就绪，工作区不可用。",
        );
      } catch (reason) {
        if (active) {
          setError(toErrorView(reason));
          setPhase("failed");
          setStatusLine("运行时初始化失败，未降级到 mock。");
        }
      }
    })();

    return () => {
      active = false;
      stopStatus?.();
      stopClosed?.();
      channelRef.current?.dispose();
      channelRef.current = null;
      created?.client.dispose();
    };
  }, [pushNotice]);

  // --- connect -------------------------------------------------------------
  const connect = useCallback(
    async (target: HostSummary) => {
      if (!runtime || busy) return;
      setBusy(true);
      setError(null);
      setEntries([]);
      setProposals([]);
      setAudit([]);
      setSession(null);
      setChallenge(null);
      setHost(target);
      setPhase("loading");
      setStatusLine(`正在连接 ${target.label}…`);

      try {
        const result = await runtime.client.commands.sessionConnect(target.hostId);
        if (result.status === "hostKeyChallenge") {
          // Unknown host is never trusted silently: wait for an explicit decision.
          setChallenge(result.challenge);
          setPhase("challenging");
          setStatusLine("该主机尚未被信任。核对指纹后由你决定，不会自动保存。");
          return;
        }
        if (result.status === "rejected") {
          setPhase("idle");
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
      } finally {
        setBusy(false);
      }
    },
    [runtime, busy],
  );

  const resolveChallenge = useCallback(
    async (decision: "trustAndSave" | "reject") => {
      if (!runtime || busy || !challenge) return;
      if (!challenge.allowedDecisions.includes(decision)) return;
      setBusy(true);
      setError(null);
      try {
        const result = await runtime.client.commands.sessionResolveHostKey(
          challenge.challengeId,
          decision,
        );
        setChallenge(null);
        if (result.status === "connected") {
          setSession(result.session);
          setPhase("connected");
          setStatusLine("已信任该指纹并建立会话（mock）。");
          return;
        }
        setPhase("idle");
        setStatusLine("已取消。没有保存主机指纹，也没有建立会话。");
      } catch (reason) {
        setError(toErrorView(reason));
        setChallenge(null);
        setPhase("idle");
        setStatusLine("挑战处理失败，未建立会话。");
      } finally {
        setBusy(false);
      }
    },
    [runtime, busy, challenge],
  );

  // --- AI run --------------------------------------------------------------
  const send = useCallback(async () => {
    if (!runtime || !session || busy) return;
    const text = composer.trim();
    if (!text) return;
    setComposer("");
    setBusy(true);
    setError(null);

    setEntries((current) => [
      ...current,
      { kind: "message", id: nextId(), role: "user", text },
    ]);

    let assistantId: string | null = null;
    let streamed = "";

    const channel = runtime.client.channels.ai((event: AiEvent) => {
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
      await runtime.client.commands.aiSendMessage(session.sessionId, text, channel);
      const latest = await runtime.client.commands.auditList({
        sessionId: session.sessionId,
        limit: 20,
      });
      setAudit(latest.entries);
    } catch (reason) {
      setError(toErrorView(reason));
      pushNotice("本轮请求失败。前端不会自动重试。", "error");
      channel.dispose();
    } finally {
      channelRef.current = null;
      setBusy(false);
    }
  }, [runtime, session, busy, composer, pushNotice]);

  const disconnect = useCallback(async () => {
    if (!runtime || !session) return;
    channelRef.current?.dispose();
    channelRef.current = null;
    await runtime.client.commands.sessionClose(session.sessionId).catch(() => {});
    setSession(null);
    setPhase("idle");
    setProposals([]);
    setStatusLine("已断开。可以重新选择主机连接。");
  }, [runtime, session]);

  const reconnect = useCallback(async () => {
    if (!runtime || !session) return;
    setBusy(true);
    setError(null);
    try {
      const fresh = await runtime.client.commands.sessionReconnect(session.sessionId);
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
  }, [runtime, session]);

  const mode = runtime?.mode ?? "unknown";

  return (
    <div className="workspace-shell">
      <header className="workspace-topbar">
        <div className="workspace-brand">
          <span className="brand-mark">&gt;_</span>
          <div>
            <strong>SSHAI</strong>
            <span className="workspace-brand-sub">连接后工作区 · 独立模块</span>
          </div>
        </div>
        <div className="workspace-topbar-right">
          <span className={`mode-badge mode-${mode}`}>
            {mode === "mock" ? "MOCK" : mode === "real" ? "REAL" : "…"}
          </span>
          <span className="workspace-target">
            {session ? `${session.username}@${session.host}:${session.port}` : host ? host.label : "未连接"}
          </span>
        </div>
      </header>

      {phase !== "connected" && (
        <section className="workspace-connect" aria-busy={busy || phase === "loading"}>
          <h1>{phase === "challenging" ? "确认主机指纹" : "选择主机并连接"}</h1>
          <p role="status">{statusLine}</p>
          {error && (
            <div className="alert error" role="alert">
              <strong>{error.title}</strong>
              <p>{error.recovery}</p>
            </div>
          )}

          {phase === "challenging" && challenge && (
            <div className="challenge-card">
              <p>未知主机不会自动信任。核对指纹后再决定；密钥变化会被后端硬拒绝。</p>
              <dl className="challenge-facts">
                <div>
                  <dt>主机</dt>
                  <dd>{challenge.host}:{challenge.port}</dd>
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

          {phase === "challenging" && !challenge && <p>挑战已失效，请重新连接。</p>}

          {phase !== "challenging" && phase !== "loading" && phase !== "disconnected" && (
            <ul className="host-picker">
              {hosts.map((item) => (
                <li key={item.hostId}>
                  <button type="button" className="host-pick" disabled={busy} onClick={() => void connect(item)}>
                    <strong>{item.label}</strong>
                    <span>
                      {item.username}@{item.host}:{item.port}
                    </span>
                    <span className="host-pick-meta">
                      {item.authKind === "privateKey" ? "私钥" : "密码"} · 凭据
                      {item.credential.configured ? "已配置" : "未配置"}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}

          {phase === "disconnected" && session && (
            <div className="workspace-actions">
              <button type="button" className="primary-button" disabled={busy} onClick={() => void reconnect()}>
                手动重连
              </button>
              <button type="button" className="ghost-button" onClick={() => setPhase("idle")}>
                改选主机
              </button>
            </div>
          )}
        </section>
      )}

      {phase === "connected" && session && runtime && (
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
              client={runtime.client}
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
                    client={runtime.client}
                    proposal={proposal}
                    host={host ?? hosts[0]}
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
      )}

      {runtime?.mockConfirmation && <MockConfirmationHost confirmation={runtime.mockConfirmation} />}
    </div>
  );
}
