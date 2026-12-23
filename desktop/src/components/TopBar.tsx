// 顶部工具栏：品牌、状态胶囊、搜索框、三视图切换、置顶图钉、声音、紧凑模式、三态主题、启停监控、设置

import React, { useEffect, useState, type RefObject } from "react";
import { THEME_LABELS } from "../store/prefs";
import type { AppView, StatusPayload, ThemeMode } from "../types/domain";
import { Icons } from "./Icons";
import { WindowControls } from "./WindowControls";

export interface TopBarProps {
  isDesktop: boolean;
  showWindowControls?: boolean;
  view: AppView;
  onSwitchView: (view: AppView) => void;
  rail: boolean;
  onToggleRail: () => void;
  status: StatusPayload;
  connected: boolean;
  loaded: boolean;
  query: string;
  onQueryChange: (value: string) => void;
  onDbSearch: () => void;
  onClearSearch: () => void;
  searchInputRef: RefObject<HTMLInputElement>;
  alwaysOnTop: boolean;
  onToggleAlwaysOnTop: () => void;
  soundEnabled: boolean;
  onToggleSound: () => void;
  dense: boolean;
  onToggleDense: () => void;
  defaultExpanded: boolean;
  onToggleDefaultExpanded: () => void;
  theme: ThemeMode;
  onCycleTheme: () => void;
  showMarket: boolean;
  onToggleMarket: () => void;
  onToggleRun: () => void;
  onOpenSettings: () => void;
  onClearList: () => void;
}

function themeIcon(theme: ThemeMode) {
  if (theme === "light") return Icons.sun;
  if (theme === "dark") return Icons.moon;
  return Icons.monitor;
}

