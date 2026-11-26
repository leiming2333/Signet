import { useEffect, useState } from "react";

import type { HostDetail, HostInput, HostSummary } from "../bindings";
import ConfirmDialog from "../components/common/ConfirmDialog";
import HostCard from "../components/hosts/HostCard";
import HostFormDialog from "../components/hosts/HostFormDialog";
import type { ErrorView } from "../lib/errors";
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
      <p className="panel-eyebrow">操作未完成</p>
      <h2>{error.title}</h2>
      <p>{error.recovery}</p>
      <p className="panel-error-code">错误码：{error.code}</p>
      <button type="button" className="ghost-button small" onClick={onRetry}>
        {retryLabel}
      </button>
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
  const loadDetail = useHostsStore((state) => state.loadDetail);
  const clearError = useHostsStore((state) => state.clearError);

  const [editor, setEditor] = useState<{ host: HostDetail | null } | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<HostSummary | null>(null);
  const [detailHostId, setDetailHostId] = useState<string | null>(null);

  useEffect(() => {
    if (runtime) void load();
  }, [runtime, load]);

  const runtimeReady = runtimeStatus === "ready" && runtime !== null;
  const busy = mutation !== null;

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

  const confirmDelete = async () => {
    if (!deleteTarget) return;
    const ok = await remove(deleteTarget.hostId);
    if (ok) {
      setDeleteTarget(null);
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
        <div>
          <p className="page-eyebrow">连接资产</p>
          <h1>主机</h1>
          <p className="page-description">
            管理连接元数据。密码、私钥内容和口令在连接时一次性输入，不会保存到此页面。
          </p>
        </div>
        <button type="button" className="primary-button page-action" disabled={!runtimeReady || busy || status === "loading"} onClick={openCreate}>
          添加主机
        </button>
      </header>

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
          <div className="empty-panel-mark" aria-hidden="true">&gt;_</div>
          <h2>还没有主机</h2>
          <p>添加第一台主机，只保存名称、地址、端口和认证方式。不会在这里收集任何秘密。</p>
          <button type="button" className="primary-button page-action" disabled={busy} onClick={openCreate}>
            添加第一台主机
          </button>
        </section>
      )}

      {hosts.length > 0 && (
        <>
          <ul className="host-list">
            {hosts.map((host) => (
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
                />
              </li>
            ))}
          </ul>
          <p className="hosts-footnote">
            点「连接」进入工作区。建立会话前会先要求确认主机指纹；凭据在工作区一次性输入，不在本页收集。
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
          onCancel={() => {
            setEditor(null);
            clearError();
          }}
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
    </section>
  );
}
