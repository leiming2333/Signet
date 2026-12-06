import Icon from "../common/Icon";
import type { RemoteDirEntry } from "../../bindings";
import type { ErrorView } from "../../lib/errors";

export type TreeState = {
  /** Absolute path the tree is rooted at; `null` until opened. */
  root: string | null;
  children: Record<string, RemoteDirEntry[]>;
  loading: Record<string, boolean>;
  errors: Record<string, ErrorView | null>;
  expanded: Record<string, boolean>;
};

type Props = {
  tree: TreeState;
  busy: boolean;
  canDownload: boolean;
  canBrowse: boolean;
  onOpen: (path: string) => void;
  onToggle: (path: string) => void;
  onRefresh: (path: string) => void;
  onDownload: (entry: RemoteDirEntry) => void;
};

/** Indentation per depth level, in px. Deep trees stay readable. */
const INDENT_PX = 14;

function formatBytes(bytes: number | null): string {
  if (bytes === null || !Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
}

function formatTime(value: string | null): string {
  if (!value) return "—";
  const parsed = Date.parse(value);
  if (!Number.isFinite(parsed)) return "—";
  // Render in the user's locale but keep it compact; the exact instant is not
  // security relevant, so a short local form is enough for orientation.
  return new Date(parsed).toLocaleString(undefined, {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

const KIND_LABEL: Record<RemoteDirEntry["kind"], string> = {
  directory: "目录",
  file: "文件",
  symlink: "链接",
  other: "其他",
};

function KindIcon({ kind }: { kind: RemoteDirEntry["kind"] }) {
  if (kind === "directory") return <Icon name="folder" size={13} />;
  if (kind === "symlink") return <Icon name="link" size={13} />;
  return <Icon name="file" size={13} />;
}

/**
 * Remote directory tree as a table (`contract.md` §6.8).
 *
 * Presentational only: it never calls the runtime, holds no channel and keeps no
 * copy of server state. The container (`useTransfer`) owns every request.
 *
 * Why a flat render of a recursive structure: the tree is expanded lazily, so a
 * directory's children only exist after the user opens it. Rendering a flat list
 * of visible rows keeps DOM depth bounded even for very deep trees, and gives
 * real table columns (name / kind / size / modified) that a nested `<ul>` cannot
 * align. `role="treegrid"` + `aria-level` exposes the same hierarchy to assistive
 * technology.
 *
 * Paths are rendered as text only: no `innerHTML`, no links, no images.
 */
export default function RemoteTree({
  tree,
  busy,
  canDownload,
  canBrowse,
  onOpen,
  onToggle,
  onRefresh,
  onDownload,
}: Props) {
  if (!tree.root) {
    return (
      <p className="transfer-note" role="status">
        尚未打开目录树。输入远端路径后点「打开树」，或用「列表」逐个目录查看。
      </p>
    );
  }

  const root = tree.root;

  /** Depth-first walk of expanded nodes. */
  const rows: Array<{ entry: RemoteDirEntry; depth: number }> = [];
  const walk = (path: string, depth: number) => {
    const children = tree.children[path];
    if (!children) return;
    for (const entry of children) {
      rows.push({ entry, depth });
      if (entry.kind === "directory" && tree.expanded[entry.path]) {
        walk(entry.path, depth + 1);
      }
    }
  };
  walk(root, 0);

  const rootLoading = Boolean(tree.loading[root]);
  const rootError = tree.errors[root] ?? null;

  return (
    <div className="remote-tree">
      <div className="remote-tree-toolbar">
        <span className="remote-tree-root mono" title={root}>
          {root}
        </span>
        <span className="remote-tree-actions">
          <button
            type="button"
            className="ghost-button small"
            onClick={() => onRefresh(root)}
            disabled={!canBrowse || rootLoading}
            aria-label="刷新根目录"
            title="刷新根目录"
          >
            <Icon name="refresh" size={13} />
          </button>
        </span>
      </div>

      {rootLoading && (
        <p className="transfer-note" role="status">
          正在读取 {root} …
        </p>
      )}

      {!rootLoading && rootError && (
        <div className="alert error transfer-alert" role="alert">
          <strong>{rootError.title}</strong>
          <p>{rootError.recovery}</p>
          <button
            type="button"
            className="ghost-button small"
            onClick={() => onRefresh(root)}
          >
            <Icon name="refresh" size={13} />
            重试
          </button>
        </div>
      )}

      {!rootLoading && !rootError && rows.length === 0 && (
        <p className="transfer-note" role="status">
          此目录为空。
        </p>
      )}

      {rows.length > 0 && (
        <div
          className="remote-tree-grid"
          role="treegrid"
          aria-label={`${root} 的目录树`}
        >
          <div className="remote-tree-head" role="row">
            <span role="columnheader">名称</span>
            <span role="columnheader">类型</span>
            <span role="columnheader" className="remote-tree-num">
              大小
            </span>
            <span role="columnheader">修改时间</span>
            <span role="columnheader" className="remote-tree-op">
              操作
            </span>
          </div>

          {rows.map(({ entry, depth }) => {
            const isDirectory = entry.kind === "directory";
            const expanded = Boolean(tree.expanded[entry.path]);
            const loading = Boolean(tree.loading[entry.path]);
            const error = tree.errors[entry.path] ?? null;
            const canFetch = (entry.kind === "file" || entry.kind === "symlink") && canDownload;

            return (
              <div key={entry.path} className="remote-tree-row-group">
                <div
                  className="remote-tree-row"
                  role="row"
                  aria-level={depth + 1}
                  aria-expanded={isDirectory ? expanded : undefined}
                >
                  <span
                    className="remote-tree-name"
                    role="gridcell"
                    style={{ paddingLeft: depth * INDENT_PX }}
                  >
                    {isDirectory ? (
                      <button
                        type="button"
                        className="remote-tree-toggle"
                        onClick={() => onToggle(entry.path)}
                        disabled={!canBrowse}
                        aria-label={`${expanded ? "折叠" : "展开"} ${entry.name}`}
                      >
                        <Icon
                          name="chevronRight"
                          size={12}
                          className={expanded ? "remote-tree-caret is-open" : "remote-tree-caret"}
                        />
                      </button>
                    ) : (
                      <span className="remote-tree-spacer" aria-hidden="true" />
                    )}
                    <KindIcon kind={entry.kind} />
                    <span className="mono" title={entry.path}>
                      {entry.name}
                    </span>
                  </span>
                  <span className="remote-tree-kind" role="gridcell">
                    {KIND_LABEL[entry.kind]}
                  </span>
                  <span className="remote-tree-num" role="gridcell">
                    {isDirectory ? "—" : formatBytes(entry.sizeBytes)}
                  </span>
                  <span className="remote-tree-time" role="gridcell">
                    {formatTime(entry.modifiedAt)}
                  </span>
                  <span className="remote-tree-op" role="gridcell">
                    {canFetch ? (
                      <button
                        type="button"
                        className="ghost-button small"
                        onClick={() => onDownload(entry)}
                        disabled={busy}
                        aria-label={`下载 ${entry.name}`}
                      >
                        <Icon name="download" size={13} />
                        下载
                      </button>
                    ) : isDirectory ? (
                      <button
                        type="button"
                        className="ghost-button small"
                        onClick={() => onOpen(entry.path)}
                        disabled={!canBrowse}
                        aria-label={`在列表中打开 ${entry.name}`}
                      >
                        打开
                      </button>
                    ) : (
                      <span className="transfer-note">不可下载</span>
                    )}
                  </span>
                </div>

                {isDirectory && expanded && loading && (
                  <p className="remote-tree-branch-note" role="status">
                    正在读取 {entry.name} …
                  </p>
                )}

                {isDirectory && expanded && !loading && error && (
                  <div
                    className="remote-tree-branch-error"
                    role="alert"
                    style={{ paddingLeft: (depth + 1) * INDENT_PX }}
                  >
                    <span>
                      {entry.name}：{error.title}
                    </span>
                    <button
                      type="button"
                      className="ghost-button small"
                      onClick={() => onRefresh(entry.path)}
                    >
                      重试
                    </button>
                  </div>
                )}

                {isDirectory &&
                  expanded &&
                  !loading &&
                  !error &&
                  tree.children[entry.path]?.length === 0 && (
                    <p
                      className="remote-tree-branch-note"
                      role="status"
                      style={{ paddingLeft: (depth + 1) * INDENT_PX }}
                    >
                      空目录
                    </p>
                  )}
              </div>
            );
          })}
        </div>
      )}

      <p className="transfer-note">
        树按需展开：只有点开的目录才会读取，展开失败只影响该分支。目录浏览只读、不写审计、不占用传输槽位。
      </p>
    </div>
  );
}
