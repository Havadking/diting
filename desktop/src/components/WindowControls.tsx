// 自定义无边框窗口控制按钮（最小化 / 最大化·还原 / 关闭）

import React, { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

export const WindowControls = React.memo(function WindowControls() {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    const win = getCurrentWindow();
    let alive = true;
    let unlisten: (() => void) | null = null;

    const syncMaximized = async () => {
      try {
        const isMax = await win.isMaximized();
        if (!alive) return;
        setMaximized(isMax);
        document.documentElement.toggleAttribute("data-maximized", isMax);
      } catch {
        // 忽略窗口查询异常
      }
    };

    void syncMaximized();
    win
      .onResized(() => {
        void syncMaximized();
      })
      .then((fn) => {
        if (alive) unlisten = fn;
        else fn();
      })
      .catch(() => {});

    return () => {
      alive = false;
      unlisten?.();
    };
  }, []);

  const handleMinimize = () => {
    void getCurrentWindow().minimize().catch(() => {});
  };

  const handleToggleMaximize = () => {
    void getCurrentWindow().toggleMaximize().catch(() => {});
  };

  const handleClose = () => {
    void getCurrentWindow().close().catch(() => {});
  };

  return (
    <div className="win-controls" aria-label="窗口控制">
      <button
        type="button"
        className="win-btn"
        title="最小化"
        aria-label="最小化"
        onClick={handleMinimize}
      >
        <svg viewBox="0 0 10 10" aria-hidden="true">
          <line x1="0.5" y1="5" x2="9.5" y2="5" />
        </svg>
      </button>
      <button
        type="button"
        className="win-btn"
        title={maximized ? "向下还原" : "最大化"}
        aria-label={maximized ? "向下还原" : "最大化"}
        onClick={handleToggleMaximize}
      >
        {maximized ? (
          <svg viewBox="0 0 10 10" aria-hidden="true">
            <rect x="0.8" y="2.6" width="6.6" height="6.6" rx="0.6" />
            <path d="M2.6 2.6V1.2c0-.3.2-.5.5-.5h5.7c.3 0 .5.2.5.5v5.7c0 .3-.2.5-.5.5H7.4" />
          </svg>
        ) : (
          <svg viewBox="0 0 10 10" aria-hidden="true">
            <rect x="0.8" y="0.8" width="8.4" height="8.4" rx="0.8" />
          </svg>
        )}
      </button>
      <button
        type="button"
        className="win-btn win-close"
        title="关闭"
        aria-label="关闭"
        onClick={handleClose}
      >
        <svg viewBox="0 0 10 10" aria-hidden="true">
          <line x1="1" y1="1" x2="9" y2="9" />
          <line x1="9" y1="1" x2="1" y2="9" />
        </svg>
      </button>
    </div>
  );
});
