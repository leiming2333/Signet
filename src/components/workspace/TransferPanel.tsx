import { useEffect, useState } from "react";

import Icon from "../common/Icon";
import RemoteTree, { type TreeState } from "./RemoteTree";
import type {
  DownloadInfo,
  DownloadOutcome,
  LocalFileSelection,
  LocalSaveSelection,
  RemoteDirEntry,
  RemoteDirListing,
  UploadInfo,
  UploadOutcome,
} from "../../bindings";
import type { ErrorView } from "../../lib/errors";

export type UploadSection = {
  phase: "idle" | "picking" | "ready" | "uploading" | "done";
  selection: LocalFileSelection | null;
  info: UploadInfo | null;
  remotePath: string;
  overwrite: boolean;
  transferredBytes: number;
  percent: number;
  outcome: UploadOutcome | null;
  error: ErrorView | null;
  canPick: boolean;
  canStart: boolean;
  onPick: () => void;
  onRemotePathChange: (value: string) => void;
  onOverwriteChange: (value: boolean) => void;
  onStart: () => void;
  onCancel: () => void;
};

export type BrowseSection = {
  path: string;
  listing: RemoteDirListing | null;
  loading: boolean;
  error: ErrorView | null;
  canBrowse: boolean;
  onPathChange: (value: string) => void;
  onSubmit: () => void;
  onRefresh: () => void;
  onParent: () => void;
  onOpenEntry: (entry: RemoteDirEntry) => void;
  onDownload: (entry: RemoteDirEntry) => void;
  /** Lazily expanded tree over the same remote paths. */
  tree: TreeState;
  onOpenTree: (path: string) => void;
  onToggleTree: (path: string) => void;
  onRefreshTree: (path: string) => void;
  /**
   * Opens a directory in the flat list and switches to it. Used by the tree's
   * "打开" action: a tree row cannot show a full listing, so the flat view is
   * still the place to inspect one directory in detail.
   */
  onOpenInList: (path: string) => void;
};

export type DownloadSection = {
  phase: "idle" | "saving" | "downloading" | "done";
  save: LocalSaveSelection | null;
  info: DownloadInfo | null;
  path: string;
  totalBytes: number;
  transferredBytes: number;
  percent: number;
  outcome: DownloadOutcome | null;
  error: ErrorView | null;
  canDownload: boolean;
  onCancel: () => void;
};

type Props = {
  /** False when no session is connected: the panel explains instead of faking. */
  connected: boolean;
  busy: boolean;
  upload: UploadSection;
  browse: BrowseSection;
  download: DownloadSection;
};

type Outcome = UploadOutcome | DownloadOutcome;

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
}

const OUTCOME_LABEL: Record<Outcome, string> = {
  completed: "已完成",
  cancelled: "已取消",
  failed: "失败",
};

/**
 * Presentational file panel (`contract.md` §6.7, §6.8).
 *
 * Two tabs share one drawer: the remote browser/download tab and the upload
 * form. It never calls the runtime and never touches a channel: the container
 * (`WorkspacePanel` via `useTransfer`) owns all of that. Rendered text is plain
 * — no `innerHTML`, no links, no images. Local paths never reach this component;
 * the pickers only hand back opaque tokens.
 */
