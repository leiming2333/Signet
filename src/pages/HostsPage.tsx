import { useCallback, useEffect, useRef, useState } from "react";

import type {
  HostDetail,
  HostInput,
  HostSummary,
  SshConfigImportEntry,
  SshConfigImportPreview,
} from "../bindings";
import ConfirmDialog from "../components/common/ConfirmDialog";
import Icon from "../components/common/Icon";
import HostCard from "../components/hosts/HostCard";
import HostFormDialog from "../components/hosts/HostFormDialog";
import SshConfigImportDialog, {
  type SshImportReport,
} from "../components/hosts/SshConfigImportDialog";
import { toErrorView, type ErrorView } from "../lib/errors";
import { redactForDisplay } from "../lib/redaction";
import { useHostsStore } from "../stores/hosts";
import { useRuntimeStore } from "../stores/runtime";

function LoadingPanel({ text }: { text: string }) {
  return (
    <section className="panel loading-panel" aria-busy="true" aria-live="polite">
      <span className="panel-spinner" aria-hidden="true" />
      <div>
        <h2>加载中</h2>
        <p>{text}</p>
      </div>
    </section>
  );
}

function ErrorPanel({ error, onRetry, retryLabel }: { error: ErrorView; onRetry: () => void; retryLabel: string }) {
  return (
    <section className="panel error-panel" role="alert">
      <Icon name="alert" size={18} className="panel-state-icon" />
      <div>
        <p className="panel-eyebrow">操作未完成</p>
        <h2>{error.title}</h2>
        <p>{error.recovery}</p>
        <p className="panel-error-code">错误码：{error.code}</p>
        <button type="button" className="ghost-button small" onClick={onRetry}>
          {retryLabel}
        </button>
      </div>
    </section>
  );
}

/**
 * Host metadata management only. Credentials, connect, terminal and approvals
 * are separate modules; nothing here executes a command or stores a secret.
 */
