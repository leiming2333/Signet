import { useCallback, useEffect, useRef, useState } from "react";

import type { AuditEntry, AuditKind, AuditOutcome, AuditQuery, AuditVerification, HostSummary } from "../../bindings";
import { ACTOR_LABEL, DECISION_LABEL, KIND_LABEL, OUTCOME_LABEL } from "../../lib/audit-copy";
import { toErrorView, type ErrorView } from "../../lib/errors";
import { useRuntimeStore } from "../../stores/runtime";

const PAGE_SIZE = 50;

/**
 * Read-only audit view.
 *
 * Trust rules this page enforces:
 * - `command` is already redacted by the backend; it is rendered as text, never
 *   as markup;
 * - chain verification is a backend result, shown verbatim; the page offers no
 *   "rebuild chain" or edit affordance (contract §10.4);
 * - a broken chain is displayed as a warning while the records stay readable.
 */
export default function AuditPage() {
  const runtimeStatus = useRuntimeStore((state) => state.status);
  const runtime = useRuntimeStore((state) => state.runtime);
  const runtimeError = useRuntimeStore((state) => state.error);
  const initialize = useRuntimeStore((state) => state.initialize);

  const [entries, setEntries] = useState<AuditEntry[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [kind, setKind] = useState<AuditKind | "">("");
  const [outcome, setOutcome] = useState<AuditOutcome | "">("");
  const [hostId, setHostId] = useState("");
  const [hosts, setHosts] = useState<HostSummary[]>([]);
  const [sessionDraft, setSessionDraft] = useState("");
  const [sessionId, setSessionId] = useState("");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [loading, setLoading] = useState<"initial" | "more" | null>("initial");
  const [error, setError] = useState<ErrorView | null>(null);
  const [verification, setVerification] = useState<AuditVerification | null>(null);
  const [verifying, setVerifying] = useState(false);
  const [selected, setSelected] = useState<AuditEntry | null>(null);
  const requestToken = useRef(0);

  const client = runtime?.client ?? null;

  // Host labels are display metadata only; the audit query still uses ids.
  useEffect(() => {
    if (!client) return;
    let active = true;
    void client.commands.hostsList()
      .then((list) => {
        if (active) setHosts(list);
      })
      .catch(() => {
        // The host filter degrades to "all" if the list is unavailable.
      });
    return () => {
      active = false;
    };
  }, [client]);

  // Typing a session id should not fire one query per keystroke.
  useEffect(() => {
    const timer = window.setTimeout(() => setSessionId(sessionDraft.trim()), 300);
    return () => window.clearTimeout(timer);
  }, [sessionDraft]);

  const queryFor = useCallback(
    (cursor: string | null): AuditQuery => {
      const query: AuditQuery = { limit: PAGE_SIZE };
      if (kind) query.kind = kind;
      if (outcome) query.outcome = outcome;
      if (hostId) query.hostId = hostId;
      if (sessionId) query.sessionId = sessionId;
      if (from) query.from = new Date(from).toISOString();
      if (to) query.to = new Date(to).toISOString();
      if (cursor) query.cursor = cursor;
      return query;
    },
    [kind, outcome, hostId, sessionId, from, to],
  );

  const loadFirst = useCallback(async () => {
    if (!client) return;
    const token = ++requestToken.current;
    setLoading("initial");
    setError(null);
    try {
      const page = await client.commands.auditList(queryFor(null));
      if (token !== requestToken.current) return;
      setEntries(page.entries);
      setNextCursor(page.nextCursor);
    } catch (reason) {
      if (token !== requestToken.current) return;
      setError(toErrorView(reason));
      setEntries([]);
      setNextCursor(null);
    } finally {
      if (token === requestToken.current) setLoading(null);
    }
  }, [client, queryFor]);

  const loadMore = useCallback(async () => {
    if (!client || !nextCursor) return;
    const token = ++requestToken.current;
    setLoading("more");
    setError(null);
    try {
      const page = await client.commands.auditList(queryFor(nextCursor));
      if (token !== requestToken.current) return;
      setEntries((current) => [...current, ...page.entries]);
      setNextCursor(page.nextCursor);
    } catch (reason) {
      if (token !== requestToken.current) return;
      setError(toErrorView(reason));
    } finally {
      if (token === requestToken.current) setLoading(null);
    }
  }, [client, nextCursor, queryFor]);

  const verifyChain = useCallback(async () => {
    if (!client) return;
    setVerifying(true);
    setError(null);
    try {
      setVerification(await client.commands.auditVerify());
    } catch (reason) {
      setError(toErrorView(reason));
      setVerification(null);
    } finally {
      setVerifying(false);
    }
  }, [client]);

  useEffect(() => {
    if (!runtime) void initialize();
  }, [runtime, initialize]);

  useEffect(() => {
    if (client) void loadFirst();
  }, [client, loadFirst]);

  // New rows only carry ids, so the list is re-read instead of patched locally.
  useEffect(() => {
    if (!client) return;
    let active = true;
    let stop: (() => void) | null = null;
    void client.events.auditAppended
      .listen(() => {
        if (active) void loadFirst();
      })
      .then((unlisten) => {
        if (active) stop = unlisten;
        else unlisten();
      })
      .catch(() => {
        // A runtime without the event feed still refreshes on demand.
      });
    return () => {
      active = false;
      stop?.();
    };
  }, [client, loadFirst]);

  const resetFilters = () => {
    setKind("");
    setOutcome("");
    setHostId("");
    setSessionDraft("");
    setSessionId("");
    setFrom("");
    setTo("");
  };

  const filtersActive = Boolean(kind || outcome || hostId || sessionDraft.trim() || from || to);

  if (runtimeStatus === "error" && runtimeError) {
    return (
      <section className="audit-page">
        <section className="panel error-panel" role="alert">
          <p className="panel-eyebrow">运行时不可用</p>
          <h2>{runtimeError.title}</h2>
          <p>{runtimeError.recovery}</p>
        </section>
      </section>
    );
  }

  return (
    <section className="audit-page">
      <header className="page-header">
        <div>
          <p className="page-eyebrow">只读审计 · 哈希链</p>
          <h1>审计日志</h1>
          <p className="page-description">
            只追加、不可编辑。命令只显示脱敏文本，原始命令以 AES-256-GCM 密文保存；
            哈希链校验由后端完成，这里只展示结果。
          </p>
        </div>
        <button
          type="button"
          className="primary-button page-action"
          disabled={verifying || loading !== null || !client}
          onClick={() => void verifyChain()}
        >
          {verifying ? "校验中…" : "校验哈希链"}
        </button>
      </header>

      {verification && (
        <section
          className={`audit-verify ${verification.valid ? "audit-verify-ok" : "audit-verify-bad"}`}
          role="status"
        >
          <h2>{verification.valid ? "哈希链完整" : "哈希链校验未通过"}</h2>
          <p>
            已校验 {verification.checkedEntries} 条
            {verification.firstBrokenSeq !== null && ` · 首个断链序号 ${verification.firstBrokenSeq}`}
            {!verification.keyAvailable && " · 审计密钥不可用，无法验证 HMAC"}
          </p>
          <p className="audit-verify-note">
            {verification.valid
              ? "链路、命令密文与锚点一致。"
              : "记录仍只读可见，但不要据此认为审计完整；不会提供重建哈希链的功能。"}
          </p>
        </section>
      )}

      {error && (
        <section className="panel error-panel" role="alert">
          <p className="panel-eyebrow">审计读取失败</p>
          <h2>{error.title}</h2>
          <p>{error.recovery}</p>
          <p className="panel-error-code">错误码：{error.code}</p>
          <button type="button" className="ghost-button small" onClick={() => void loadFirst()}>
            重新读取
          </button>
        </section>
      )}

      <div className="audit-toolbar">
        <label className="audit-filter">
          <span>类型</span>
          <select
            aria-label="按类型筛选"
            value={kind}
            onChange={(event) => setKind(event.target.value as AuditKind | "")}
          >
            <option value="">全部</option>
            {(Object.keys(KIND_LABEL) as AuditKind[]).map((value) => (
              <option key={value} value={value}>
                {KIND_LABEL[value]}
              </option>
            ))}
          </select>
        </label>
        <label className="audit-filter">
          <span>决策</span>
          <select
            aria-label="按决策筛选"
            value={outcome}
            onChange={(event) => setOutcome(event.target.value as AuditOutcome | "")}
          >
            <option value="">全部</option>
            {(Object.keys(OUTCOME_LABEL) as AuditOutcome[]).map((value) => (
              <option key={value} value={value}>
                {OUTCOME_LABEL[value]}
              </option>
            ))}
          </select>
        </label>
        <label className="audit-filter">
          <span>主机</span>
          <select
            aria-label="按主机筛选"
            value={hostId}
            onChange={(event) => setHostId(event.target.value)}
            disabled={hosts.length === 0}
          >
            <option value="">全部</option>
            {hosts.map((host) => (
              <option key={host.hostId} value={host.hostId}>
                {host.label}
              </option>
            ))}
          </select>
        </label>
        <label className="audit-filter">
          <span>会话</span>
          <input
            type="search"
            aria-label="按会话筛选"
            value={sessionDraft}
            onChange={(event) => setSessionDraft(event.target.value)}
            placeholder="会话 ID"
            autoComplete="off"
            spellCheck={false}
          />
        </label>
        <label className="audit-filter">
          <span>从</span>
          <input
            type="datetime-local"
            aria-label="起始时间"
            value={from}
            onChange={(event) => setFrom(event.target.value)}
          />
        </label>
        <label className="audit-filter">
          <span>到</span>
          <input
            type="datetime-local"
            aria-label="结束时间"
            value={to}
            onChange={(event) => setTo(event.target.value)}
          />
        </label>
        {(kind || outcome || hostId || sessionDraft || from || to) && (
          <button
            type="button"
            className="ghost-button small"
            disabled={loading !== null}
            onClick={resetFilters}
          >
            重置筛选
          </button>
        )}
        <button
          type="button"
          className="ghost-button small"
          disabled={loading !== null || !client}
          onClick={() => void loadFirst()}
        >
          刷新
        </button>
        <span className="audit-count">{loading === "initial" ? "读取中…" : `${entries.length} 条`}</span>
      </div>

      <div className={`audit-split${selected ? " audit-split-with-detail" : ""}`}>
        {/*
          A failed read must not fall through to the empty state: "no records" and
          "the store is unavailable" are different claims.
        */}
        {error ? null : loading === "initial" && entries.length === 0 ? (
          <section className="panel loading-panel" aria-busy="true" aria-live="polite">
            <span className="panel-spinner" aria-hidden="true" />
            <div>
              <h2>加载中</h2>
              <p>正在读取审计记录。</p>
            </div>
          </section>
        ) : entries.length === 0 ? (
          <section className="panel audit-empty">
            <h2>{filtersActive ? "没有匹配的审计记录" : "暂无审计记录"}</h2>
            {filtersActive ? (
              <>
                <p>当前筛选条件下没有记录。审计记录仍保存在后端；清空筛选即可重新查看。</p>
                <button type="button" className="ghost-button small" onClick={resetFilters}>
                  清空筛选
                </button>
              </>
            ) : (
              <p>
                建立一次 SSH 会话会写入 `connection` 记录；AI 提议、审批和执行也会分别写入只读记录。
                空列表只表示后端没有返回记录，不代表审计已验证。
              </p>
            )}
          </section>
        ) : (
          <ul className="audit-list">
            {entries.map((entry) => (
              <li key={entry.entryId}>
                <button
                  type="button"
                  className="audit-row"
                  aria-current={selected?.entryId === entry.entryId ? "true" : undefined}
                  onClick={() => setSelected(entry)}
                >
                  <span className="audit-seq">#{entry.seq}</span>
                  <span className="audit-row-main">
                    <span className="audit-row-title">
                      {KIND_LABEL[entry.kind]} · {OUTCOME_LABEL[entry.outcome]}
                    </span>
                    <span className="audit-meta">
                      {new Date(entry.at).toLocaleString()} · {ACTOR_LABEL[entry.actor]}
                      {entry.hostId && ` · 主机 ${entry.hostId.slice(0, 8)}…`}
                    </span>
                    {entry.command && <span className="audit-command-preview">{entry.command}</span>}
                  </span>
                  <span className="audit-hash">{entry.hash.slice(0, 12)}…</span>
                </button>
              </li>
            ))}
          </ul>
        )}

        {nextCursor && (
          <div className="audit-more">
            <button
              type="button"
              className="ghost-button small"
              disabled={loading !== null}
              onClick={() => void loadMore()}
            >
              {loading === "more" ? "加载中…" : "加载更多"}
            </button>
          </div>
        )}

        {selected && (
          <aside className="panel audit-detail" aria-label="审计记录详情">
            <header>
              <div>
                <p className="panel-eyebrow">审计记录 #{selected.seq}</p>
                <h2>
                  {KIND_LABEL[selected.kind]} · {OUTCOME_LABEL[selected.outcome]}
                </h2>
              </div>
              <button type="button" className="quiet-button small" onClick={() => setSelected(null)}>
                关闭
              </button>
            </header>

            <dl className="audit-facts">
              <div>
                <dt>时间</dt>
                <dd className="mono">{selected.at}</dd>
              </div>
              <div>
                <dt>操作者</dt>
                <dd>{ACTOR_LABEL[selected.actor]}</dd>
              </div>
              <div>
                <dt>主机</dt>
                <dd className="mono">{selected.hostId ?? "—"}</dd>
              </div>
              <div>
                <dt>会话</dt>
                <dd className="mono">{selected.sessionId ?? "—"}</dd>
              </div>
              <div>
                <dt>提议</dt>
                <dd className="mono">{selected.proposalId ?? "—"}</dd>
              </div>
              <div>
                <dt>风险</dt>
                <dd>{selected.riskLevel ?? "—"}</dd>
              </div>
              <div>
                <dt>决策</dt>
                <dd>{selected.decision ? DECISION_LABEL[selected.decision] : "—"}</dd>
              </div>
              <div>
                <dt>确认方式</dt>
                <dd>{selected.confirmedBy ?? "—"}</dd>
              </div>
            </dl>

            <section className="audit-command">
              <h3>脱敏命令</h3>
              {selected.command ? (
                <pre>{selected.command}</pre>
              ) : (
                <p>该记录没有命令内容。</p>
              )}
              {selected.commandHash && (
                <p className="audit-mono-line">命令哈希 {selected.commandHash}</p>
              )}
            </section>

            <section className="audit-chain">
              <h3>哈希链</h3>
              <p className="audit-mono-line">版本 {selected.hashVersion}</p>
              <p className="audit-mono-line">上一条 {selected.prevHash}</p>
              <p className="audit-mono-line">本条 {selected.hash}</p>
            </section>
          </aside>
        )}
      </div>
    </section>
  );
}
