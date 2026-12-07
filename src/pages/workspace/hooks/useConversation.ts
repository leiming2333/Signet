import { useCallback, useEffect, useRef, useState } from "react";

import type { AiEvent, AuditEntry, CommandProposal, SessionInfo } from "../../../bindings";
import type { ChatEntry } from "../../../components/workspace/ChatPanel";
import { toErrorView, type ErrorView } from "../../../lib/errors";
import type { BackendClient, RuntimeChannel } from "../../../lib/runtime/types";

type Options = {
  client: BackendClient;
  session: SessionInfo | null;
  /** Increments when the session behind `session` is no longer usable. */
  resetToken: number;
  /** Connection work in progress; blocks starting a new run. */
  busy: boolean;
  /** Surfaces a backend error on the workspace banner. */
  onError: (view: ErrorView) => void;
};

let entrySeq = 0;
const nextId = () => `e${++entrySeq}`;

/**
 * Owns one conversation for one session: transcript, streaming run, pending
 * proposals and the read-only audit strip.
 *
 * Display only. `proposalCreated` cards are never approved, cached or executed
 * from here; every decision still goes through `approval_decide`.
 */
export function useConversation({ client, session, resetToken, busy, onError }: Options) {
  const [entries, setEntries] = useState<ChatEntry[]>([]);
  const [proposals, setProposals] = useState<CommandProposal[]>([]);
  const [audit, setAudit] = useState<AuditEntry[]>([]);
  const [composer, setComposer] = useState("");
  const [streaming, setStreaming] = useState(false);
  const channelRef = useRef<RuntimeChannel<AiEvent> | null>(null);
  const runIdRef = useRef<string | null>(null);
  /**
   * The backend conversation is restored once per session. A session that was
   * reset must be allowed to restore again, so this is cleared with the run.
   */
  const historyLoadedRef = useRef<string | null>(null);

  const pushNotice = useCallback((text: string, tone: "info" | "error" = "info") => {
    setEntries((current) => [...current, { kind: "notice", id: nextId(), tone, text }]);
  }, []);

  const refreshAudit = useCallback(async (sessionId: string) => {
    try {
      const page = await client.commands.auditList({ sessionId, limit: 20 });
      setAudit(page.entries);
    } catch {
      // The audit strip is supplementary: a failed refresh must not replace a
      // conversation error with a stale one.
    }
  }, [client]);

  const finishRun = useCallback(() => {
    setStreaming(false);
    runIdRef.current = null;
    channelRef.current?.dispose();
    channelRef.current = null;
  }, []);

  // Drops everything tied to the previous session. `resetToken` covers transport
  // loss, detach and reconnect, which all invalidate the channel and its run.
  useEffect(() => {
    if (resetToken === 0) return;
    finishRun();
    setProposals([]);
    setEntries([]);
    historyLoadedRef.current = null;
  }, [resetToken, finishRun]);

  // Unmount cleanup. Leaving the workspace (or the whole app view) used to drop
  // the channel object without cancelling the run: the backend kept streaming
  // into a handler whose component was gone, the run finished unobserved, and a
  // pending proposal stayed alive until its 120 s TTL. Cancelling is
  // collaborative, so the backend still emits the single `runFinished`.
  useEffect(
    () => () => {
      const runId = runIdRef.current;
      if (runId) {
        // Fire and forget: the component is going away and there is nobody to
        // report an error to. A failure leaves the run to expire on its own.
        void client.commands.aiCancelRun(runId).catch(() => {});
      }
      channelRef.current?.dispose();
      channelRef.current = null;
      runIdRef.current = null;
    },
    [client],
  );

  // Restore the backend conversation once per session. The view is display
  // data: pending proposals still need `approval_decide`, and old tool cards
  // never grant execution.
  useEffect(() => {
    if (!session) return;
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
        // A missing conversation is not an error: a fresh session simply has no
        // history yet.
        if (active && view.code !== "unavailable") onError(view);
      });
    return () => {
      active = false;
    };
  }, [client, session, onError]);

  /**
   * Starts one run. `providerId` + `model` pin the pair for this run only; both
   * `null` defer to the saved default on the backend.
   */
  const send = useCallback(async (providerId: string | null, model: string | null) => {
    if (!session || busy || streaming) return;
    const text = composer.trim();
    if (!text) return;
    setComposer("");
    setStreaming(true);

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
        void refreshAudit(session.sessionId);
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
        void refreshAudit(session.sessionId);
      }
    });

    channelRef.current = channel;
    try {
      const handle = await client.commands.aiSendMessage(
        session.sessionId,
        text,
        channel,
        providerId,
        model,
      );
      runIdRef.current = handle.runId;
      await refreshAudit(session.sessionId);
    } catch (reason) {
      // The message is not retried automatically; the user decides.
      onError(toErrorView(reason));
      pushNotice("本轮请求失败。前端不会自动重试。", "error");
      finishRun();
    }
  }, [client, session, busy, streaming, composer, pushNotice, finishRun, refreshAudit, onError]);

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
      else onError(view);
    }
  }, [client, finishRun, onError]);

  /** Called by the panel when the session is closed by the user. */
  const abort = useCallback(() => {
    finishRun();
  }, [finishRun]);

  return {
    entries,
    proposals,
    audit,
    composer,
    setComposer,
    streaming,
    pushNotice,
    refreshAudit,
    abort,
    send,
    cancelRun,
  };
}