export default function TransferPanel({ connected, busy, upload, browse, download }: Props) {
  const [tab, setTab] = useState<"browse" | "upload">("browse");
  /**
   * Flat list vs tree over the same remote paths.
   *
   * The list stays the default because it is the fastest way to answer "what is
   * in this one directory"; the tree answers "what is the shape of this
   * subtree". Both read the same command, so switching never refetches what is
   * already on screen.
   */
  const [browseView, setBrowseView] = useState<"list" | "tree">("list");

  /**
   * The tree is per-session: disconnect and reconnect wipe it in the hook, but
   * this component keeps its own view choice. Without this, a reconnect leaves
   * the pane showing "尚未打开目录树" while the user still believes they are in
   * the tree they were just looking at. Re-open it at the current path instead.
   *
   * Dependencies are the individual values, not the `browse` object: that object
   * is rebuilt on every render and would make this effect fire in a loop.
   */
  const treeRoot = browse.tree.root;
  const browsePathValue = browse.path;
  const canBrowse = browse.canBrowse;
  const openTree = browse.onOpenTree;
  useEffect(() => {
    if (browseView === "tree" && !treeRoot && canBrowse) {
      openTree(browsePathValue);
    }
  }, [browseView, treeRoot, canBrowse, browsePathValue, openTree]);

  if (!connected) {
    return (
      <div className="transfer-panel" aria-busy={false}>
        <div className="transfer-empty" role="status">
          <h3>文件传输</h3>
          <p>连接到主机后才能浏览远端目录、上传或下载文件。目录浏览与传输都在当前 SSH 会话上打开独立的 SFTP 通道。</p>
        </div>
      </div>
    );
  }

  const uploading = upload.phase === "uploading";
  const total = upload.info?.sizeBytes ?? upload.selection?.sizeBytes ?? 0;
  const downloadActive = download.phase === "saving" || download.phase === "downloading";
  const savedName = download.save?.fileName ?? download.info?.fileName ?? "文件";

  return (
    <div className="transfer-panel" aria-busy={uploading || downloadActive || browse.loading}>
      <div className="transfer-tabs" role="tablist" aria-label="文件传输">
        <button
          type="button"
          role="tab"
          id="transfer-tab-browse"
          aria-selected={tab === "browse"}
          aria-controls="transfer-panel-browse"
          className={tab === "browse" ? "transfer-tab is-active" : "transfer-tab"}
          onClick={() => setTab("browse")}
        >
          <Icon name="folder" size={13} />
          浏览与下载
        </button>
        <button
          type="button"
          role="tab"
          id="transfer-tab-upload"
          aria-selected={tab === "upload"}
          aria-controls="transfer-panel-upload"
          className={tab === "upload" ? "transfer-tab is-active" : "transfer-tab"}
          onClick={() => setTab("upload")}
        >
          <Icon name="arrowUp" size={13} />
          上传
        </button>
      </div>

      {tab === "browse" ? (
        <div
          className="transfer-tab-panel"
          role="tabpanel"
          id="transfer-panel-browse"
          aria-labelledby="transfer-tab-browse"
        >
          <div className="transfer-row">
            <div className="transfer-field">
              <label className="transfer-label" htmlFor="transfer-browse-path">
                远端目录
              </label>
              <input
                id="transfer-browse-path"
                className="transfer-input mono"
                type="text"
                value={browse.path}
                onChange={(event) => browse.onPathChange(event.target.value)}
                placeholder="~ 或 /var/log"
                maxLength={4096}
                disabled={browse.loading}
                aria-invalid={browse.error?.field === "path" || undefined}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    if (browseView === "tree") browse.onOpenTree(browse.path);
                    else browse.onSubmit();
                  }
                }}
              />
            </div>
            {browseView === "tree" ? (
              <button
                type="button"
                className="ghost-button small"
                onClick={() => browse.onOpenTree(browse.path)}
                disabled={!browse.canBrowse || busy}
              >
                打开树
              </button>
            ) : (
              <button
                type="button"
                className="ghost-button small"
                onClick={browse.onSubmit}
                disabled={!browse.canBrowse || busy}
              >
                打开
              </button>
            )}
            <div className="transfer-viewswitch" role="group" aria-label="目录视图">
              <button
                type="button"
                className={browseView === "list" ? "transfer-view is-active" : "transfer-view"}
                aria-pressed={browseView === "list"}
                onClick={() => setBrowseView("list")}
                title="单目录列表"
              >
                列表
              </button>
              <button
                type="button"
                className={browseView === "tree" ? "transfer-view is-active" : "transfer-view"}
                aria-pressed={browseView === "tree"}
                onClick={() => {
                  setBrowseView("tree");
                  // Opening the tree is the user's intent; load the current path
                  // once instead of showing an empty pane.
                  if (!browse.tree.root) browse.onOpenTree(browse.path);
                }}
                title="树形目录"
              >
                树
              </button>
            </div>
            {browseView === "list" && (
              <>
                <button
                  type="button"
                  className="ghost-button small"
                  onClick={browse.onRefresh}
                  disabled={!browse.canBrowse || busy}
                  aria-label="刷新目录"
                  title="刷新目录"
                >
                  <Icon name="refresh" size={13} />
                </button>
                <button
                  type="button"
                  className="ghost-button small"
                  onClick={browse.onParent}
                  disabled={!browse.canBrowse || busy || !browse.listing?.parentPath}
                  aria-label="上一级目录"
                  title="上一级目录"
                >
                  <Icon name="arrowUp" size={13} />
                </button>
              </>
            )}
          </div>

          {download.phase === "saving" && (
            <p className="transfer-note" role="status">
              正在等待选择保存位置…
            </p>
          )}

          {download.phase === "downloading" && (
            <div className="transfer-progress-block">
              <div className="transfer-progress-head">
                <span className="mono">{savedName}</span>
                <span className="transfer-progress-count">
                  {formatBytes(download.transferredBytes)} / {formatBytes(download.totalBytes)} ·{" "}
                  {download.percent}%
                </span>
              </div>
              <progress
                className="transfer-progress"
                value={download.percent}
                max={100}
                aria-label="下载进度"
              />
              <div className="transfer-row transfer-row-actions">
                <span className="transfer-note mono">{download.path}</span>
                <button
                  type="button"
                  className="ghost-button small danger"
                  onClick={download.onCancel}
                >
                  <Icon name="stop" size={13} />
                  取消下载
                </button>
              </div>
              <p className="transfer-note">
                下载先写目标同目录的临时文件，成功后才替换目标；取消或失败不会改动已有文件。
              </p>
            </div>
          )}

          {download.phase === "done" && download.outcome && (
            <p className={`transfer-result transfer-result-${download.outcome}`} role="status">
              {download.outcome === "completed"
                ? `下载完成：${savedName} 已保存到所选位置（${formatBytes(download.transferredBytes)}）。`
                : `下载${OUTCOME_LABEL[download.outcome]}；目标文件未被修改。`}
            </p>
          )}

          {download.error && (
            <div className="alert error transfer-alert" role="alert">
              <strong>{download.error.title}</strong>
              <p>{download.error.recovery}</p>
            </div>
          )}

          {browseView === "tree" ? (
            <RemoteTree
              tree={browse.tree}
              busy={busy}
              canDownload={download.canDownload}
              canBrowse={browse.canBrowse}
              onOpen={(path) => {
                // Inspecting one directory in detail is what the flat list is
                // for, so "打开" switches views instead of leaving the user in a
                // tree that cannot show the full listing.
                browse.onOpenInList(path);
                setBrowseView("list");
              }}
              onToggle={browse.onToggleTree}
              onRefresh={browse.onRefreshTree}
              onDownload={browse.onDownload}
            />
          ) : (
            <>
              {browse.loading && (
                <p className="transfer-note" role="status">
                  正在读取远端目录…
                </p>
              )}

              {!browse.loading && browse.error && (
                <div className="alert error transfer-alert" role="alert">
                  <strong>{browse.error.title}</strong>
                  <p>{browse.error.recovery}</p>
                  <button type="button" className="ghost-button small" onClick={browse.onRefresh}>
                    <Icon name="refresh" size={13} />
                    重试
                  </button>
                </div>
              )}

              {!browse.loading && !browse.error && browse.listing && (
            <>
              {browse.listing.entries.length === 0 ? (
                <p className="transfer-note" role="status">
                  此目录为空。
                </p>
              ) : (
                <ul className="browse-list" aria-label={`${browse.listing.path} 的目录项`}>
                  {browse.listing.entries.map((entry) => {
                    const canFetch =
                      (entry.kind === "file" || entry.kind === "symlink") && download.canDownload;
                    return (
                      <li key={entry.path} className="browse-item">
                        {entry.kind === "directory" ? (
                          <button
                            type="button"
                            className="browse-entry"
                            onClick={() => browse.onOpenEntry(entry)}
                            disabled={!browse.canBrowse}
                          >
                            <Icon name="folder" size={13} />
                            <span className="mono">{entry.name}</span>
                          </button>
                        ) : (
                          <span className="browse-entry">
                            <Icon name={entry.kind === "symlink" ? "link" : "file"} size={13} />
                            <span className="mono">{entry.name}</span>
                          </span>
                        )}
                        <span className="browse-meta">
                          {entry.kind === "directory"
                            ? "目录"
                            : entry.sizeBytes === null
                              ? "—"
                              : formatBytes(entry.sizeBytes)}
                        </span>
                        {entry.kind === "file" || entry.kind === "symlink" ? (
                          <button
                            type="button"
                            className="ghost-button small"
                            onClick={() => browse.onDownload(entry)}
                            disabled={!canFetch || busy}
                            aria-label={`下载 ${entry.name}`}
                          >
                            <Icon name="download" size={13} />
                            下载
                          </button>
                        ) : entry.kind === "other" ? (
                          <span className="browse-meta">不可下载</span>
                        ) : null}
                      </li>
                    );
                  })}
                </ul>
              )}
              {browse.listing.truncated && (
                <p className="transfer-note" role="status">
                  目录项超过上限，仅显示前 2000 项；请缩小目录范围或使用终端。
                </p>
              )}
            </>
              )}

              {!browse.loading && !browse.error && !browse.listing && (
                <p className="transfer-note" role="status">
                  尚未读取目录。输入路径后打开，或直接刷新。
                </p>
              )}
            </>
          )}

          <p className="transfer-note">
            目录浏览只读，不写审计；下载会写一条 fileTransfer 审计。上传与下载共用同一会话槽位，目录浏览不占用。
          </p>
        </div>
      ) : (
        <div
          className="transfer-tab-panel"
          role="tabpanel"
          id="transfer-panel-upload"
          aria-labelledby="transfer-tab-upload"
        >
          <div className="transfer-row">
            <button
              type="button"
              className="ghost-button small"
              onClick={upload.onPick}
              disabled={!upload.canPick || uploading}
            >
              <Icon name="file" size={13} />
              {upload.phase === "picking" ? "正在选择…" : "选择文件"}
            </button>

            <div className="transfer-field">
              <label className="transfer-label" htmlFor="transfer-remote-path">
                远端路径
              </label>
              <input
                id="transfer-remote-path"
                className="transfer-input mono"
                type="text"
                value={upload.remotePath}
                onChange={(event) => upload.onRemotePathChange(event.target.value)}
                placeholder="/var/tmp/app.log 或 ~/uploads/app.log"
                maxLength={4096}
                disabled={uploading}
                aria-invalid={upload.error?.field === "remotePath" || undefined}
              />
            </div>
          </div>

          <div className="transfer-row transfer-row-actions">
            <label className="transfer-check">
              <input
                type="checkbox"
                checked={upload.overwrite}
                onChange={(event) => upload.onOverwriteChange(event.target.checked)}
                disabled={uploading}
              />
              允许覆盖已存在的同名文件
            </label>

            {uploading ? (
              <button
                type="button"
                className="ghost-button small danger"
                onClick={upload.onCancel}
              >
                <Icon name="stop" size={13} />
                取消上传
              </button>
            ) : (
              <button
                type="button"
                className="primary-button small"
                onClick={upload.onStart}
                disabled={!upload.canStart || busy}
              >
                <Icon name="send" size={13} />
                开始上传
              </button>
            )}
          </div>

          {upload.selection && !uploading && upload.phase !== "done" && (
            <p className="transfer-note">
              已选择 <span className="mono">{upload.selection.fileName}</span>（
              {formatBytes(upload.selection.sizeBytes)}）。 绝对路径只保留在后端，界面不会读取文件内容。
            </p>
          )}

          {uploading && (
            <div className="transfer-progress-block">
              <div className="transfer-progress-head">
                <span className="mono">
                  {upload.info?.fileName ?? upload.selection?.fileName ?? "文件"}
                </span>
                <span className="transfer-progress-count">
                  {formatBytes(upload.transferredBytes)} / {formatBytes(total)} · {upload.percent}%
                </span>
              </div>
              <progress
                className="transfer-progress"
                value={upload.percent}
                max={100}
                aria-label="上传进度"
              />
              <p className="transfer-note">
                传输过程中取消会在下一个数据块边界生效，远端已写入的部分不会被自动删除。
              </p>
            </div>
          )}

          {upload.phase === "done" && upload.outcome && (
            <p className={`transfer-result transfer-result-${upload.outcome}`} role="status">
              {upload.outcome === "completed"
                ? `上传完成：${formatBytes(upload.transferredBytes)} 已写入远端。`
                : `上传${OUTCOME_LABEL[upload.outcome]}；远端可能保留不完整文件，请自行确认。`}
            </p>
          )}

          {upload.error && (
            <div className="alert error transfer-alert" role="alert">
              <strong>{upload.error.title}</strong>
              <p>{upload.error.recovery}</p>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
