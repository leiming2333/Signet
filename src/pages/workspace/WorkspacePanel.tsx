import { useEffect, useRef, useState } from "react";

import type { HostSummary } from "../../bindings";
import ApprovalPanel from "../../components/approval/ApprovalPanel";
import Icon from "../../components/common/Icon";
import ChatModelPicker from "../../components/workspace/ChatModelPicker";
import ChatPanel from "../../components/workspace/ChatPanel";
import CredentialDialog from "../../components/workspace/CredentialDialog";
import TerminalView from "../../components/workspace/TerminalView";
import TransferPanel from "../../components/workspace/TransferPanel";
import { ACTOR_LABEL, KIND_LABEL, OUTCOME_LABEL } from "../../lib/audit-copy";
import { toErrorView } from "../../lib/errors";
import type { BackendClient } from "../../lib/runtime/types";
import type { WorkspaceTabStatus } from "../../stores/workspaces";
import { useConnectionFlow } from "./hooks/useConnectionFlow";
import { useConversation } from "./hooks/useConversation";
import { useModelPicker } from "./hooks/useModelPicker";
import { useTransfer } from "./hooks/useTransfer";

type Props = {
  /** Shared backend client. This component never creates or disposes a runtime. */
  client: BackendClient;
  host: HostSummary;
  onExit: () => void;
  /** 标签是否处于前台；仅影响终端聚焦，不改变连接或通道。 */
  active?: boolean;
  /** 把标签状态上报给工作区容器；不包含终端内容或任何秘密。 */
  onStatusChange?: (
    hostId: string,
    status: WorkspaceTabStatus,
    sessionId: string | null,
  ) => void;
};

/**
 * Connected workspace for one host: terminal + AI conversation + approvals.
 *
 * The runtime client is injected rather than created here, so the main app keeps
 * a single backend instance and this panel can also be used by the standalone
 * `/workspace.html` entry.
 *
 * This component is composition and layout only. Three hooks own the state
 * machines: connection (`useConnectionFlow`), conversation (`useConversation`)
 * and model choice (`useModelPicker`). Notices travel from the latter two into
 * the conversation pane through a ref, which keeps the hooks acyclic.
 *
 * Security posture:
 * - the terminal path is human input only; AI output never reaches PTY write
 * - approvals render through `ApprovalPanel`, which only shows backend decisions
 * - no secret is collected on this panel
 */
