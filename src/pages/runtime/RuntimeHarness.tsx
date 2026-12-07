import { useCallback, useEffect, useState } from "react";

import type { ApprovalResult, CommandProposal, HostSummary } from "../../bindings";
import { commandError, toErrorView, type ErrorView } from "../../lib/errors";
import { createRuntime, type Runtime } from "../../lib/runtime";
import ApprovalPanel from "../../components/approval/ApprovalPanel";
import MockConfirmationHost from "../../components/runtime/MockConfirmationHost";

type Phase = "idle" | "loading" | "ready" | "waiting" | "disconnected";

type RecordCounts = { proposals: number; approvals: number; executions: number };

/** A dev-only adapter smoke harness, not a hosts/chat/terminal/audit page. */
export default function RuntimeHarness() {
  const [runtime, setRuntime] = useState<Runtime | null>(null);
  const [phase, setPhase] = useState<Phase>("loading");
  const [error, setError] = useState<ErrorView | null>(null);
  const [note, setNote] = useState("正在初始化 runtime…");
  const [host, setHost] = useState<HostSummary | null>(null);
  const [sessionId, setSessionId] = useState<string | null>(null);
  const [proposal, setProposal] = useState<CommandProposal | null>(null);
  const [counts, setCounts] = useState<RecordCounts | null>(null);

  useEffect(() => {
    if (!import.meta.env.DEV) return;
    let active = true;
    let current: Runtime | null = null;
    let stop: (() => void) | null = null;
    void createRuntime().then(async (value) => {
      current = value;
      if (!active) { value.client.dispose(); return; }
      setRuntime(value);
      try {
        stop = await value.client.events.sessionStatus.listen((event) => {
          if (!active) return;
          if (event.state === "disconnected" || event.state === "failed") {
            setPhase("disconnected");
            setProposal(null);
            setNote("会话已断开。旧提议不再有效；只能手动重连。");
          }
        });
        if (active) {
          setPhase("idle");
          setNote("还没有模拟会话。先连接种子主机，再验证固定高危提议。");
        } else stop();
      } catch (reason) {
        if (active) { setError(toErrorView(reason)); setPhase("idle"); }
      }
    }).catch((reason) => {
      if (active) { setError(toErrorView(reason)); setPhase("idle"); }
    });
    return () => { active = false; stop?.(); current?.client.dispose(); };
  }, []);

  const connect = useCallback(async () => {
    if (!runtime || phase === "loading" || phase === "waiting") return;
    setPhase("loading");
    setError(null);
    setProposal(null);
    try {
      const selected = (await runtime.client.commands.hostsList())[0];
      if (!selected) throw commandError("notFound");
      const result = await runtime.client.commands.sessionConnect(selected.hostId);
      if (result.status === "hostKeyChallenge") {
        const cancel = { status: "rejected" as const };
        const connected = result.challenge.allowedDecisions.includes("trustAndSave") && window.confirm(`模拟主机指纹确认（不是系统审批）\n${result.challenge.fingerprintSha256}\n信任此模拟主机吗？`)
          ? await runtime.client.commands.sessionResolveHostKey(result.challenge.challengeId, "trustAndSave")
          : await runtime.client.commands.sessionResolveHostKey(result.challenge.challengeId, "reject").then(() => cancel);
        if (connected.status !== "connected") { setPhase("idle"); setNote("已取消模拟连接。没有保存指纹或建立会话。"); return; }
        setHost(selected);
        setSessionId(connected.session.sessionId);
      } else if (result.status === "connected") {
        setHost(selected);
        setSessionId(result.session.sessionId);
      } else { setPhase("idle"); return; }
      setPhase("ready");
      setNote("模拟会话已连接。可生成高危提议，在审批卡片中选择处理方式。");
    } catch (reason) { setError(toErrorView(reason)); setPhase("idle"); }
  }, [runtime, phase]);

  const countRecords = useCallback(async (session: string, proposalId: string) => {
    if (!runtime) return;
    const audit = await runtime.client.commands.auditList({ sessionId: session, limit: 100 });
    const records = audit.entries.filter((entry) => entry.proposalId === proposalId);
    setCounts({
      proposals: records.filter((entry) => entry.kind === "proposal").length,
      approvals: records.filter((entry) => entry.kind === "approval").length,
      executions: records.filter((entry) => entry.kind === "execution").length,
    });
  }, [runtime]);

  const onResolved = useCallback(async (result: ApprovalResult) => {
    if (!sessionId) return;
    setPhase((current) => current === "disconnected" ? current : "ready");
    setNote(result.status === "approved"
      ? "后端已记录批准；只有固定模拟结果，没有真实命令执行。"
      : result.nativeConfirmation === "denied"
        ? "模拟系统确认已取消，等同拒绝；没有执行。"
        : "已拒绝：提议和审批有记录，执行记录为零。");
    try { await countRecords(sessionId, result.proposalId); } catch (reason) { setError(toErrorView(reason)); }
  }, [countRecords, sessionId]);

  const propose = async () => {
    if (!runtime || !sessionId || phase !== "ready") return;
    setPhase("waiting");
    setError(null);
    setCounts(null);
    setProposal(null);
    setNote("正在生成固定模拟提议…");
    runtime.mockControls?.setFaults({ proposal: "critical" });
    const channel = runtime.client.channels.ai((event) => {
      if (event.type === "proposalCreated") {
        setProposal(event.proposal);
        setNote("请在前端审批卡片中选择。放行仍需要独立的模拟系统确认。");
      }
    });
    try {
      await runtime.client.commands.aiSendMessage(sessionId, "固定 mock 诊断验证", channel, null, null);
    } catch (reason) {
      channel.dispose();
      setError(toErrorView(reason));
      setPhase("ready");
    }
  };

  const onApprovalError = useCallback((view: ErrorView) => {
    setError(view);
    setNote("审批提交未完成，没有执行。前端不会自动重试批准。");
    setPhase((current) => current === "disconnected" ? current : "ready");
  }, []);

  const reconnect = async () => {
    if (!runtime || !sessionId || phase !== "disconnected") return;
    const oldSession = sessionId;
    setPhase("loading");
    setError(null);
    setProposal(null);
    try {
      const session = await runtime.client.commands.sessionReconnect(oldSession);
      setSessionId(session.sessionId);
      setCounts(null);
      setPhase("ready");
      setNote("已创建新模拟会话。旧会话、旧提议和旧确认不能复用。");
    } catch (reason) { setError(toErrorView(reason)); setPhase("disconnected"); }
  };

  const disconnect = () => {
    if (!runtime || !sessionId) return;
    runtime.mockControls?.disconnect(sessionId);
    setProposal(null);
  };

  if (!import.meta.env.DEV) return <main className="runtime-harness"><h1>开发验证入口不可用于发布</h1></main>;

  const canDisconnect = Boolean(sessionId) && (phase === "ready" || phase === "waiting") && Boolean(runtime?.mockControls);

  return (
    <main className="runtime-harness">
      <span className="runtime-badge">{runtime?.mode === "real" ? "REAL · 后端已接入" : "MOCK · 内存模拟 · 不执行命令"}</span>
      <h1>Runtime 基础模块验证</h1>
      <p>这是独立开发入口，不替代业务页面。不会接收密码、私钥或 API Key。</p>
      <section className="runtime-status" aria-busy={phase === "loading" || phase === "waiting"}>
        <h2>{phase === "loading" ? "加载中" : phase === "waiting" ? "等待人工决策" : phase === "disconnected" ? "会话断线" : sessionId ? "模拟会话就绪" : "尚无模拟会话"}</h2>
        <p role="status">{note}</p>
        {error && <div className="alert error" role="alert"><strong>{error.title}</strong><p>{error.recovery}</p></div>}
        {counts && <p>模拟记录：提议 {counts.proposals} · 审批 {counts.approvals} · 执行 {counts.executions}</p>}
        <div className="runtime-actions">
          {!sessionId && <button type="button" className="primary-button small" disabled={!runtime || phase === "loading" || runtime.mode !== "mock"} onClick={() => void connect()}>连接模拟主机</button>}
          <button type="button" className="primary-button small" disabled={phase !== "ready" || !runtime?.mockControls} onClick={() => void propose()}>生成高危提议</button>
          <button type="button" className="ghost-button danger small" disabled={!canDisconnect} onClick={disconnect}>模拟断线</button>
          {phase === "disconnected" && <button type="button" className="primary-button small" onClick={() => void reconnect()}>手动重连</button>}
        </div>
      </section>

      {runtime && proposal && host && sessionId && (
        <section className="runtime-approval-area" aria-label="审批验证区域">
          <ApprovalPanel
            key={`${sessionId}:${proposal.proposalId}`}
            client={runtime.client}
            proposal={proposal}
            host={host}
            activeSessionId={phase === "disconnected" ? null : sessionId}
            onResolved={(result) => void onResolved(result)}
            onError={onApprovalError}
          />
        </section>
      )}

      <p className="runtime-warning">审批、原生确认与 AI 工具执行由 Rust 负责并已接入；本开发入口只验证 mock 审批卡片。真实系统确认不能在这里模拟。</p>
      {runtime?.mockConfirmation && <MockConfirmationHost confirmation={runtime.mockConfirmation} />}
    </main>
  );
}