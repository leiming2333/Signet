import { useEffect, useId, useRef, useState } from "react";

import type { AuthKind, CredentialInput } from "../../bindings";
import type { ErrorView } from "../../lib/errors";

type Props = {
  hostLabel: string;
  authKind: AuthKind;
  busy: boolean;
  error: ErrorView | null;
  /** Submits the credential and whether to persist it. False keeps the dialog open. */
  onSubmit: (credential: CredentialInput, persist: boolean) => Promise<boolean>;
  onCancel: () => void;
};

/**
 * Credential prompt (memory by default, explicit keychain opt-in).
 *
 * Security requirements this component enforces (AGENTS.md §4 rule 2/3):
 * - the secret lives in a **ref + uncontrolled input**, never in React state;
 * - the DOM value and the ref are cleared on submit, cancel and unmount;
 * - the private key **file content** is never requested: only a passphrase for
 *   an existing key path, or a password;
 * - nothing is written to webview storage, and the value is not logged.
 */
export default function CredentialDialog({
  hostLabel,
  authKind,
  busy,
  error,
  onSubmit,
  onCancel,
}: Props) {
  const titleId = useId();
  const inputRef = useRef<HTMLInputElement>(null);
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [showValue, setShowValue] = useState(false);
  // A non-secret preference; the secret itself stays in the ref below.
  const [persist, setPersist] = useState(false);

  const clearSecret = () => {
    if (inputRef.current) inputRef.current.value = "";
  };

  useEffect(() => {
    const dialog = dialogRef.current;
    if (dialog && !dialog.open) dialog.showModal();
    inputRef.current?.focus();
  }, []);

  // The secret must not survive unmount, even if the dialog was closed by Esc.
  useEffect(() => clearSecret, []);

  const submit = async () => {
    const value = inputRef.current?.value ?? "";
    if (!value.trim()) return;

    const credential: CredentialInput =
      authKind === "password"
        ? { type: "password", password: value }
        : { type: "privateKeyPassphrase", passphrase: value };

    const ok = await onSubmit(credential, persist);
    // Clear regardless of outcome: a failed attempt must not keep the secret in
    // the DOM for a retry with different material.
    clearSecret();
    if (ok) dialogRef.current?.close();
  };

  const cancel = () => {
    clearSecret();
    dialogRef.current?.close();
    onCancel();
  };

  const label = authKind === "password" ? "密码" : "私钥口令";

  return (
    <dialog
      ref={dialogRef}
      className="dialog credential-dialog"
      aria-labelledby={titleId}
      onCancel={(event) => {
        // Esc closes natively; route it through cancel so the secret is wiped.
        event.preventDefault();
        cancel();
      }}
    >
      <form
        method="dialog"
        onSubmit={(event) => {
          event.preventDefault();
          void submit();
        }}
      >
        <header className="dialog-header">
          <p className="dialog-eyebrow">连接凭据</p>
          <h2 id={titleId}>连接 {hostLabel}</h2>
          <p className="dialog-description">
            {authKind === "password"
              ? "输入该主机的登录密码。默认只保留在本次进程的内存中；可勾选下方选项保存到系统钥匙串。"
              : "输入私钥口令。默认只保留在本次进程的内存中；可勾选下方选项保存到系统钥匙串。私钥文件本身始终留在磁盘上，内容不会进入界面或网络之外的应用层。"}
          </p>
        </header>

        <label className="field">
          <span>{label}</span>
          <input
            ref={inputRef}
            /* Deliberately uncontrolled: no value/onChange, no React state. */
            type={showValue ? "text" : "password"}
            name={authKind === "password" ? "ssh-password" : "key-passphrase"}
            autoComplete="off"
            autoCorrect="off"
            spellCheck={false}
            maxLength={4096}
            aria-label={label}
            disabled={busy}
          />
          <small className="field-hint">
            提交后输入框立即清空。Signet 不会回读或在界面中显示这个值。
          </small>
        </label>

        <label className="checkbox-row">
          <input
            type="checkbox"
            checked={showValue}
            onChange={(event) => setShowValue(event.target.checked)}
            disabled={busy}
          />
          <span>显示输入内容</span>
        </label>

        <label className="checkbox-row">
          <input
            type="checkbox"
            checked={persist}
            onChange={(event) => setPersist(event.target.checked)}
            disabled={busy}
          />
          <span>保存到系统钥匙串（重启后继续使用）</span>
        </label>

        {error && (
          <div className="alert error" role="alert">
            <strong>{error.title}</strong>
            <p>{error.recovery}</p>
            {error.field && <p className="dialog-error-field">相关字段：{error.field}</p>}
          </div>
        )}

        <p className="dialog-note" role="note">
          持久凭据只写入系统钥匙串，不会写入应用数据库；删除主机时会尝试一并清除。
        </p>

        <footer className="dialog-footer">
          <button type="button" className="ghost-button" onClick={cancel} disabled={busy}>
            取消
          </button>
          <button type="submit" className="primary-button" disabled={busy}>
            {busy ? "连接中…" : "连接"}
          </button>
        </footer>
      </form>
    </dialog>
  );
}
