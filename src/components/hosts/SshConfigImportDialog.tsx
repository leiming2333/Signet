import { useEffect, useId, useRef, useState, type KeyboardEvent, type SyntheticEvent } from "react";

import type {
  SshConfigImportEntry,
  SshConfigImportPreview,
  SshConfigWarning,
} from "../../bindings";
import type { ErrorView } from "../../lib/errors";
import { redactForDisplay } from "../../lib/redaction";
import Icon from "../common/Icon";

export type SshImportFailure = { label: string; error: ErrorView };

export type SshImportReport = {
  imported: string[];
  failed: SshImportFailure[];
};

const warningLabels: Record<SshConfigWarning, string> = {
  missingUserDefaulted: "未配置 User，已使用本机登录名。",
  userUnresolved: "未配置 User，且无法解析本机登录名；不能直接导入。",
  matchIgnored: "配置包含 Match 块；导入只按 Host 计算，结果可能不完整。",
  includeOutsideSshDir: "Include 指向 ~/.ssh 之外，已跳过。",
  includeNotFound: "Include 的文件不存在或不可读，已跳过。",
  includeUnreadable: "Include 的文件读取失败，已跳过。",
  includeUnsupportedPattern: "Include 使用了通配符或 ~user，当前版本不展开。",
  includeDepthExceeded: "Include 嵌套超过深度上限，更深层已跳过。",
  includeLimitExceeded: "Include 文件数量超过上限，其余文件已跳过。",
  multipleIdentityFiles: "配置了多把私钥，只使用第一把。",
  proxyJumpUnsupported: "配置了 ProxyJump / ProxyCommand；导入只保存主机元数据，不保存跳板配置。",
  malformedLine: "该行无法解析，已忽略或使用默认值。",
};

type Props = {
  preview: SshConfigImportPreview | null;
  loading: boolean;
  error: ErrorView | null;
  importing: boolean;
  report: SshImportReport | null;
  onRetry: () => void;
  onClose: () => void;
  onImport: (entries: SshConfigImportEntry[]) => void;
};

/**
 * Read-only preview of `~/.ssh/config` candidates (`contract.md` §6.2, v2.1).
 *
 * The dialog only chooses candidates. Importing still goes through the normal
 * `hosts_create` command one entry at a time, so label conflicts, field
 * validation and credential rules are exactly those of manual host creation.
 * No private-key material or credential is ever part of the preview.
 */
