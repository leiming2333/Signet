import type { AgentToolName, ToolCallFinishStatus } from "../../bindings";
import Icon from "../common/Icon";

/** One rendered assistant turn. Text is plain; nothing here is HTML. */
export type ChatEntry =
  | { kind: "message"; id: string; role: "user" | "assistant"; text: string }
  | {
      kind: "tool";
      id: string;
      tool: AgentToolName;
      title: string;
      argumentPreview: string;
      status: "running" | ToolCallFinishStatus;
      durationMs: number | null;
      resultPreview: string | null;
      exitCode: number | null;
    }
  | { kind: "notice"; id: string; tone: "info" | "error"; text: string };

const statusLabel: Record<string, string> = {
  running: "执行中",
  ok: "成功",
  error: "失败",
  denied: "已拒绝",
  cancelled: "已取消",
};

/**
 * Message list. Renders only text nodes: previews come from the backend already
 * redacted and are never interpreted as markup or links.
 */
export default function ChatPanel({ entries }: { entries: ChatEntry[] }) {
  return (
    <div className="chat-entries" aria-label="AI 对话记录">
      {entries.length === 0 && (
        <p className="chat-empty">
          描述要诊断的问题。模型只能提出命令提议，执行前需要你逐项批准。
        </p>
      )}
      {entries.map((entry) => {
        if (entry.kind === "message") {
          return (
            <article key={entry.id} className={`chat-entry chat-${entry.role}`}>
              <span className="chat-role">{entry.role === "user" ? "你" : "助手"}</span>
              <p className="chat-text">{entry.text}</p>
            </article>
          );
        }
        if (entry.kind === "notice") {
          return (
            <p
              key={entry.id}
              className={`chat-notice chat-notice-${entry.tone}`}
              role={entry.tone === "error" ? "alert" : "status"}
            >
              <Icon name={entry.tone === "error" ? "alert" : "check"} size={13} />
              <span>{entry.text}</span>
            </p>
          );
        }
        return (
          <article key={entry.id} className="chat-entry chat-tool">
            <header className="chat-tool-head">
              <span className="chat-tool-name">
                <Icon name="terminal" size={12} />
                {entry.tool}
              </span>
              <span className={`chat-tool-status status-${entry.status}`}>
                {statusLabel[entry.status] ?? entry.status}
              </span>
            </header>
            <p className="chat-tool-title">{entry.title}</p>
            {entry.argumentPreview && <pre className="chat-tool-pre">{entry.argumentPreview}</pre>}
            {entry.resultPreview && <pre className="chat-tool-pre chat-tool-result">{entry.resultPreview}</pre>}
            {(entry.exitCode !== null || entry.durationMs !== null) && (
              <dl className="chat-tool-meta">
                {entry.exitCode !== null && (
                  <div>
                    <dt>返回码</dt>
                    <dd>{entry.exitCode}</dd>
                  </div>
                )}
                {entry.durationMs !== null && (
                  <div>
                    <dt>耗时</dt>
                    <dd>{entry.durationMs} ms</dd>
                  </div>
                )}
              </dl>
            )}
          </article>
        );
      })}
    </div>
  );
}
