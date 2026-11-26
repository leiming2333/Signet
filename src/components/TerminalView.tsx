import { useEffect, useRef } from "react";
import { Channel } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";

import {
  errorMessage,
  sshOpenShell,
  sshResize,
  sshWrite,
} from "../lib/api";

type Props = {
  sessionId: string;
  onClosed: () => void;
};

export default function TerminalView({ sessionId, onClosed }: Props) {
  const hostRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const container = hostRef.current;
    if (!container) return;

    const term = new Terminal({
      cursorBlink: true,
      convertEol: false,
      scrollback: 8000,
      fontFamily:
        '"JetBrains Mono", "Cascadia Code", "SFMono-Regular", Consolas, monospace',
      fontSize: 13,
      lineHeight: 1.35,
      theme: {
        background: "#0a0d13",
        foreground: "#d7e0ea",
        cursor: "#5eead4",
        cursorAccent: "#0a0d13",
        selectionBackground: "#264653",
        black: "#11151f",
        red: "#ff6b81",
        green: "#5eead4",
        yellow: "#f4d35e",
        blue: "#7dd3fc",
        magenta: "#c4a7ff",
        cyan: "#67e8f9",
        white: "#d7e0ea",
        brightBlack: "#4b5563",
        brightRed: "#ff8fa3",
        brightGreen: "#99f6e4",
        brightYellow: "#fde68a",
        brightBlue: "#bae6fd",
        brightMagenta: "#ddd6fe",
        brightCyan: "#a5f3fc",
        brightWhite: "#f8fafc",
      },
    });

    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(container);
    fit.fit();

    term.writeln("\x1b[38;5;80mSSHAI\x1b[0m  正在打开远程终端…");

    let disposed = false;
    let channel = new Channel<ArrayBuffer>();
    channel.onmessage = (message) => {
      const chunk = message as unknown;
      if (chunk instanceof ArrayBuffer) {
        term.write(new Uint8Array(chunk));
      } else if (Array.isArray(chunk)) {
        term.write(new Uint8Array(chunk as number[]));
      } else if (typeof chunk === "string") {
        term.write(chunk);
      }
    };

    let ready = false;

    const open = async () => {
      try {
        await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
        if (disposed) return;
        fit.fit();
        await sshOpenShell(sessionId, term.cols, term.rows, channel);
        if (!disposed) {
          ready = true;
          term.focus();
        }
      } catch (err) {
        if (!disposed) {
          term.writeln(`\r\n\x1b[31m打开终端失败: ${errorMessage(err)}\x1b[0m`);
        }
      }
    };
    void open();

    const dataSubscription = term.onData((data) => {
      if (!ready) return;
      void sshWrite(sessionId, data).catch((err) => {
        if (!disposed) {
          term.writeln(`\r\n\x1b[31m写入失败: ${errorMessage(err)}\x1b[0m`);
        }
      });
    });

    const resizeSubscription = term.onResize(({ cols, rows }) => {
      if (!ready) return;
      void sshResize(sessionId, cols, rows).catch(() => {});
    });

    const observer = new ResizeObserver(() => {
      try {
        fit.fit();
      } catch {
        // The terminal can be disposed while the observer callback is queued.
      }
    });
    observer.observe(container);

    const unlisten = listen<string>("ssh-shell-closed", (event) => {
      if (event.payload === sessionId && !disposed) {
        term.writeln("\r\n\x1b[33m[远程会话已关闭]\x1b[0m");
        onClosed();
      }
    });

    return () => {
      disposed = true;
      observer.disconnect();
      dataSubscription.dispose();
      resizeSubscription.dispose();
      void unlisten.then((stop) => stop());
      term.dispose();
    };
  }, [sessionId, onClosed]);

  return <div className="terminal-host" ref={hostRef} />;
}
