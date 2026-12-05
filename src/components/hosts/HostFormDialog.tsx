import { useEffect, useId, useRef, useState, type FormEvent, type KeyboardEvent, type SyntheticEvent } from "react";

import type { AuthKind, HostDetail, HostInput } from "../../bindings";
import type { ErrorView } from "../../lib/errors";
import SegmentedControl from "../common/SegmentedControl";

type Field = "label" | "host" | "port" | "username" | "authKind" | "keyPath";
type FieldErrors = Partial<Record<Field, string>>;

const fieldLabels: Record<string, string> = {
  label: "名称",
  host: "主机地址",
  port: "端口",
  username: "用户名",
  authKind: "认证方式",
  keyPath: "私钥路径",
};

type Props = {
  initial: HostDetail | null;
  busy: boolean;
  error: ErrorView | null;
  onSubmit: (input: HostInput) => Promise<boolean>;
  onCancel: () => void;
  /**
   * Opens the native file picker and resolves to the chosen path, or `null` when
   * the user cancels. Contract v1.6: the backend returns a path string only, so
   * this form never sees or handles key material.
   */
  onPickKeyFile: () => Promise<string | null>;
};

/**
 * Metadata-only host editor. It has no password, passphrase or private key
 * field: those are one-shot credentials supplied during connect, never stored
 * in a host record or in this form.
 */