export default function HostsPage({ onOpenWorkspace }: { onOpenWorkspace: (host: HostSummary) => void }) {
  const runtimeStatus = useRuntimeStore((state) => state.status);
  const runtime = useRuntimeStore((state) => state.runtime);
  const runtimeError = useRuntimeStore((state) => state.error);
  const initialize = useRuntimeStore((state) => state.initialize);

  const status = useHostsStore((state) => state.status);
  const hosts = useHostsStore((state) => state.hosts);
  const error = useHostsStore((state) => state.error);
  const mutation = useHostsStore((state) => state.mutation);
  const load = useHostsStore((state) => state.load);
  const create = useHostsStore((state) => state.create);
  const update = useHostsStore((state) => state.update);
  const remove = useHostsStore((state) => state.remove);
  const clearCredential = useHostsStore((state) => state.clearCredential);
  const closeSession = useHostsStore((state) => state.closeSession);
  const loadDetail = useHostsStore((state) => state.loadDetail);
  const clearError = useHostsStore((state) => state.clearError);

  const [editor, setEditor] = useState<{ host: HostDetail | null } | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<HostSummary | null>(null);
  const [clearTarget, setClearTarget] = useState<HostSummary | null>(null);
  const [closeTarget, setCloseTarget] = useState<HostSummary | null>(null);
  const [detailHostId, setDetailHostId] = useState<string | null>(null);
  const [query, setQuery] = useState("");

  /** v2.1: read-only preview of `~/.ssh/config`; importing still uses hostsCreate. */
  const [importOpen, setImportOpen] = useState(false);
  const [importLoading, setImportLoading] = useState(false);
  const [importError, setImportError] = useState<ErrorView | null>(null);
  const [importPreview, setImportPreview] = useState<SshConfigImportPreview | null>(null);
  const [importing, setImporting] = useState(false);
  const [importReport, setImportReport] = useState<SshImportReport | null>(null);
  const importToken = useRef(0);

  const loadImportPreview = useCallback(async () => {
    const client = runtime?.client;
    if (!client) return;
    const token = ++importToken.current;
    setImportLoading(true);
    setImportError(null);
    try {
      const preview = await client.commands.hostsImportSshConfig();
      if (token !== importToken.current) return;
      setImportPreview(preview);
    } catch (reason) {
      if (token !== importToken.current) return;
      setImportPreview(null);
      setImportError(toErrorView(reason));
    } finally {
      if (token === importToken.current) setImportLoading(false);
    }
  }, [runtime]);

  const openImport = () => {
    clearError();
    setImportOpen(true);
    setImportPreview(null);
    setImportError(null);
    setImportReport(null);
    void loadImportPreview();
  };

  const closeImport = () => {
    importToken.current += 1;
    setImportOpen(false);
    setImportPreview(null);
    setImportError(null);
    setImportReport(null);
  };

  /**
   * Imports one selected candidate at a time through the existing `hostsCreate`
   * command: the backend keeps ownership of label conflicts, validation and the
   * no-credential rule. A failure is recorded per entry and does not stop the
   * rest; the preview is refreshed afterwards so remaining entries reflect the
   * new labels and existing hosts.
   */
  const runImport = async (entries: SshConfigImportEntry[]) => {
    if (!runtime || importing || entries.length === 0) return;
    setImporting(true);
    setImportError(null);
    const imported: string[] = [];
    const failed: SshImportReport["failed"] = [];
    try {
      for (const entry of entries) {
        if (entry.username === null || entry.existingHostId !== null) continue;
        const input: HostInput = {
          label: entry.suggestedLabel,
          host: entry.host,
          port: entry.port,
          username: entry.username,
          authKind: entry.authKind,
          keyPath: entry.authKind === "privateKey" ? entry.keyPath : null,
        };
        try {
          const created = await create(input);
          if (created) imported.push(entry.suggestedLabel);
          else failed.push({
            label: entry.suggestedLabel,
            error: useHostsStore.getState().error ?? toErrorView(null),
          });
        } catch (reason) {
          failed.push({ label: entry.suggestedLabel, error: toErrorView(reason) });
        }
      }
      setImportReport({ imported, failed });
      if (imported.length > 0) await loadImportPreview();
      if (failed.length > 0) clearError();
    } finally {
      setImporting(false);
    }
  };

  useEffect(() => {
    if (runtime) void load();
  }, [runtime, load]);

  // HOST-01: the card state follows `session-status` instead of only refreshing
  // on mount. The listener is page-scoped and removed on unmount.
  useEffect(() => {
    const client = runtime?.client;
    if (!client) return;
    let active = true;
    let stop: (() => void) | null = null;
    void client.events.sessionStatus
      .listen((event) => {
        if (active) useHostsStore.getState().applySessionStatus(event);
      })
      .then((unlisten) => {
        if (active) stop = unlisten;
        else unlisten();
      })
      .catch(() => {
        // Without the feed the list still refreshes on mount and after mutations.
      });
    return () => {
      active = false;
      stop?.();
    };
  }, [runtime]);

  const runtimeReady = runtimeStatus === "ready" && runtime !== null;
  const busy = mutation !== null;
  const connectedCount = hosts.filter((host) => host.connection.state === "connected").length;
  const configuredCount = hosts.filter((host) => host.credential.configured).length;
  const normalizedQuery = query.trim().toLowerCase();
  const filteredHosts = normalizedQuery
    ? hosts.filter((host) =>
        [host.label, host.host, host.username].some((value) => value.toLowerCase().includes(normalizedQuery)))
    : hosts;

  const openCreate = () => {
    clearError();
    setEditor({ host: null });
  };

  const openEdit = async (host: HostSummary) => {
    clearError();
    setDetailHostId(host.hostId);
    const detail = await loadDetail(host.hostId);
    setDetailHostId(null);
    if (detail) setEditor({ host: detail });
  };

  const submitEditor = async (input: HostInput): Promise<boolean> => {
    const ok = editor?.host ? await update(editor.host.hostId, input) : await create(input);
    if (ok) {
      setEditor(null);
      clearError();
    }
    return ok;
  };

  /**
   * Contract v1.6: the backend returns a path string only. A cancelled picker
   * resolves to `null`; a picker that cannot open rejects and the dialog keeps
   * manual entry available.
   */
  const pickKeyFile = async (): Promise<string | null> => {
    const client = runtime?.client;
    if (!client) return null;
    return client.commands.hostsPickKeyFile();
  };

  const confirmDelete = async () => {
    if (!deleteTarget) return;
    const ok = await remove(deleteTarget.hostId);
    if (ok) {
      setDeleteTarget(null);
      clearError();
    }
  };

  const confirmClear = async () => {
    if (!clearTarget) return;
    const ok = await clearCredential(clearTarget.hostId);
    if (ok) {
      setClearTarget(null);
      clearError();
    }
  };

  const confirmClose = async () => {
    if (!closeTarget) return;
    // Re-read the live session id: the dialog must never close a stale session
    // that was already replaced while the confirmation was open.
    const host = useHostsStore.getState().hosts.find((item) => item.hostId === closeTarget.hostId);
    const sessionId = host?.connection.sessionId;
    if (!sessionId) {
      setCloseTarget(null);
      return;
    }
    const ok = await closeSession(host.hostId, sessionId);
    if (ok) {
      setCloseTarget(null);
      clearError();
    }
  };

  if (runtimeStatus === "idle" || runtimeStatus === "loading") {
    return <LoadingPanel text="正在初始化运行时。Mock 模式不会执行真实命令。" />;
  }

  if (runtimeStatus === "error" || !runtime) {
    return runtimeError ? (
      <ErrorPanel error={runtimeError} onRetry={() => void initialize()} retryLabel="重试初始化" />
    ) : (
      <LoadingPanel text="正在初始化运行时。" />
    );
  }

  return (
    <section className="hosts-page">
      <header className="page-header">
        <div className="page-header-copy">
          <p className="page-eyebrow">连接资产</p>
          <h1>主机</h1>
          <p className="page-description">
            管理连接元数据。密码、私钥内容和口令在连接时输入，默认仅本次；可在连接时显式保存到系统钥匙串，或在主机卡片清除。
          </p>
        </div>
        <div className="page-header-actions">
          <span className="page-safety-pill">
            <span aria-hidden="true">●</span> 本地优先 · 安全边界已启用
          </span>
          <button
            type="button"
            className="ghost-button page-action"
            disabled={!runtimeReady || busy || status === "loading" || importing}
            onClick={openImport}
          >
            <Icon name="import" size={14} />
            从 SSH 配置导入
          </button>
          <button type="button" className="primary-button page-action" disabled={!runtimeReady || busy || status === "loading"} onClick={openCreate}>
            <Icon name="plus" size={14} />
            添加主机
          </button>
        </div>
      </header>

      <section className="hosts-overview" aria-label="主机概览">
        <div className="overview-card overview-card-primary">
          <span className="overview-label">连接资产</span>
          <strong>{hosts.length.toString().padStart(2, "0")}</strong>
          <span className="overview-note">已登记主机</span>
        </div>
        <div className="overview-card">
          <span className="overview-label">活动会话</span>
          <strong>{connectedCount.toString().padStart(2, "0")}</strong>
          <span className="overview-note">当前在线</span>
        </div>
        <div className="overview-card">
          <span className="overview-label">凭据状态</span>
          <strong>{configuredCount.toString().padStart(2, "0")}</strong>
          <span className="overview-note">已配置 · 仍不显示秘密</span>
        </div>
      </section>

      {status === "error" && hosts.length === 0 && error && (
        <ErrorPanel error={error} onRetry={() => void load()} retryLabel="重新读取" />
      )}

      {error && !(status === "error" && hosts.length === 0) && (
        <div className="alert error hosts-alert" role="alert">
          <strong>{error.title}</strong>
          <p>{error.recovery}</p>
          <p className="panel-error-code">错误码：{error.code}</p>
        </div>
      )}

      {(status === "idle" || status === "loading") && hosts.length === 0 && (
        <LoadingPanel text="正在读取主机列表…" />
      )}

      {status === "ready" && hosts.length === 0 && (
        <section className="panel empty-panel">
          <div className="empty-panel-mark" aria-hidden="true">
            &gt;_
          </div>
          <h2>还没有主机</h2>
          <p>添加第一台主机，只保存名称、地址、端口和认证方式。不会在这里收集任何秘密。</p>
          <button type="button" className="primary-button page-action" disabled={busy} onClick={openCreate}>
            <Icon name="plus" size={14} />
            添加第一台主机
          </button>
        </section>
      )}

      {hosts.length > 0 && (
        <>
          <div className="collection-heading">
            <div>
              <span className="collection-kicker">主机目录</span>
              <h2>你的连接</h2>
            </div>
            <span className="collection-count">
              {normalizedQuery ? `${filteredHosts.length} / ${hosts.length} 台主机` : `${hosts.length} 台主机`}
            </span>
          </div>

          <label className="field hosts-search">
            <span>搜索主机</span>
            <span className="search-input">
              <Icon name="search" size={14} className="search-input-icon" />
              <input
                type="search"
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                placeholder="按名称、地址或用户名筛选"
                autoComplete="off"
                spellCheck={false}
              />
            </span>
          </label>

          {filteredHosts.length === 0 ? (
            <section className="panel empty-panel">
              <h2>没有匹配的主机</h2>
              <p>没有名称、地址或用户名包含「{query.trim()}」的主机。搜索只在本页过滤，不会连接或读取远端。</p>
              <button type="button" className="ghost-button" onClick={() => setQuery("")}>
                清除搜索
              </button>
            </section>
          ) : (
            <ul className="host-list">
              {filteredHosts.map((host) => (
                <li key={host.hostId}>
                  <HostCard
                    host={host}
                    busy={busy}
                    loadingDetail={detailHostId === host.hostId}
                    onEdit={() => void openEdit(host)}
                    onConnect={() => onOpenWorkspace(host)}
                    onDelete={() => {
                      clearError();
                      setDeleteTarget(host);
                    }}
                    onClearCredential={() => {
                      clearError();
                      setClearTarget(host);
                    }}
                    onCloseSession={() => {
                      clearError();
                      setCloseTarget(host);
                    }}
                  />
                </li>
              ))}
            </ul>
          )}

          <aside className="security-callout">
            <span className="security-callout-icon" aria-hidden="true">
              <Icon name="shield" size={13} />
            </span>
            <div>
              <strong>凭据与终端保持隔离</strong>
              <p>密码、私钥口令和终端原文只在连接工作区短暂存在，不会写入主机列表或本地存储。</p>
            </div>
          </aside>
          <p className="hosts-footnote">
            点「连接」进入工作区。建立会话前会先要求确认主机指纹；凭据在工作区输入，不在本页收集；已保存的凭据可从卡片清除。已连接的会话可从卡片断开，断开会让该主机的终端失效。
          </p>
        </>
      )}

      {editor && (
        <HostFormDialog
          key={editor.host?.hostId ?? "new-host"}
          initial={editor.host}
          busy={busy}
          error={error}
          onSubmit={submitEditor}
          onPickKeyFile={pickKeyFile}
          onCancel={() => {
            setEditor(null);
            clearError();
          }}
        />
      )}

      {importOpen && (
        <SshConfigImportDialog
          preview={importPreview}
          loading={importLoading}
          error={importError}
          importing={importing}
          report={importReport}
          onRetry={() => void loadImportPreview()}
          onClose={closeImport}
          onImport={(entries) => void runImport(entries)}
        />
      )}

      {deleteTarget && (
        <ConfirmDialog
          title="删除主机"
          description="删除后需要重新添加并再次确认主机指纹。若仍有活动会话，后端会拒绝删除；本页不提供强制删除。"
          confirmLabel="删除主机"
          busy={busy}
          error={error}
          onConfirm={() => void confirmDelete()}
          onCancel={() => {
            setDeleteTarget(null);
            clearError();
          }}
        >
          <p className="dialog-target">
            {redactForDisplay(deleteTarget.label)} · {redactForDisplay(deleteTarget.username)}@{redactForDisplay(deleteTarget.host)}:{deleteTarget.port}
          </p>
        </ConfirmDialog>
      )}

      {clearTarget && (
        <ConfirmDialog
          title="清除已保存凭据"
          description="将从内存和系统钥匙串中删除该主机的密码或私钥口令。下次连接需要重新输入；主机、指纹和审计记录不受影响。"
          confirmLabel="清除凭据"
          busy={busy}
          error={error}
          onConfirm={() => void confirmClear()}
          onCancel={() => {
            setClearTarget(null);
            clearError();
          }}
        >
          <p className="dialog-target">
            {redactForDisplay(clearTarget.label)} · {redactForDisplay(clearTarget.username)}@{redactForDisplay(clearTarget.host)}:{clearTarget.port}
          </p>
        </ConfirmDialog>
      )}

      {closeTarget && (
        <ConfirmDialog
          title="关闭会话"
          description="将关闭该主机的后端 SSH 会话和终端，终端中的未保存输出会丢失。主机、指纹、已保存凭据和审计记录不受影响；需要时可重新连接。"
          confirmLabel="关闭会话"
          busy={busy}
          error={error}
          onConfirm={() => void confirmClose()}
          onCancel={() => {
            setCloseTarget(null);
            clearError();
          }}
        >
          <p className="dialog-target">
            {redactForDisplay(closeTarget.label)} · {redactForDisplay(closeTarget.username)}@{redactForDisplay(closeTarget.host)}:{closeTarget.port}
          </p>
        </ConfirmDialog>
      )}
    </section>
  );
}
