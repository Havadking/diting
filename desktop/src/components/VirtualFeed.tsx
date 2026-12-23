// 虚拟列表动态流（@tanstack/react-virtual 扁平化 FeedRow[] + 浮动吸顶日期头 + 防跳动加载更早 + 底部跟随 + 通知定位）

import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import type { MessageEntry } from "../types/domain";
import { weekdayOf } from "../utils/content";
import { FeedCard } from "./FeedCard";
import { Icons } from "./Icons";

const BOTTOM_SLACK = 44;

export type FeedRow =
  | { type: "search-banner"; id: "search-banner" }
  | { type: "load-older"; id: "load-older" }
  | {
      type: "date";
      id: string;
      date: string;
      count: number;
      isToday: boolean;
      collapsed: boolean;
    }
  | { type: "unread"; id: "unread-divider"; time: string | null; date: string }
  | { type: "card"; id: string; item: MessageEntry; date: string };

export interface VirtualFeedHandle {
  isAtBottom: () => boolean;
  markFollowBottom: () => void;
  capturePrependAnchor: () => void;
  scrollToBottom: (smooth?: boolean) => void;
  scrollToKey: (key: string) => boolean;
}

export interface VirtualFeedProps {
  active?: boolean;
  loaded: boolean;
  statusText: string;
  totalItemsCount: number;
  filteredItems: MessageEntry[];
  hasMore: boolean;
  olderBusy: boolean;
  todayDate: string;
  toggledDates: Map<string, boolean>;
  onToggleDate: (date: string) => void;
  colorOf: (name: string) => string | undefined;
  openKey: string | null;
  defaultExpanded: boolean;
  collapsedKeys: Set<string>;
  onToggleOpen: (key: string) => void;
  newKeys: Set<string>;
  focusKey: string | null;
  dense: boolean;
  activeQuery: string;
  searchDbCount: number | null;
  searchEngine: "fts5" | "like" | null;
  searchBusy: boolean;
  onDbSearch: () => void;
  onClearSearch: () => void;
  onResetFilters: () => void;
  onLoadOlder: () => void;
  firstUnreadKey: string | null;
  dividerTime: string | null;
  onClearDivider: () => void;
  pendingBelow: number;
  onClearPendingBelow: () => void;
  stockDict: Readonly<Record<string, string>>;
  stockRegex: RegExp | null;
  imageUrl: (remoteUrl: string) => string;
  onOpenImage: (images: string[], index: number) => void;
  onOpenExternal: (url: string) => void;
}

interface PrependAnchor {
  rowId: string;
  offsetWithinRow: number;
  prevTotalSize: number;
  prevScrollTop: number;
}

