import { useEffect, useRef, useState } from "react";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";

import type { BackendClient } from "../../lib/runtime/types";
import {
  TERMINAL_PASTE_CONFIRM_BYTES,
  isMultilineTerminalPaste,
  terminalPasteByteLength,
  terminalPasteLineCount,
} from "../../lib/terminal-paste";

type Props = {
  client: BackendClient;
  sessionId: string;
  /** `null` disables input: the session is disconnected or being replaced. */
  disabled: boolean;
  /** 标签被激活时把焦点还给终端；不重建 attachment。 */
  active?: boolean;
  onDetached: (reason: string) => void;
  onError: (error: unknown) => void;
};

/**
 * Terminal attachment.
 *
 * This is the one component allowed to hold a channel (AGENTS.md §6.1): xterm
 * owns the byte buffer, the store never sees PTY output.
 *
 * Output flows `terminal_attach` channel → xterm. `terminal_ack` reports the
 * cumulative byte count after xterm has actually consumed a chunk, which is what
 * releases the backend's 1 MiB flow window. Acking on receipt instead would let
 * a slow renderer accumulate unbounded memory while claiming to keep up.
 */
export default function TerminalView({
  client,
  sessionId,
  disabled,
  active = true,
  onDetached,
  onError,
}: Props) {
  const containerRef = useRef<HTMLDivElement>(null);
  // Kept in refs so an unrelated re-render cannot retrigger attachment. Putting
  // `disabled` in the effect deps would re-attach on every busy toggle, and
  // disposing the old channel closes the backend attachment as `backendError`.
  const disabledRef = useRef(disabled);
  disabledRef.current = disabled;
  const callbacks = useRef({ onDetached, onError });
  callbacks.current = { onDetached, onError };

  /**
   * A multi-line paste stays in a ref until the user confirms it. Only the line
   * count reaches React state, so the pasted text never becomes render state.
   */
  const [pendingPaste, setPendingPaste] = useState<{ lines: number; bytes: number; multiline: boolean } | null>(null);
  const pendingPasteRef = useRef<string | null>(null);
  const sendRef = useRef<((data: string) => void) | null>(null);
  const termRef = useRef<Terminal | null>(null);

  // 切换标签时只移动焦点，不 dispose/重建通道，滚动缓冲保持原样。
  useEffect(() => {
    if (active) termRef.current?.focus();
  }, [active]);

  const confirmPaste = () => {
    const data = pendingPasteRef.current;
    pendingPasteRef.current = null;
    setPendingPaste(null);
    if (data) sendRef.current?.(data);
    requestAnimationFrame(() => termRef.current?.focus());
  };

  const cancelPaste = () => {
    pendingPasteRef.current = null;
    setPendingPaste(null);
    requestAnimationFrame(() => termRef.current?.focus());
  };

  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    const term = new Terminal({
      cursorBlink: true,
      convertEol: false,
      scrollback: 5000,
      fontFamily: '"JetBrains Mono", "Cascadia Code", Consolas, monospace',
      fontSize: 13,
      lineHeight: 1.35,
      theme: {
        background: "#0a0d13",
        foreground: "#d7e0ea",
        cursor: "#5eead4",
        cursorAccent: "#0a0d13",
        selectionBackground: "#264653",
      },
    });

    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(container);
    termRef.current = term;
    pendingPasteRef.current = null;
    setPendingPaste(null);

    /**
     * Copy is a human gesture only: the selection comes from xterm's own
     * buffer and the key chord is handled here. OSC 52 is never enabled, so
     * remote output cannot write the clipboard on its own.
     */
    const copySelection = (): boolean => {
      const selection = term.getSelection();
      if (!selection) return false;
      const pending = navigator.clipboard?.writeText?.(selection);
      void pending?.catch(() => {
        // Clipboard permission failures must not break terminal input.
      });
      return true;
    };

    term.attachCustomKeyEventHandler((event) => {
      if (event.type !== "keydown") return true;
      const copyChord =
        (event.ctrlKey && event.shiftKey && event.code === "KeyC") ||
        (event.metaKey && event.code === "KeyC") ||
        (event.ctrlKey && event.code === "Insert");
      if (!copyChord) return true;
      if (!copySelection()) return true;
      event.preventDefault();
      return false;
    });

    let disposed = false;
    let attached = false;
    /** Cumulative bytes handed to xterm, not yet acked to the backend. */
    let consumed = 0;
    let acked = 0;
    let ackScheduled = false;

    // Creating the channel can fail when the runtime has no PTY capability.
    // A thrown error would unmount the whole app, so it is contained here and
    // reported through `onError`; the pane stays visible and explainable.
    let channel: ReturnType<BackendClient["channels"]["terminal"]>;
    try {
      channel = client.channels.terminal((payload: ArrayBuffer) => {
        if (disposed) return;
        term.write(new Uint8Array(payload), () => {
          if (disposed) return;
          // Ack only after xterm has rendered this chunk.
          consumed += payload.byteLength;
          if (!ackScheduled) {
            ackScheduled = true;
            queueMicrotask(() => {
              ackScheduled = false;
              if (disposed || consumed <= acked) return;
              const target = consumed;
              acked = target;
              void client.commands.terminalAck(sessionId, target).catch(() => {
                // An ack failure is not fatal: the backend closes the attachment
                // on timeout and emits terminal-closed, handled by the panel.
              });
            });
          }
        });
      });
    } catch (error) {
      callbacks.current.onError(error);
      term.dispose();
      return;
    }

    const attach = async () => {
      try {
        // Let layout settle so cols/rows match what the user actually sees.
        await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
        if (disposed) return;
        if (typeof fit.fit === "function") fit.fit();
        await client.commands.terminalAttach(sessionId, term.cols, term.rows, channel);
        if (disposed) return;
        attached = true;
        term.focus();
      } catch (error) {
        if (!disposed) callbacks.current.onError(error);
      }
    };
    void attach();

    const send = (data: string) => {
      // `disabledRef` is read per keystroke, so input can be gated without
      // tearing down the attachment and losing the backend flow window.
      if (!attached || disabledRef.current) return;
      // Human PTY input only. AI proposals never route through this path.
      void client.commands.terminalWrite(sessionId, data).catch((error) => {
        if (!disposed) callbacks.current.onError(error);
      });
    };
    sendRef.current = send;

    const dataSubscription = term.onData((data) => {
      if (!attached || disabledRef.current) return;
      // While a paste is waiting for confirmation, ignore anything else so the
      // held chunk cannot be bypassed by typing or a second paste.
      if (pendingPasteRef.current !== null) return;
      const multiline = isMultilineTerminalPaste(data);
      const bytes = terminalPasteByteLength(data);
      if (multiline || bytes > TERMINAL_PASTE_CONFIRM_BYTES) {
        pendingPasteRef.current = data;
        setPendingPaste({ lines: multiline ? terminalPasteLineCount(data) : 0, bytes, multiline });
        return;
      }
      send(data);
    });

    const resizeSubscription = term.onResize(({ cols, rows }) => {
      if (!attached) return;
      void client.commands.terminalResize(sessionId, cols, rows).catch(() => {});
    });

    const observer = new ResizeObserver(() => {
      try {
        if (typeof fit.fit === "function") fit.fit();
      } catch {
        // The terminal may be disposed while this callback is still queued.
      }
    });
    observer.observe(container);

    return () => {
      disposed = true;
      pendingPasteRef.current = null;
      sendRef.current = null;
      termRef.current = null;
      observer.disconnect();
      dataSubscription.dispose();
      resizeSubscription.dispose();
      channel.dispose();
      term.dispose();
    };
  }, [client, sessionId]);

  const pasteSize = pendingPaste && pendingPaste.bytes >= 1024
    ? `（约 ${Math.ceil(pendingPaste.bytes / 1024)} KiB）`
    : "";

  return (
    <>
      <div className="workspace-terminal-host" ref={containerRef} aria-label="终端" />
      {pendingPaste && (
        <div
          className="terminal-paste-confirm"
          role="alertdialog"
          aria-modal="false"
          aria-label="确认粘贴"
        >
          <p>
            {pendingPaste.multiline
              ? `粘贴内容包含 ${pendingPaste.lines} 行${pasteSize}，确认后会立即发送到远端终端，可能直接执行命令。`
              : `粘贴内容${pasteSize}，确认后会立即发送到远端终端。`}
          </p>
          <div className="terminal-paste-actions">
            <button type="button" className="ghost-button small" autoFocus onClick={cancelPaste}>
              取消粘贴
            </button>
            <button type="button" className="primary-button small" onClick={confirmPaste}>
              确认粘贴
            </button>
          </div>
        </div>
      )}
    </>
  );
}