export default function HostFormDialog({ initial, busy, error, onSubmit, onCancel, onPickKeyFile }: Props) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const labelRef = useRef<HTMLInputElement>(null);
  const latest = useRef({ onCancel });
  latest.current = { onCancel };
  const titleId = useId();
  const descriptionId = useId();

  const [label, setLabel] = useState(initial?.label ?? "");
  const [host, setHost] = useState(initial?.host ?? "");
  const [port, setPort] = useState(initial ? String(initial.port) : "22");
  const [username, setUsername] = useState(initial?.username ?? "");
  const [authKind, setAuthKind] = useState<AuthKind>(initial?.authKind ?? "privateKey");
  const [keyPath, setKeyPath] = useState(initial?.keyPath ?? "");
  const [fieldErrors, setFieldErrors] = useState<FieldErrors>({});
  const [picking, setPicking] = useState(false);
  const [pickError, setPickError] = useState<string | null>(null);

  useEffect(() => {
    const dialog = dialogRef.current;
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (!dialog) return;
    try {
      dialog.showModal();
      labelRef.current?.focus();
    } catch {
      latest.current.onCancel();
    }
    return () => {
      if (dialog.open) dialog.close();
      if (previous?.isConnected) previous.focus();
    };
  }, []);

  const cancel = (event: SyntheticEvent) => {
    event.preventDefault();
    if (!busy) latest.current.onCancel();
  };

  /**
   * Fills `keyPath` from the native picker. A cancelled dialog is not an error
   * and keeps whatever was typed; a picker that cannot open is reported inline
   * so the user can still type the path by hand.
   */
  const pickKeyFile = async () => {
    if (busy || picking) return;
    setPicking(true);
    setPickError(null);
    try {
      const picked = await onPickKeyFile();
      if (picked) {
        setKeyPath(picked);
        setFieldErrors((current) => ({ ...current, keyPath: undefined }));
      }
    } catch {
      setPickError("文件选择框没有打开，请手动填写路径。");
    } finally {
      setPicking(false);
    }
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDialogElement>) => {
    if (event.key === "Escape") {
      cancel(event);
      return;
    }
    if (event.key !== "Tab") return;
    const controls = [...event.currentTarget.querySelectorAll<HTMLElement>("input, select, button:not(:disabled)")];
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

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    const trimmedLabel = label.trim();
    const trimmedHost = host.trim();
    const trimmedUsername = username.trim();
    const trimmedKeyPath = keyPath.trim();
    const portValue = Number(port);
    const errors: FieldErrors = {};
    if (!trimmedLabel) errors.label = "请填写主机名称。";
    else if (Array.from(trimmedLabel).length > 64) errors.label = "名称不能超过 64 个字符。";
    if (!trimmedHost) errors.host = "请填写主机地址。";
    else if (Array.from(trimmedHost).length > 255) errors.host = "主机地址不能超过 255 个字符。";
    if (!trimmedUsername) errors.username = "请填写用户名。";
    else if (Array.from(trimmedUsername).length > 64) errors.username = "用户名不能超过 64 个字符。";
    if (!Number.isInteger(portValue) || portValue < 1 || portValue > 65535) {
      errors.port = "端口必须是 1–65535 之间的整数。";
    }
    if (authKind === "privateKey" && !trimmedKeyPath) {
      errors.keyPath = "请填写私钥路径；不要粘贴私钥内容。";
    }
    setFieldErrors(errors);
    if (Object.keys(errors).length > 0) return;
    await onSubmit({
      label: trimmedLabel,
      host: trimmedHost,
      port: portValue,
      username: trimmedUsername,
      authKind,
      keyPath: authKind === "privateKey" ? trimmedKeyPath : null,
    });
  };

  const fieldError = (field: Field) => fieldErrors[field] ?? (error?.field === field ? error.recovery : null);

  return (
    <dialog
      ref={dialogRef}
      className="host-dialog"
      aria-modal="true"
      aria-labelledby={titleId}
      aria-describedby={descriptionId}
      onCancel={cancel}
      onKeyDown={onKeyDown}
    >
      <form onSubmit={(event) => void submit(event)} noValidate>
        <header>
          <p className="dialog-eyebrow">{initial ? "编辑连接元数据" : "新增连接元数据"}</p>
          <h2 id={titleId}>{initial ? "编辑主机" : "添加主机"}</h2>
          <p id={descriptionId} className="dialog-description">
            只保存名称、地址和认证方式。密码、私钥内容和口令不会在此页面输入或保存。
          </p>
        </header>

        <label className="field">
          <span>名称</span>
          <input ref={labelRef} value={label} maxLength={64} aria-label="名称" onChange={(event) => setLabel(event.target.value)} aria-invalid={Boolean(fieldError("label"))} />
          {fieldError("label") && <small className="field-error">{fieldError("label")}</small>}
        </label>

        <div className="form-row">
          <label className="field field-grow">
            <span>主机地址</span>
            <input value={host} maxLength={255} aria-label="主机地址" onChange={(event) => setHost(event.target.value)} placeholder="server.example" aria-invalid={Boolean(fieldError("host"))} />
            {fieldError("host") && <small className="field-error">{fieldError("host")}</small>}
          </label>
          <label className="field field-port">
            <span>端口</span>
            <input value={port} inputMode="numeric" aria-label="端口" onChange={(event) => setPort(event.target.value)} aria-invalid={Boolean(fieldError("port"))} />
            {fieldError("port") && <small className="field-error">{fieldError("port")}</small>}
          </label>
        </div>

        <label className="field">
          <span>用户名</span>
          <input value={username} maxLength={64} aria-label="用户名" onChange={(event) => setUsername(event.target.value)} aria-invalid={Boolean(fieldError("username"))} />
          {fieldError("username") && <small className="field-error">{fieldError("username")}</small>}
        </label>

        <div className="field">
          <span>认证方式</span>
          <SegmentedControl
            label="认证方式"
            value={authKind}
            onChange={setAuthKind}
            options={[
              { value: "privateKey", label: "私钥" },
              { value: "password", label: "密码" },
            ]}
          />
          {fieldError("authKind") && <small className="field-error">{fieldError("authKind")}</small>}
        </div>

        {authKind === "privateKey" ? (
          <div className="field">
            <span>私钥路径</span>
            <div className="form-row">
              <input
                className="field-grow"
                value={keyPath}
                onChange={(event) => setKeyPath(event.target.value)}
                placeholder="~/.ssh/id_ed25519"
                aria-label="私钥路径"
                aria-invalid={Boolean(fieldError("keyPath"))}
              />
              <button
                type="button"
                className="ghost-button small"
                disabled={busy || picking}
                onClick={() => void pickKeyFile()}
              >
                {picking ? "选择中…" : "选择文件…"}
              </button>
            </div>
            {fieldError("keyPath") && <small className="field-error">{fieldError("keyPath")}</small>}
            {pickError && <small className="field-error">{pickError}</small>}
            <small className="field-hint">只保存路径；私钥内容和口令永远不会进入此表单，选择文件也只回填路径。</small>
          </div>
        ) : (
          <p className="dialog-note" role="note">
            密码将在连接时通过凭据输入，不会保存到主机记录；默认仅本次，可显式选择保存到系统钥匙串。本页面不提供密码输入框。
          </p>
        )}

        {error && (
          <div className="alert error" role="alert">
            <strong>{error.title}</strong>
            <p>{error.recovery}</p>
            {error.field && <p className="dialog-error-field">相关字段：{fieldLabels[error.field] ?? error.field}</p>}
            <p className="dialog-error-code">错误码：{error.code}</p>
          </div>
        )}

        <footer className="dialog-actions">
          <button type="button" className="ghost-button" disabled={busy} onClick={() => latest.current.onCancel()}>
            取消
          </button>
          <button type="submit" className="primary-button" disabled={busy}>
            {busy ? "保存中…" : initial ? "保存修改" : "添加主机"}
          </button>
        </footer>
      </form>
    </dialog>
  );
}