export const VirtualFeed = forwardRef<VirtualFeedHandle, VirtualFeedProps>(function VirtualFeed(
  {
    active = true,
    loaded,
    statusText,
    totalItemsCount,
    filteredItems,
    hasMore,
    olderBusy,
    todayDate,
    toggledDates,
    onToggleDate,
    colorOf,
    openKey,
    defaultExpanded,
    collapsedKeys,
    onToggleOpen,
    newKeys,
    focusKey,
    dense,
    activeQuery,
    searchDbCount,
    searchEngine,
    searchBusy,
    onDbSearch,
    onClearSearch,
    onResetFilters,
    onLoadOlder,
    firstUnreadKey,
    dividerTime,
    onClearDivider,
    pendingBelow,
    onClearPendingBelow,
    stockDict,
    stockRegex,
    imageUrl,
    onOpenImage,
    onOpenExternal,
  },
  ref,
) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const followRef = useRef(false);
  const prependAnchorRef = useRef<PrependAnchor | null>(null);
  const initialScrolledRef = useRef(false);
  const loadOlderRef = useRef(onLoadOlder);
  loadOlderRef.current = onLoadOlder;
  const activeRef = useRef(active);
  activeRef.current = active;

  const [atBottom, setAtBottom] = useState(true);
  const [scrollTop, setScrollTop] = useState(0);

  // 按日期升序分组（旧日期在上，今天在下）
  const { rows, dateMetaMap, keyToRowIndex } = useMemo(() => {
    const groups = new Map<string, MessageEntry[]>();
    for (const item of filteredItems) {
      const d = item.time?.slice(0, 10) || "未知日期";
      let list = groups.get(d);
      if (!list) {
        list = [];
        groups.set(d, list);
      }
      list.push(item);
    }

    const sortedDates = [...groups.entries()].sort((a, b) => a[0].localeCompare(b[0]));
    const out: FeedRow[] = [];
    const metaMap = new Map<
      string,
      { date: string; count: number; isToday: boolean; collapsed: boolean }
    >();
    const keyIdx = new Map<string, number>();

    if (searchDbCount !== null || activeQuery) {
      out.push({ type: "search-banner", id: "search-banner" });
    }
    if (loaded && hasMore && searchDbCount === null && !activeQuery) {
      out.push({ type: "load-older", id: "load-older" });
    }

    for (const [date, list] of sortedDates) {
      const isToday = date === todayDate;
      const containsUnread = Boolean(
        firstUnreadKey && list.some((it) => it.key === firstUnreadKey),
      );
      const containsFocus = Boolean(focusKey && list.some((it) => it.key === focusKey));
      const collapsed =
        activeQuery || searchDbCount !== null || containsUnread || containsFocus
          ? false
          : toggledDates.has(date)
            ? Boolean(toggledDates.get(date))
            : !isToday;

      metaMap.set(date, { date, count: list.length, isToday, collapsed });
      out.push({
        type: "date",
        id: `date:${date}`,
        date,
        count: list.length,
        isToday,
        collapsed,
      });

      if (!collapsed) {
        for (const item of list) {
          if (firstUnreadKey && item.key === firstUnreadKey) {
            out.push({
              type: "unread",
              id: "unread-divider",
              time: dividerTime,
              date,
            });
          }
          keyIdx.set(item.key, out.length);
          out.push({
            type: "card",
            id: `card:${item.key}`,
            item,
            date,
          });
        }
      }
    }

    return { rows: out, dateMetaMap: metaMap, keyToRowIndex: keyIdx };
  }, [
    filteredItems,
    todayDate,
    toggledDates,
    activeQuery,
    searchDbCount,
    loaded,
    hasMore,
    firstUnreadKey,
    dividerTime,
    focusKey,
  ]);

  const estimateSize = useCallback(
    (index: number) => {
      const row = rows[index];
      if (!row) return 96;
      switch (row.type) {
        case "search-banner":
          return 48;
        case "load-older":
          return 46;
        case "date":
          return 42;
        case "unread":
          return 38;
        case "card": {
          const isOpen = defaultExpanded;
          const imgCount = row.item.images?.length ?? 0;
          if (dense && !isOpen) {
            return imgCount > 0 ? 102 : 68;
          }
          let h = isOpen ? 168 : 108;
          if (imgCount > 0) h += isOpen ? 190 : 104;
          if (isOpen && (row.item.quote_text || row.item.quote_images?.length)) h += 72;
          return h;
        }
      }
    },
    [rows, dense, defaultExpanded],
  );

  const getItemKey = useCallback((index: number) => rows[index]?.id ?? index, [rows]);

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize,
    getItemKey,
    overscan: 8,
  });

  const checkIsAtBottom = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return true;
    return el.scrollHeight - el.scrollTop - el.clientHeight <= BOTTOM_SLACK;
  }, []);

  const scrollToBottomNow = useCallback(
    (smooth = false) => {
      const el = scrollRef.current;
      if (!el) return;
      if (rows.length > 0 && !smooth) {
        virtualizer.scrollToIndex(rows.length - 1, { align: "end", behavior: "auto" });
      }
      el.scrollTo({ top: el.scrollHeight, behavior: smooth ? "smooth" : "auto" });
      onClearPendingBelow();
      setAtBottom(true);
    },
    [rows.length, virtualizer, onClearPendingBelow],
  );

  const scrollToKeyNow = useCallback(
    (key: string): boolean => {
      const idx = keyToRowIndex.get(key);
      if (idx === undefined) return false;
      virtualizer.scrollToIndex(idx, { align: "center", behavior: "auto" });
      return true;
    },
    [keyToRowIndex, virtualizer],
  );

  const capturePrependAnchor = useCallback(() => {
    const el = scrollRef.current;
    const vItems = virtualizer.getVirtualItems();
    if (!el || !vItems.length) return;
    const first =
      vItems.find((vi) => {
        const r = rows[vi.index];
        return r && r.type !== "load-older" && r.type !== "search-banner" && vi.end > el.scrollTop;
      }) ?? vItems[0];
    const row = rows[first.index];
    if (!row) return;
    prependAnchorRef.current = {
      rowId: row.id,
      offsetWithinRow: el.scrollTop - first.start,
      prevTotalSize: virtualizer.getTotalSize(),
      prevScrollTop: el.scrollTop,
    };
  }, [rows, virtualizer]);

  useImperativeHandle(
    ref,
    () => ({
      isAtBottom: checkIsAtBottom,
      markFollowBottom: () => {
        followRef.current = true;
      },
      capturePrependAnchor,
      scrollToBottom: scrollToBottomNow,
      scrollToKey: scrollToKeyNow,
    }),
    [checkIsAtBottom, capturePrependAnchor, scrollToBottomNow, scrollToKeyNow],
  );

  // 顶部加载更早防跳动 + 底部跟随滚动（同步执行于 useLayoutEffect，避免后台标签/失焦时 rAF 不触发）
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;

    if (prependAnchorRef.current) {
      const anchor = prependAnchorRef.current;
      prependAnchorRef.current = null;
      const newIdx = rows.findIndex((r) => r.id === anchor.rowId);
      if (newIdx !== -1) {
        const pair = virtualizer.getOffsetForIndex(newIdx, "start");
        if (pair) {
          el.scrollTop = Math.max(0, pair[0] + anchor.offsetWithinRow);
        } else {
          const delta = virtualizer.getTotalSize() - anchor.prevTotalSize;
          el.scrollTop = Math.max(0, anchor.prevScrollTop + delta);
        }
      }
      setScrollTop(el.scrollTop);
      return;
    }

    if (followRef.current) {
      followRef.current = false;
      if (rows.length > 0) {
        virtualizer.scrollToIndex(rows.length - 1, { align: "end", behavior: "auto" });
      }
      el.scrollTop = el.scrollHeight;
      setScrollTop(el.scrollTop);
      setAtBottom(true);
      onClearPendingBelow();
    }
  }, [rows, virtualizer, onClearPendingBelow]);

  // 切换紧凑模式或默认展开模式时，清空离屏旧高度缓存并立即重测当前挂载行，避免高度错位重叠
  const layoutModeRef = useRef({ dense, defaultExpanded });
  useLayoutEffect(() => {
    const prev = layoutModeRef.current;
    if (prev.dense === dense && prev.defaultExpanded === defaultExpanded) return;
    layoutModeRef.current = { dense, defaultExpanded };

    const el = scrollRef.current;
    const wasAtBottom = checkIsAtBottom();
    virtualizer.measure();
    if (el) {
      const nodes = el.querySelectorAll<HTMLElement>(".vfeed-row[data-index]");
      nodes.forEach((node) => virtualizer.measureElement(node));
      if (wasAtBottom) {
        el.scrollTop = el.scrollHeight;
      }
    }
  }, [dense, defaultExpanded, virtualizer, checkIsAtBottom]);

  // 首屏加载完成后滚到底部（最新在最下方）
  useEffect(() => {
    if (!loaded || initialScrolledRef.current || rows.length === 0) return;
    initialScrolledRef.current = true;
    scrollToBottomNow(false);
    if (document.fonts?.ready) {
      void document.fonts.ready.then(() => {
        if (checkIsAtBottom()) scrollToBottomNow(false);
      });
    }
  }, [loaded, rows.length, scrollToBottomNow, checkIsAtBottom]);

  // 滚动监听：更新是否在底、触发顶部加载更早（非 feed 视图时绝不触发自动加载）
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const onScroll = () => {
      if (!activeRef.current) return;
      setScrollTop(el.scrollTop);
      const bottom = checkIsAtBottom();
      setAtBottom(bottom);
      if (bottom) onClearPendingBelow();
      if (el.scrollTop < 80) {
        loadOlderRef.current();
      }
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => el.removeEventListener("scroll", onScroll);
  }, [checkIsAtBottom, onClearPendingBelow]);

  const virtualItems = virtualizer.getVirtualItems();

  // 计算浮动吸顶日期头：追踪当前视口顶部可见行所属日期
  const stickyDateMeta = useMemo(() => {
    if (!virtualItems.length || scrollTop <= 8) return null;
    const topItem = virtualItems.find((vi) => vi.end > scrollTop + 6) ?? virtualItems[0];
    const row = rows[topItem.index];
    if (!row) return null;
    if (row.type === "search-banner" || row.type === "load-older") return null;
    // 日期头本身正贴在顶部时不再叠一层重复吸顶条
    if (row.type === "date" && topItem.start >= scrollTop - 4) return null;
    return dateMetaMap.get(row.date) ?? null;
  }, [virtualItems, scrollTop, rows, dateMetaMap]);

  // 图片加载后 ResizeObserver 会自动更新该行高度；切勿调用 virtualizer.measure() 清空其余已挂载行的高度缓存
  const handleImageLoad = useCallback(() => {
    if (!checkIsAtBottom()) return;
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
    requestAnimationFrame(() => {
      const cur = scrollRef.current;
      if (cur && checkIsAtBottom()) {
        cur.scrollTop = cur.scrollHeight;
      }
    });
  }, [checkIsAtBottom]);

  const totalSize = virtualizer.getTotalSize();

  return (
    <>
      {stickyDateMeta && (
        <div className="vfeed-sticky-shell">
          <div className="vfeed-sticky-inner">
            <div className="dhead">
              <button type="button" onClick={() => onToggleDate(stickyDateMeta.date)}>
                <span className={`chev${stickyDateMeta.collapsed ? " closed" : ""}`}>
                  {Icons.chev}
                </span>
                <span className="d">
                  {stickyDateMeta.isToday ? "今天" : stickyDateMeta.date}
                </span>
                <span className="wk">
                  {weekdayOf(stickyDateMeta.date)}
                  {stickyDateMeta.isToday ? ` · ${stickyDateMeta.date}` : ""}
                </span>
              </button>
              <span className="n">{stickyDateMeta.count}</span>
              <span className="rule" />
            </div>
          </div>
        </div>
      )}

      <div className="vfeed-scroll" ref={scrollRef}>
        <div className="vfeed-container">
          {!loaded ? (
            <p className="empty">{statusText || "加载中…"}</p>
          ) : rows.length === 0 ? (
            totalItemsCount === 0 && searchDbCount === null ? (
              <p className="empty">暂无动态</p>
            ) : (
              <p className="empty">
                无匹配结果{" "}
                <button type="button" className="link" onClick={onResetFilters}>
                  重置筛选
                </button>
              </p>
            )
          ) : (
            <div className="vfeed-inner" style={{ height: `${totalSize}px` }}>
              {virtualItems.map((virtualRow) => {
                const row = rows[virtualRow.index];
                if (!row) return null;

                const rowCls = [
                  "vfeed-row",
                  row.type === "date" && "is-date",
                  row.type === "load-older" && "is-older",
                  row.type === "search-banner" && "is-banner",
                ]
                  .filter(Boolean)
                  .join(" ");

                return (
                  <div
                    key={row.id}
                    data-index={virtualRow.index}
                    ref={virtualizer.measureElement}
                    className={rowCls}
                    style={{
                      transform: `translateY(${virtualRow.start}px)`,
                    }}
                  >
                    {row.type === "search-banner" && (
                      <div className="search-banner">
                        {searchDbCount !== null ? (
                          <>
                            <span>
                              全库匹配 <b>{filteredItems.length}</b> 条
                              {searchEngine === "fts5" ? " (FTS5)" : ""}
                            </span>
                            <button type="button" className="btn quiet" onClick={onClearSearch}>
                              返回全部
                            </button>
                          </>
                        ) : (
                          <>
                            <span>
                              已载匹配 <b>{filteredItems.length}</b> 条
                            </span>
                            <button
                              type="button"
                              className="btn quiet"
                              disabled={searchBusy}
                              onClick={onDbSearch}
                            >
                              {searchBusy ? "检索中…" : "全库检索 ↵"}
                            </button>
                          </>
                        )}
                      </div>
                    )}

                    {row.type === "load-older" && (
                      <div className="older">
                        <button
                          type="button"
                          className="btn quiet"
                          disabled={olderBusy}
                          onClick={onLoadOlder}
                        >
                          {olderBusy ? "加载中…" : "加载更早"}
                        </button>
                      </div>
                    )}

                    {row.type === "date" && (
                      <div className="dhead">
                        <button type="button" onClick={() => onToggleDate(row.date)}>
                          <span className={`chev${row.collapsed ? " closed" : ""}`}>
                            {Icons.chev}
                          </span>
                          <span className="d">{row.isToday ? "今天" : row.date}</span>
                          <span className="wk">
                            {weekdayOf(row.date)}
                            {row.isToday ? ` · ${row.date}` : ""}
                          </span>
                        </button>
                        <span className="n">{row.count}</span>
                        <span className="rule" />
                      </div>
                    )}

                    {row.type === "unread" && (
                      <div className="unread-divider" role="separator" aria-label="上次看到这里">
                        <span className="line" />
                        <span className="badge">
                          上次看到这里{row.time ? ` (${row.time})` : ""}
                        </span>
                        <span className="line" />
                        <button
                          type="button"
                          className="clear-btn"
                          title="清除标记"
                          onClick={onClearDivider}
                        >
                          ✕
                        </button>
                      </div>
                    )}

                    {row.type === "card" && (
                      <FeedCard
                        item={row.item}
                        color={colorOf(row.item.name)}
                        open={
                          defaultExpanded
                            ? !collapsedKeys.has(row.item.key)
                            : openKey === row.item.key
                        }
                        isNew={newKeys.has(row.item.key)}
                        isFocused={focusKey === row.item.key}
                        dense={dense}
                        kw={activeQuery}
                        stockDict={stockDict}
                        stockRegex={stockRegex}
                        imageUrl={imageUrl}
                        onToggle={onToggleOpen}
                        onOpenImage={onOpenImage}
                        onOpenExternal={onOpenExternal}
                        onImageLoad={handleImageLoad}
                      />
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>

      {(pendingBelow > 0 || !atBottom) && rows.length > 0 && (
        <button
          type="button"
          className="fab"
          title={pendingBelow > 0 ? `${pendingBelow} 条新动态` : "回到底部"}
          onClick={() => scrollToBottomNow(true)}
        >
          {Icons.down}
          {pendingBelow > 0 && <b className="n">{pendingBelow > 99 ? "99+" : pendingBelow}</b>}
        </button>
      )}
    </>
  );
});