export default function WorkspacePanel({
  client,
  host,
  onExit,
  active = true,
  onStatusChange,
}: Props) {
  const notify = useRef<(text: string, tone?: "info" | "error") => void>(() => {});
  /** The upload drawer starts closed so the terminal keeps its full height. */
  const [transferOpen, setTransferOpen] = useState(false);

  const connection = useConnectionFlow({ client, host, notify });
  const chat = useConversation({
    client,
    session: connection.session,
    resetToken: connection.resetToken,
    busy: connection.busy,
    onError: connection.setError,
  });
  const model = useModelPicker({
    client,
    enabled: connection.phase === "connected",
    streaming: chat.streaming,
    notify,
  });
  const transfer = useTransfer({
    client,
    sessionId: connection.phase === "connected" ? connection.session?.sessionId ?? null : null,
    resetToken: connection.resetToken,
    busy: connection.busy,
    onError: connection.setError,
    notify,
  });

  useEffect(() => {
    notify.current = chat.pushNotice;
  }, [chat.pushNotice]);

  const { phase, session, busy, error, challenge, credentialPrompt, terminalDead } = connection;

  /**
   * 标签状态只表达“连接阶段 + 终端是否还活着”。会话 id 一并上报，
   * 关闭标签时容器用它调用 `session_close`，不需要深入面板内部。
   */
  useEffect(() => {
    if (!onStatusChange) return;
    const status: WorkspaceTabStatus =
      phase === "connected"
        ? terminalDead
          ? "disconnected"
          : "connected"
        : phase === "challenging" || phase === "needs-credential"
          ? "needs-input"
          : phase === "failed"
            ? "failed"
            : phase === "disconnected"
              ? "disconnected"
              : "connecting";
    onStatusChange(host.hostId, status, session?.sessionId ?? null);
  }, [phase, terminalDead, session?.sessionId, onStatusChange, host.hostId]);

  /**
   * A pending decision is the task in this pane: the transcript shrinks and the
   * read-only audit strip steps aside so the card's impact and rollback stay
   * readable without scrolling. Both come back once nothing is pending.
   */
  const hasPendingProposal = chat.proposals.some(
    (proposal) => proposal.status === "pending" || proposal.status === "pendingConfirmation",
  );

  // The client answers for its own backend: mock ships every command, real mode
  // reports what its Rust side actually delivers.
  const terminalAvailable = client.supports("terminalAttach");

  const leave = () => {
    chat.abort();
    void connection.disconnect();
    onExit();
  };

  if (phase !== "connected" || !session) {
    return (
      <section className="workspace-connect" aria-busy={busy || phase === "connecting"}>
        <div className="connect-card">
          <div className="connect-card-head">
            {/*
              Leaving from the connect screen used to call `onExit` directly. When
              the phase had already moved to `disconnected`/`failed` but the
              backend still held a session (a lost transport, a failed reconnect),
              that skipped `session_close` and left an orphan session plus a
              connect slot behind. Routing through `leave` runs the same teardown
              as the connected view; `disconnect` is a no-op without a session.
            */}
            <button type="button" className="ghost-button small" onClick={leave}>
              <Icon name="chevronRight" size={13} className="icon-flipped" />
              返回主机
            </button>
            <span className="connect-phase">
              <Icon name={challenge ? "shield" : "link"} size={13} />
              {challenge ? "主机指纹" : phase === "needs-credential" ? "凭据" : "建立会话"}
            </span>
          </div>

          <h1>{challenge ? "确认主机指纹" : host.label}</h1>
          <p className="connect-status" role="status">
            {connection.statusLine}
          </p>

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
              onSubmit={connection.submitCredential}
              onCancel={connection.cancelCredential}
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
                  onClick={() => void connection.resolveChallenge("reject")}
                >
                  取消
                </button>
                <button
                  type="button"
                  className="primary-button"
                  disabled={busy || !challenge.allowedDecisions.includes("trustAndSave")}
                  onClick={() => void connection.resolveChallenge("trustAndSave")}
                >
                  核对无误，信任并继续
                </button>
              </div>
            </div>
          )}

          {phase === "disconnected" && session && (
            <div className="workspace-actions">
              <button type="button" className="primary-button" disabled={busy} onClick={() => void connection.reconnect()}>
                手动重连
              </button>
            </div>
          )}

          {phase === "failed" && !challenge && (
            <div className="workspace-actions">
              <button type="button" className="primary-button" onClick={() => void connection.connect()}>
                重试连接
              </button>
            </div>
          )}
        </div>
      </section>
    );
  }

  return (
    <div className="workspace-root">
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

      <header className="session-bar">
        <div className="session-bar-identity">
          <Icon name="terminal" size={16} className="session-bar-icon" />
          <strong>{host.label}</strong>
          <span className="session-bar-addr mono">
            {session.username}@{session.host}:{session.port}
          </span>
        </div>
        <div className="session-bar-meta">
          <span className="session-chip">会话 {session.sessionId.slice(0, 8)}…</span>
          <span className={`session-chip ${terminalDead ? "session-chip-warn" : "session-chip-ok"}`}>
            <span className="status-dot" aria-hidden="true" />
            {terminalDead ? "终端已关闭" : "已连接"}
          </span>
          <button type="button" className="ghost-button small" onClick={leave}>
            <Icon name="unlink" size={13} />
            断开
          </button>
        </div>
      </header>

      <main className="workspace-body">
        <section className="workspace-pane workspace-pane-terminal">
          <header className="pane-head">
            <h2>终端</h2>
            <div className="pane-head-actions">
              <span className="pane-hint">
                {terminalDead ? "终端已关闭 · 不自动重连" : "人工输入 · AI 不经过此通道"}
              </span>
              <button
                type="button"
                className="ghost-button small"
                aria-expanded={transferOpen}
                onClick={() => {
                  // The drawer now opens on the browser tab, so load `~` the
                  // first time it is shown. A live transfer is unaffected:
                  // browsing does not claim the session slot.
                  if (!transferOpen) transfer.ensureBrowse();
                  setTransferOpen(!transferOpen);
                }}
              >
                <Icon name="file" size={13} />
                文件传输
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
              active={active}
              onDetached={connection.markDetached}
              onError={(reason) => connection.setError(toErrorView(reason))}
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

          {/*
            The drawer sits inside the terminal pane so the AI pane keeps its
            width. It is collapsed by default: transferring files is occasional,
            while the terminal is the primary surface. Browsing and uploading
            share one drawer but not one backend slot: only transfers claim the
            session slot.
          */}
          {transferOpen && (
            <TransferPanel
              connected={phase === "connected"}
              busy={busy}
              upload={{
                phase: transfer.phase,
                selection: transfer.selection,
                info: transfer.info,
                remotePath: transfer.remotePath,
                overwrite: transfer.overwrite,
                transferredBytes: transfer.transferredBytes,
                percent: transfer.percent,
                outcome: transfer.outcome,
                error: transfer.error,
                canPick: transfer.canPick,
                canStart: transfer.canStart,
                onPick: () => void transfer.pick(),
                onRemotePathChange: transfer.setRemotePath,
                onOverwriteChange: transfer.setOverwrite,
                onStart: () => void transfer.start(),
                onCancel: () => void transfer.cancel(),
              }}
              browse={{
                path: transfer.browsePath,
                listing: transfer.listing,
                loading: transfer.browseLoading,
                error: transfer.browseError,
                canBrowse: transfer.canBrowse,
                onPathChange: transfer.setBrowsePath,
                onSubmit: () => void transfer.openDirectory(transfer.browsePath),
                onRefresh: transfer.refreshDirectory,
                onParent: transfer.goToParent,
                onOpenEntry: transfer.openEntry,
                onDownload: (entry) =>
                  void transfer.startDownload(entry.path, entry.name),
                tree: {
                  root: transfer.treeRoot,
                  children: transfer.treeChildren,
                  loading: transfer.treeLoading,
                  errors: transfer.treeErrors,
                  expanded: transfer.treeExpanded,
                },
                onOpenTree: transfer.openTree,
                onToggleTree: transfer.toggleTreeNode,
                onRefreshTree: (path) => void transfer.refreshTreeNode(path),
                onOpenInList: (path) => void transfer.openDirectory(path),
              }}
              download={{
                phase: transfer.downloadPhase,
                save: transfer.downloadSave,
                info: transfer.downloadInfo,
                path: transfer.downloadPath,
                totalBytes: transfer.downloadTotalBytes,
                transferredBytes: transfer.downloadBytes,
                percent: transfer.downloadPercent,
                outcome: transfer.downloadOutcome,
                error: transfer.downloadError,
                canDownload: transfer.canDownload,
                onCancel: () => void transfer.cancelDownload(),
              }}
            />
          )}
        </section>

        <section className={`workspace-pane workspace-pane-chat${hasPendingProposal ? " has-pending" : ""}`}>
          <header className="pane-head">
            <h2>AI 对话</h2>
            <div className="pane-head-actions">
              <span className="pane-hint">
                {client.mode === "mock" ? "提议需审批 · 不自动执行" : "工具调用需人工审批 · 不自动执行"}
              </span>
            </div>
          </header>

          {chat.proposals.length > 0 && (
            <div className="proposal-strip" aria-label="待处理提议">
              <h3>
                <Icon name="shield" size={13} />
                提议 · 需人工审批
              </h3>
              {chat.proposals.map((proposal) => (
                <ApprovalPanel
                  key={`${session.sessionId}:${proposal.proposalId}`}
                  client={client}
                  proposal={proposal}
                  host={host}
                  activeSessionId={phase === "connected" ? session.sessionId : null}
                  onResolved={(result) => {
                    chat.pushNotice(
                      result.status === "approved"
                        ? client.mode === "mock"
                          ? "后端已记录批准；mock 无真实执行。"
                          : "后端已记录批准；执行结果以工具卡片和审计为准。"
                        : "已拒绝：不会执行。",
                    );
                    void chat.refreshAudit(session.sessionId);
                  }}
                  onError={connection.setError}
                />
              ))}
            </div>
          )}

          <ChatPanel entries={chat.entries} />

          <form
            className="chat-composer"
            onSubmit={(event) => {
              event.preventDefault();
              // A half-configured pair is sent as "no choice" so the backend
              // reports `providerNotConfigured` instead of a missing model.
              const choice =
                model.activeProviderId && model.activeModel
                  ? { providerId: model.activeProviderId, model: model.activeModel }
                  : null;
              void chat.send(choice?.providerId ?? null, choice?.model ?? null);
            }}
          >
            <textarea
              value={chat.composer}
              onChange={(event) => chat.setComposer(event.target.value)}
              placeholder={
                client.mode === "mock"
                  ? "描述要诊断的问题（mock 固定场景，不调用真实模型）"
                  : "描述要诊断的问题；模型只能提议，命令需你逐项批准"
              }
              rows={2}
              maxLength={2000}
              disabled={chat.streaming}
              aria-label="向 AI 描述问题"
            />
            <div className="chat-composer-bar">
              {/*
                Model choice sits under the input because it changes what the
                next message goes to. Choosing applies to this session only;
                saving as default is an explicit second action. The provider's
                endpoint and key stay on the settings page, so this can never
                point an existing key at a different host. Every option is an
                already-saved provider/model pair (contract v2.0).
              */}
              <ChatModelPicker
                llm={model.llm}
                activeProviderId={model.activeProviderId}
                activeModel={model.activeModel}
                overridden={model.sessionChoice !== null}
                disabled={chat.streaming || busy}
                busy={model.modelBusy}
                onChoose={model.chooseModel}
                onSaveAsDefault={() => void model.saveAsDefault()}
              />
              <div className="chat-composer-actions">
                {chat.streaming ? (
                  <button type="button" className="ghost-button small" onClick={() => void chat.cancelRun()}>
                    <Icon name="stop" size={13} />
                    停止
                  </button>
                ) : (
                  <button type="submit" className="primary-button small" disabled={busy || !chat.composer.trim()}>
                    <Icon name="send" size={13} />
                    发送
                  </button>
                )}
              </div>
            </div>
          </form>

          {chat.audit.length > 0 && (
            <div className="audit-strip" aria-label="审计记录">
              <h3>审计 · 只读</h3>
              <ul>
                {chat.audit.map((entry) => (
                  <li key={entry.entryId}>
                    <span className="audit-kind">{KIND_LABEL[entry.kind]}</span>
                    <span className="audit-actor">{ACTOR_LABEL[entry.actor]}</span>
                    <span className="audit-outcome">{OUTCOME_LABEL[entry.outcome]}</span>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </section>
      </main>
    </div>
  );
}
