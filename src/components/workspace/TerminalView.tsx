import { useEffect, useRef } from "react";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";

import type { BackendClient } from "../../lib/runtime/types";

type Props = {
  client: BackendClient;
  sessionId: string;
  /** `null` disables input: the session is disconnected or being replaced. */
  disabled: boolean;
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
export default function TerminalView({ client, sessionId, disabled, onDetached, onError }: Props) {
  const containerRef = useRef<HTMLDivElement>(null);
  // Kept in refs so an unrelated re-render cannot retrigger attachment. Putting
  // `disabled` in the effect deps would re-attach on every busy toggle, and
  // disposing the old channel closes the backend attachment as `backendError`.
  const disabledRef = useRef(disabled);
  disabledRef.current = disabled;
  const callbacks = useRef({ onDetached, onError });
  callbacks.current = { onDetached, onError };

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

    const dataSubscription = term.onData((data) => {
      // `disabledRef` is read per keystroke, so input can be gated without
      // tearing down the attachment and losing the backend flow window.
      if (!attached || disabledRef.current) return;
      // Human PTY input only. AI proposals never route through this path.
      void client.commands.terminalWrite(sessionId, data).catch((error) => {
        if (!disposed) callbacks.current.onError(error);
      });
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
      observer.disconnect();
      dataSubscription.dispose();
      resizeSubscription.dispose();
      channel.dispose();
      term.dispose();
    };
  }, [client, sessionId]);

  return <div className="workspace-terminal-host" ref={containerRef} aria-label="终端" />;
}
