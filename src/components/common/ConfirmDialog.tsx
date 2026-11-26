import { useEffect, useId, useRef, type KeyboardEvent, type ReactNode, type SyntheticEvent } from "react";

import type { ErrorView } from "../../lib/errors";

type Props = {
  title: string;
  description: string;
  confirmLabel: string;
  busy: boolean;
  error: ErrorView | null;
  onConfirm: () => void;
  onCancel: () => void;
  children?: ReactNode;
};

/**
 * Native modal dialog for a destructive confirmation. Escape and cancel never
 * confirm. It renders no approval state and grants nothing to the backend.
 */
export default function ConfirmDialog({
  title,
  description,
  confirmLabel,
  busy,
  error,
  onConfirm,
  onCancel,
  children,
}: Props) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const latest = useRef({ onCancel });
  latest.current = { onCancel };
  const titleId = useId();
  const descriptionId = useId();

  useEffect(() => {
    const dialog = dialogRef.current;
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (!dialog) return;
    try {
      dialog.showModal();
      cancelRef.current?.focus();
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

  const onKeyDown = (event: KeyboardEvent<HTMLDialogElement>) => {
    if (event.key === "Escape") {
      cancel(event);
      return;
    }
    if (event.key !== "Tab") return;
    const buttons = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")];
    const first = buttons[0];
    const last = buttons.at(-1);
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

  return (
    <dialog
      ref={dialogRef}
      className="confirm-dialog"
      aria-modal="true"
      aria-labelledby={titleId}
      aria-describedby={descriptionId}
      onCancel={cancel}
      onKeyDown={onKeyDown}
    >
      <header>
        <p className="dialog-eyebrow">需要确认</p>
        <h2 id={titleId}>{title}</h2>
        <p id={descriptionId} className="dialog-description">{description}</p>
      </header>
      {children}
      {error && (
        <div className="alert error" role="alert">
          <strong>{error.title}</strong>
          <p>{error.recovery}</p>
          <p className="dialog-error-code">错误码：{error.code}</p>
        </div>
      )}
      <footer className="dialog-actions">
        <button ref={cancelRef} type="button" className="ghost-button" disabled={busy} onClick={() => latest.current.onCancel()}>
          取消
        </button>
        <button type="button" className="ghost-button danger" disabled={busy} onClick={onConfirm}>
          {busy ? "处理中…" : confirmLabel}
        </button>
      </footer>
    </dialog>
  );
}
