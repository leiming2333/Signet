import { useEffect, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

import Icon from "../common/Icon";

/**
 * Custom window chrome for the undecorated desktop window.
 *
 * `tauri.conf.json` disables native decorations, so this bar owns dragging and
 * the window controls. It renders nothing outside Tauri (plain browser dev),
 * where the OS already provides real window chrome.
 *
 * Dragging is handled by `data-tauri-drag-region`; Tauri also toggles maximize
 * on double click there, so no local double-click handler is added (it would
 * fire a second toggle and cancel itself out).
 */
export default function TitleBar() {
  const [maximized, setMaximized] = useState(false);
  const inTauri = isTauri();

  useEffect(() => {
    if (!inTauri) return;
    const appWindow = getCurrentWindow();
    let alive = true;
    let unlisten: (() => void) | undefined;

    const sync = () => {
      void appWindow.isMaximized().then((value) => {
        if (alive) setMaximized(value);
      });
    };

    sync();
    void appWindow.onResized(() => sync()).then((stop) => {
      if (alive) unlisten = stop;
      else stop();
    });

    return () => {
      alive = false;
      unlisten?.();
    };
  }, [inTauri]);

  if (!inTauri) return null;

  const appWindow = getCurrentWindow();
  const toggleMaximize = () => {
    void appWindow.toggleMaximize();
  };

  return (
    <div className="titlebar" data-tauri-drag-region>
      <div className="titlebar-brand" data-tauri-drag-region>
        <span className="titlebar-mark" aria-hidden="true">
          &gt;_
        </span>
        <span className="titlebar-name">Signet</span>
      </div>
      <div className="titlebar-controls">
        <button
          type="button"
          className="titlebar-button"
          aria-label="最小化"
          title="最小化"
          onClick={() => void appWindow.minimize()}
        >
          <Icon name="minimize" size={14} />
        </button>
        <button
          type="button"
          className="titlebar-button"
          aria-label={maximized ? "还原" : "最大化"}
          title={maximized ? "还原" : "最大化"}
          onClick={toggleMaximize}
        >
          <Icon name={maximized ? "restore" : "maximize"} size={13} />
        </button>
        <button
          type="button"
          className="titlebar-button titlebar-close"
          aria-label="关闭"
          title="关闭"
          onClick={() => void appWindow.close()}
        >
          <Icon name="close" size={14} />
        </button>
      </div>
    </div>
  );
}