export default function SshConfigImportDialog({
  preview,
  loading,
  error,
  importing,
  report,
  onRetry,
  onClose,
  onImport,
}: Props) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const latest = useRef({ onClose });
  latest.current = { onClose };
  const titleId = useId();
  const descriptionId = useId();

  const [selected, setSelected] = useState<string[]>([]);

  // A new preview (retry or post-import refresh) invalidates the old ticks.
  useEffect(() => {
    setSelected([]);
  }, [preview]);

  useEffect(() => {
    const dialog = dialogRef.current;
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (!dialog) return;
    try {
      dialog.showModal();
      closeRef.current?.focus();
    } catch {
      latest.current.onClose();
    }
    return () => {
      if (dialog.open) dialog.close();
      if (previous?.isConnected) previous.focus();
    };
  }, []);

  const cancel = (event: SyntheticEvent) => {
    event.preventDefault();
    if (!importing) latest.current.onClose();
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDialogElement>) => {
    if (event.key === "Escape") {
      cancel(event);
      return;
    }
    if (event.key !== "Tab") return;
    const controls = [
      ...event.currentTarget.querySelectorAll<HTMLElement>("input:not(:disabled), button:not(:disabled)"),
    ];
    const first = controls[0];
    const last = controls.at(-1);
    if (!first || !last) {
      event.preventDefault();
      return;
    }
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  };

  const entries = preview?.entries ?? [];
  const importable = (entry: SshConfigImportEntry) =>
    entry.username !== null && entry.existingHostId === null;
  const importableEntries = entries.filter(importable);
  const selectedEntries = entries.filter(
    (entry) => importable(entry) && selected.includes(entry.alias),
  );

  const toggle = (alias: string, checked: boolean) => {
    setSelected((current) =>
      checked ? [...current, alias] : current.filter((value) => value !== alias),
    );
  };

  const selectAll = () => setSelected(importableEntries.map((entry) => entry.alias));

  return (
    <dialog
      ref={dialogRef}
      className="ssh-import-dialog"
      aria-modal="true"
      aria-labelledby={titleId}
      aria-describedby={descriptionId}
      onCancel={cancel}
      onKeyDown={onKeyDown}
    >
      <form onSubmit={(event) => event.preventDefault()}>
        <header>
          <p className="dialog-eyebrow">只读预览</p>
          <h2 id={titleId}>从 SSH 配置导入</h2>
          <p id={descriptionId} className="dialog-description">
            读取 <code>~/.ssh/config</code> 中的主机元数据。只回传名称、地址、端口、用户名和私钥路径；
            不读取私钥内容，不建立连接。勾选后逐条通过现有主机创建命令写入，凭据仍需在连接时输入。
          </p>
        </header>

        {loading && (
          <div className="ssh-import-state" role="status" aria-live="polite">
            <span className="panel-spinner" aria-hidden="true" />
            <span>正在读取 SSH 配置…</span>
          </div>
        )}

        {error && !loading && (
          <div className="alert error" role="alert">
            <strong>{error.title}</strong>
            <p>{error.recovery}</p>
            <p className="dialog-error-code">错误码：{error.code}</p>
            <div className="ssh-import-retry">
              <button type="button" className="ghost-button small" disabled={importing} onClick={onRetry}>
                <Icon name="refresh" size={13} />
                重新读取
              </button>
            </div>
          </div>
        )}

        {!loading && !error && preview && !preview.found && (
          <div className="ssh-import-state" role="status">
            <Icon name="file" size={18} />
            <div>
              <strong>没有找到 SSH 配置</strong>
              <p>
                {redactForDisplay(preview.path)} 不存在。可以关闭此窗口后手动添加主机。
              </p>
            </div>
          </div>
        )}

        {!loading && !error && preview && preview.found && (
          <>
            {preview.warnings.length > 0 && (
              <div className="alert" role="note">
                <strong>文件级提示</strong>
                <ul className="ssh-import-warnings">
                  {preview.warnings.map((warning) => (
                    <li key={warning}>{warningLabels[warning]}</li>
                  ))}
                </ul>
              </div>
            )}

            {entries.length === 0 ? (
              <div className="ssh-import-state" role="status">
                <Icon name="file" size={18} />
                <div>
                  <strong>没有可导入的 Host</strong>
                  <p>配置文件里没有不含通配符的 Host 条目。</p>
                </div>
              </div>
            ) : (
              <>
                <div className="ssh-import-summary">
                  <span>
                    共 {entries.length} 条候选，可导入 {importableEntries.length} 条，已选{" "}
                    {selectedEntries.length} 条。
                  </span>
                  <div className="ssh-import-select">
                    <button
                      type="button"
                      className="quiet-button small"
                      disabled={importing || importableEntries.length === 0}
                      onClick={selectAll}
                    >
                      全选可导入
                    </button>
                    <button
                      type="button"
                      className="quiet-button small"
                      disabled={importing || selected.length === 0}
                      onClick={() => setSelected([])}
                    >
                      清空选择
                    </button>
                  </div>
                </div>

                <ul className="ssh-import-list" aria-label="可导入的 SSH 配置">
                  {entries.map((entry) => {
                    const canImport = importable(entry);
                    const checked = canImport && selected.includes(entry.alias);
                    const username = entry.username ?? "未解析";
                    return (
                      <li key={`${entry.alias}:${entry.source}:${entry.line}`} className="ssh-import-entry">
                        <label className="checkbox-row ssh-import-check">
                          <input
                            type="checkbox"
                            checked={checked}
                            disabled={!canImport || importing}
                            aria-label={`选择 ${entry.suggestedLabel}`}
                            onChange={(event) => toggle(entry.alias, event.target.checked)}
                          />
                          <span className="ssh-import-identity">
                            <strong>{redactForDisplay(entry.suggestedLabel)}</strong>
                            <span className="ssh-import-address">
                              {redactForDisplay(username)}@{redactForDisplay(entry.host)}:{entry.port}
                            </span>
                          </span>
                        </label>

                        <dl className="ssh-import-facts">
                          <div>
                            <dt>配置别名</dt>
                            <dd>{redactForDisplay(entry.alias)}</dd>
                          </div>
                          <div>
                            <dt>认证</dt>
                            <dd>
                              <Icon name={entry.authKind === "privateKey" ? "key" : "shield"} size={13} />
                              {entry.authKind === "privateKey" ? "私钥" : "密码"}
                            </dd>
                          </div>
                          <div>
                            <dt>私钥路径</dt>
                            <dd className="mono">
                              {entry.keyPath ? redactForDisplay(entry.keyPath) : "连接时输入密码"}
                            </dd>
                          </div>
                          <div>
                            <dt>来源</dt>
                            <dd className="mono">
                              {redactForDisplay(entry.source)}:{entry.line}
                            </dd>
                          </div>
                        </dl>

                        {entry.existingHostId && (
                          <p className="ssh-import-note">已存在同一主机（地址、端口、用户名相同），不会重复创建。</p>
                        )}
                        {entry.username === null && (
                          <p className="ssh-import-note ssh-import-blocked">
                            缺少用户名，无法导入；请先在配置中补充 User。
                          </p>
                        )}
                        {entry.warnings.length > 0 && (
                          <ul className="ssh-import-warnings">
                            {entry.warnings.map((warning) => (
                              <li key={warning}>{warningLabels[warning]}</li>
                            ))}
                          </ul>
                        )}
                      </li>
                    );
                  })}
                </ul>
              </>
            )}

            {report && (
              <>
                {report.imported.length > 0 && (
                  <div className="alert" role="status">
                    <strong>已导入 {report.imported.length} 台主机</strong>
                    <p>{report.imported.map(redactForDisplay).join("、")}</p>
                  </div>
                )}
                {report.failed.length > 0 && (
                  <div className="alert error" role="alert">
                    <strong>{report.failed.length} 条候选未导入</strong>
                    <ul className="ssh-import-warnings">
                      {report.failed.map((failure, index) => (
                        <li key={`${failure.label}:${index}`}>
                          {redactForDisplay(failure.label)}：{failure.error.title}（错误码：
                          {failure.error.code}）
                        </li>
                      ))}
                    </ul>
                  </div>
                )}
              </>
            )}
          </>
        )}

        <footer className="dialog-actions">
          <button
            ref={closeRef}
            type="button"
            className="ghost-button"
            disabled={importing}
            onClick={() => latest.current.onClose()}
          >
            关闭
          </button>
          <button
            type="button"
            className="primary-button"
            disabled={importing || loading || selectedEntries.length === 0}
            onClick={() => onImport(selectedEntries)}
          >
            {importing ? "导入中…" : `导入所选（${selectedEntries.length}）`}
          </button>
        </footer>
      </form>
    </dialog>
  );
}
