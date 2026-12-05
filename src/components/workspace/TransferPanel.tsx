import Icon from "../common/Icon";
import type { LocalFileSelection, UploadInfo, UploadOutcome } from "../../bindings";
import type { ErrorView } from "../../lib/errors";

type Props = {
  /** False when no session is connected: the panel explains instead of faking. */
  connected: boolean;
  busy: boolean;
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

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
}

const OUTCOME_LABEL: Record<UploadOutcome, string> = {
  completed: "已完成",
  cancelled: "已取消",
  failed: "失败",
};

/**
 * Presentational upload panel (`contract.md` §6.7).
 *
 * It never calls the runtime and never touches a channel: the container
 * (`WorkspacePanel` via `useTransfer`) owns all of that. Rendered text is plain
 * — no `innerHTML`, no links, no images.
 */
export default function TransferPanel({
  connected,
  busy,
  phase,
  selection,
  info,
  remotePath,
  overwrite,
  transferredBytes,
  percent,
  outcome,
  error,
  canPick,
  canStart,
  onPick,
  onRemotePathChange,
  onOverwriteChange,
  onStart,
  onCancel,
}: Props) {
  if (!connected) {
    return (
      <div className="transfer-panel" aria-busy={false}>
        <div className="transfer-empty" role="status">
          <h3>文件上传</h3>
          <p>连接到主机后才能上传文件。上传会在当前 SSH 会话上打开独立的 SFTP 通道。</p>
        </div>
      </div>
    );
  }

  const uploading = phase === "uploading";
  const total = info?.sizeBytes ?? selection?.sizeBytes ?? 0;

  return (
    <div className="transfer-panel" aria-busy={uploading || phase === "picking"}>
      <div className="transfer-row">
        <button
          type="button"
          className="ghost-button small"
          onClick={onPick}
          disabled={!canPick || uploading}
        >
          <Icon name="file" size={13} />
          {phase === "picking" ? "正在选择…" : "选择文件"}
        </button>

        <div className="transfer-field">
          <label className="transfer-label" htmlFor="transfer-remote-path">
            远端路径
          </label>
          <input
            id="transfer-remote-path"
            className="transfer-input mono"
            type="text"
            value={remotePath}
            onChange={(event) => onRemotePathChange(event.target.value)}
            placeholder="/var/tmp/app.log 或 ~/uploads/app.log"
            maxLength={4096}
            disabled={uploading}
            aria-invalid={error?.field === "remotePath" || undefined}
          />
        </div>
      </div>

      <div className="transfer-row transfer-row-actions">
        <label className="transfer-check">
          <input
            type="checkbox"
            checked={overwrite}
            onChange={(event) => onOverwriteChange(event.target.checked)}
            disabled={uploading}
          />
          允许覆盖已存在的同名文件
        </label>

        {uploading ? (
          <button type="button" className="ghost-button small danger" onClick={onCancel}>
            <Icon name="stop" size={13} />
            取消上传
          </button>
        ) : (
          <button
            type="button"
            className="primary-button small"
            onClick={onStart}
            disabled={!canStart || busy}
          >
            <Icon name="send" size={13} />
            开始上传
          </button>
        )}
      </div>

      {selection && !uploading && phase !== "done" && (
        <p className="transfer-note">
          已选择 <span className="mono">{selection.fileName}</span>（{formatBytes(selection.sizeBytes)}）。
          绝对路径只保留在后端，界面不会读取文件内容。
        </p>
      )}

      {uploading && (
        <div className="transfer-progress-block">
          <div className="transfer-progress-head">
            <span className="mono">{info?.fileName ?? selection?.fileName ?? "文件"}</span>
            <span className="transfer-progress-count">
              {formatBytes(transferredBytes)} / {formatBytes(total)} · {percent}%
            </span>
          </div>
          <progress
            className="transfer-progress"
            value={percent}
            max={100}
            aria-label="上传进度"
          />
          <p className="transfer-note">
            传输过程中取消会在下一个数据块边界生效，远端已写入的部分不会被自动删除。
          </p>
        </div>
      )}

      {phase === "done" && outcome && (
        <p className={`transfer-result transfer-result-${outcome}`} role="status">
          {outcome === "completed"
            ? `上传完成：${formatBytes(transferredBytes)} 已写入远端。`
            : `上传${OUTCOME_LABEL[outcome]}；远端可能保留不完整文件，请自行确认。`}
        </p>
      )}

      {error && (
        <div className="alert error transfer-alert" role="alert">
          <strong>{error.title}</strong>
          <p>{error.recovery}</p>
        </div>
      )}
    </div>
  );
}