export const TopBar = React.memo(function TopBar({
  isDesktop,
  showWindowControls = false,
  view,
  onSwitchView,
  rail,
  onToggleRail,
  status,
  connected,
  loaded,
  query,
  onQueryChange,
  onDbSearch,
  onClearSearch,
  searchInputRef,
  alwaysOnTop,
  onToggleAlwaysOnTop,
  soundEnabled,
  onToggleSound,
  dense,
  onToggleDense,
  defaultExpanded,
  onToggleDefaultExpanded,
  theme,
  onCycleTheme,
  showMarket,
  onToggleMarket,
  onToggleRun,
  onOpenSettings,
  onClearList,
}: TopBarProps) {
  const [menuOpen, setMenuOpen] = useState(false);

  useEffect(() => {
    if (!menuOpen) return;
    const onWinClick = () => setMenuOpen(false);
    window.addEventListener("click", onWinClick);
    return () => window.removeEventListener("click", onWinClick);
  }, [menuOpen]);

  const healthState = status.health?.state;
  const dotClass =
    !connected || !status.running
      ? "paused"
      : healthState === "down"
        ? "err"
        : healthState === "degraded"
          ? "warn"
          : "";

  const statusLabel = !connected
    ? "已断开"
    : !status.running
      ? "已停止"
      : healthState === "down"
        ? "全部失败"
        : healthState === "degraded"
          ? `部分失败(${status.health?.failing_count ?? 0})`
          : "运行中";

  return (
    <header
      className={`topbar${showWindowControls ? " has-win-controls" : ""}`}
      data-tauri-drag-region
    >
      <div className="brand" data-tauri-drag-region>
        <button
          className="iconbtn"
          title={rail ? "展开侧栏" : "收起侧栏"}
          onClick={onToggleRail}
        >
          {Icons.menu}
        </button>
        <span className="brand-mark">谛听</span>
      </div>

      <div className="status" title={status.text || statusLabel}>
        <span className={`dot${dotClass ? " " + dotClass : ""}`} />
        <span className="lbl">
          <span className="lbl-main">{statusLabel}</span>
          {status.last_check && <span className="lbl-sub"> · 上次检查</span>}
        </span>
        {status.last_check && <time>{status.last_check}</time>}
        {status.mode === "mock" && <span className="mock-tag">模拟</span>}
      </div>

      {view === "feed" && (
        <div className="search-wrap">
          <span className="search-icon">{Icons.search}</span>
          <input
            ref={searchInputRef}
            className="search-input"
            placeholder="搜索..."
            value={query}
            onChange={(e) => onQueryChange(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") onDbSearch();
              if (e.key === "Escape") {
                onClearSearch();
                searchInputRef.current?.blur();
              }
            }}
          />
          {query && (
            <button className="search-clear" title="清空" onClick={onClearSearch}>
              {Icons.x}
            </button>
          )}
        </div>
      )}

      <span className="spacer" data-tauri-drag-region />

      <div className="view-seg" role="tablist" aria-label="视图切换">
        <button
          type="button"
          role="tab"
          aria-selected={view === "feed"}
          className={view === "feed" ? "on" : ""}
          title="动态"
          onClick={() => onSwitchView("feed")}
        >
          {Icons.rows}
          <span>动态</span>
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={view === "summary"}
          className={view === "summary" ? "on" : ""}
          title="日报"
          disabled={!loaded}
          onClick={() => onSwitchView("summary")}
        >
          {Icons.doc}
          <span>日报</span>
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={view === "mine"}
          className={view === "mine" ? "on" : ""}
          title="我的"
          disabled={!loaded}
          onClick={() => onSwitchView("mine")}
        >
          {Icons.chat}
          <span>我的</span>
        </button>
      </div>

      <div className="tb-actions">
        {isDesktop && (
          <button
            className={`btn quiet only-wide${alwaysOnTop ? " pin-on" : ""}`}
            title={alwaysOnTop ? "取消置顶" : "窗口置顶"}
            onClick={onToggleAlwaysOnTop}
          >
            {Icons.pin}
          </button>
        )}

        <button
          className={`btn quiet only-wide${soundEnabled ? "" : " muted"}`}
          title={soundEnabled ? "提示音：开" : "提示音：关"}
          onClick={onToggleSound}
        >
          {soundEnabled ? Icons.volume : Icons.volumeX}
        </button>

        <button
          type="button"
          className={`btn quiet only-wide${dense ? " active" : ""}`}
          aria-pressed={dense}
          title={dense ? "标准模式" : "紧凑模式"}
          onClick={onToggleDense}
        >
          {dense ? Icons.cards : Icons.rows}
        </button>

        <button
          type="button"
          className={`btn quiet only-wide${defaultExpanded ? " active" : ""}`}
          aria-pressed={defaultExpanded}
          title={defaultExpanded ? "默认展开：开" : "默认展开：关"}
          onClick={onToggleDefaultExpanded}
        >
          {defaultExpanded ? Icons.collapseAll : Icons.expandAll}
        </button>

        <button
          className="btn quiet only-wide"
          title={`主题：${THEME_LABELS[theme]}`}
          onClick={onCycleTheme}
        >
          {themeIcon(theme)}
        </button>

        {!showMarket && (
          <button
            className="btn quiet only-wide"
            title="显示大盘条"
            onClick={onToggleMarket}
          >
            {Icons.chart}
          </button>
        )}

        <button
          className="btn"
          title={status.running ? "停止监控" : "开始监控"}
          onClick={onToggleRun}
          disabled={!connected}
        >
          {status.running ? Icons.pause : Icons.play}
          <span className="lbl">{status.running ? "停止" : "开始"}</span>
        </button>

        <button
          className="btn"
          title="设置"
          onClick={onOpenSettings}
          disabled={!loaded}
        >
          {Icons.gear}
          <span className="lbl">设置</span>
        </button>

        <div className="menu-wrap only-narrow">
          <button
            className="btn quiet"
            title="更多"
            onClick={(e) => {
              e.stopPropagation();
              setMenuOpen((v) => !v);
            }}
          >
            {Icons.more}
          </button>
          {menuOpen && (
            <div className="menu" onClick={(e) => e.stopPropagation()}>
              {isDesktop && (
                <button
                  onClick={() => {
                    setMenuOpen(false);
                    onToggleAlwaysOnTop();
                  }}
                >
                  {Icons.pin}
                  {alwaysOnTop ? "取消置顶" : "窗口置顶"}
                </button>
              )}
              <button
                onClick={() => {
                  setMenuOpen(false);
                  onToggleSound();
                }}
              >
                {soundEnabled ? Icons.volume : Icons.volumeX}
                {soundEnabled ? "提示音：开" : "提示音：关"}
              </button>
              <button
                type="button"
                onClick={() => {
                  setMenuOpen(false);
                  onToggleDense();
                }}
              >
                {dense ? Icons.cards : Icons.rows}
                {dense ? "标准模式" : "紧凑模式"}
              </button>
              <button
                type="button"
                onClick={() => {
                  setMenuOpen(false);
                  onToggleDefaultExpanded();
                }}
              >
                {defaultExpanded ? Icons.collapseAll : Icons.expandAll}
                {defaultExpanded ? "默认展开：开" : "默认展开：关"}
              </button>
              <button
                onClick={() => {
                  setMenuOpen(false);
                  onCycleTheme();
                }}
              >
                {themeIcon(theme)}
                主题：{THEME_LABELS[theme]}
              </button>
              <button
                onClick={() => {
                  setMenuOpen(false);
                  onToggleMarket();
                }}
              >
                {Icons.chart}
                {showMarket ? "隐藏大盘条" : "显示大盘条"}
              </button>
              <hr />
              <button
                onClick={() => {
                  setMenuOpen(false);
                  onClearList();
                }}
              >
                {Icons.trash}
                清空列表
              </button>
            </div>
          )}
        </div>
      </div>
      {showWindowControls && <WindowControls />}
    </header>
  );
});
