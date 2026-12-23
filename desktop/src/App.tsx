// 谛听桌面端主应用协调组件

import { useCallback, useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState } from "react";
import { getTransport } from "./api/transport";
import { Lightbox, type LightboxState } from "./components/Lightbox";
import { MarketStrip } from "./components/MarketStrip";
import { MineView } from "./components/MineView";
import { SettingsDrawer } from "./components/SettingsDrawer";
import { SideBar } from "./components/SideBar";
import { SummaryView } from "./components/SummaryView";
import { Toast, type ToastMessage } from "./components/Toast";
import { TopBar } from "./components/TopBar";
import { VirtualFeed, type VirtualFeedHandle } from "./components/VirtualFeed";
import { feedReducer, initialFeedState, UNGROUPED } from "./store/feedStore";
import {
  applyTheme,
  applyWebZoom,
  clampUiZoom,
  loadCollapsedDates,
  loadDefaultExpanded,
  loadDense,
  loadDividerTime,
  loadFilter,
  loadGroupFold,
  loadLastSeenKey,
  loadRail,
  loadShowMarket,
  loadTheme,
  loadView,
  loadWebZoom,
  nextTheme,
  saveCollapsedDates,
  saveDefaultExpanded,
  saveDense,
  saveDividerTime,
  saveFilter,
  saveGroupFold,
  saveLastSeenKey,
  saveRail,
  saveShowMarket,
  saveTheme,
  saveView,
  saveWebZoom,
  UI_ZOOM_STEP,
} from "./store/prefs";
import type {
  AppView,
  DesktopSettings,
  FilterState,
  FocusItemPayload,
  ManageConfigResp,
  MessageEntry,
  MySyncState,
  ThemeMode,
} from "./types/domain";
import { nowTimeHM, todayStr } from "./utils/content";
import { playSound, resolveBatchSound } from "./utils/sound";
import { IncrementalStockDict } from "./utils/stock";

const NEW_MARK_MS = 3000;
const FOCUS_PULSE_MS = 3000;

function matchesFilter(
  item: MessageEntry,
  filter: FilterState,
  groupOfUser: Record<string, string>,
  hiddenUsers: Set<string>,
): boolean {
  if (filter.user) {
    if (item.name !== filter.user) return false;
  } else if (hiddenUsers.has(item.name)) {
    return false;
  }
  if (filter.group) {
    const userGroup = groupOfUser[item.name] || "";
    const targetGroup = filter.group === UNGROUPED ? "" : filter.group;
    if (userGroup !== targetGroup) return false;
  }
  if (filter.kindOff.has(item.kind)) return false;
  return true;
}

export function App() {
  const transport = useMemo(() => getTransport(), []);
  const [state, dispatch] = useReducer(feedReducer, initialFeedState);

  // 本地持久化偏好
  const [view, setView] = useState<AppView>(() => loadView());
  const [rail, setRail] = useState<boolean>(() => loadRail());
  const [theme, setTheme] = useState<ThemeMode>(() => loadTheme());
  const [dense, setDense] = useState<boolean>(() => loadDense());
  const [defaultExpanded, setDefaultExpanded] = useState<boolean>(() => loadDefaultExpanded());
  const [showMarket, setShowMarket] = useState<boolean>(() => loadShowMarket());
  const [webZoom, setWebZoom] = useState<number>(() => loadWebZoom());
  const [filter, setFilter] = useState<FilterState>(() => loadFilter());
  const [groupFold, setGroupFold] = useState<Set<string>>(() => loadGroupFold());
  const [toggledDates, setToggledDates] = useState<Map<string, boolean>>(() =>
    loadCollapsedDates(),
  );

  // 界面交互状态
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [mySync, setMySync] = useState<MySyncState | null>(null);
  const [openKey, setOpenKey] = useState<string | null>(null);
  const [collapsedKeys, setCollapsedKeys] = useState<Set<string>>(() => new Set());
  const [newKeys, setNewKeys] = useState<Set<string>>(() => new Set());
  const [pendingBelow, setPendingBelow] = useState(0);
  const [olderBusy, setOlderBusy] = useState(false);
  const [lightbox, setLightbox] = useState<LightboxState | null>(null);
  const [toastMsg, setToastMsg] = useState<ToastMessage | null>(null);

  // 搜索状态
  const [query, setQuery] = useState("");
  const [searchDb, setSearchDb] = useState<MessageEntry[] | null>(null);
  const [searchEngine, setSearchEngine] = useState<"fts5" | "like" | null>(null);
  const [searchBusy, setSearchBusy] = useState(false);
  const searchInputRef = useRef<HTMLInputElement>(null);

  // 未读断点线（持久化到 localStorage）
  const lastSeenKeyRef = useRef<string | null>(loadLastSeenKey());
  const leaveTimeRef = useRef<string | null>(loadDividerTime());
  const [firstUnreadKey, setFirstUnreadKey] = useState<string | null>(null);
  const [dividerTime, setDividerTime] = useState<string | null>(() => loadDividerTime());
  const restoredUnreadRef = useRef(false);

  // 通知点击定位队列
  const pendingFocusKeyRef = useRef<string | null>(null);
  const [focusNonce, setFocusNonce] = useState(0);
  const focusTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  // 虚拟列表句柄与常用最新值引用（避免事件回调重复订阅）
  const feedRef = useRef<VirtualFeedHandle>(null);
  const toastTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const stateRef = useRef(state);
  stateRef.current = state;
  const filterRef = useRef(filter);
  filterRef.current = filter;

  const todayDate = todayStr();

  // 同步本地偏好
  useEffect(() => saveView(view), [view]);
  useEffect(() => saveRail(rail), [rail]);
  useEffect(() => {
    applyTheme(theme);
    saveTheme(theme);
  }, [theme]);
  useEffect(() => saveDense(dense), [dense]);
  useEffect(() => saveDefaultExpanded(defaultExpanded), [defaultExpanded]);
  useEffect(() => saveShowMarket(showMarket), [showMarket]);
  useEffect(() => {
    if (!transport.isDesktop) {
      applyWebZoom(webZoom);
      saveWebZoom(webZoom);
    }
  }, [transport.isDesktop, webZoom]);
  useEffect(() => saveFilter(filter), [filter]);
  useEffect(() => saveGroupFold(groupFold), [groupFold]);
  useEffect(() => saveCollapsedDates(toggledDates, todayDate), [toggledDates, todayDate]);

  const toast = useCallback((text: string, kind: "info" | "error" = "info") => {
    setToastMsg({ text, kind });
    if (toastTimerRef.current) clearTimeout(toastTimerRef.current);
    toastTimerRef.current = setTimeout(() => setToastMsg(null), 2600);
  }, []);

  // 用户名映射（分组、隐藏、颜色）
  const groupOfUser = useMemo(() => {
    const map: Record<string, string> = {};
    for (const u of state.users) map[u.name] = u.group || "";
    return map;
  }, [state.users]);
  const groupOfRef = useRef(groupOfUser);
  groupOfRef.current = groupOfUser;

  const hiddenUsers = useMemo(() => {
    const set = new Set<string>();
    for (const u of state.users) {
      if (u.hidden) set.add(u.name);
    }
    return set;
  }, [state.users]);
  const hiddenRef = useRef(hiddenUsers);
  hiddenRef.current = hiddenUsers;

  const colorMap = useMemo(() => {
    const map: Record<string, string> = {};
    for (const u of state.users) {
      if (u.color) map[u.name] = u.color;
    }
    return map;
  }, [state.users]);
  const colorOf = useCallback((name: string) => colorMap[name], [colorMap]);

  // 增量股票词典（仅扫描新到达条目，避免全表重扫）
  const stockCacheRef = useRef<IncrementalStockDict | null>(null);
  if (!stockCacheRef.current) {
    stockCacheRef.current = new IncrementalStockDict();
  }
  const stockSnapshot = useMemo(
    () => stockCacheRef.current!.ingest(state.items),
    [state.items],
  );

  // 未读数同步到窗口标题与系统托盘图标角标
  useEffect(() => {
    document.title = state.unreadCount > 0 ? `(${state.unreadCount}) 谛听` : "谛听";
    void transport.setUnreadBadge(state.unreadCount).catch(() => {});
  }, [state.unreadCount, transport]);

  // 首次快照加载完成后，尝试根据持久化的 lastSeenKey 恢复未读断点线
  useEffect(() => {
    if (!state.loaded || restoredUnreadRef.current || state.items.length === 0) return;
    restoredUnreadRef.current = true;
    const savedKey = lastSeenKeyRef.current;
    if (savedKey) {
      const idx = state.items.findIndex((it) => it.key === savedKey);
      if (idx !== -1 && idx < state.items.length - 1) {
        setFirstUnreadKey(state.items[idx + 1].key);
        setDividerTime(leaveTimeRef.current);
        return;
      }
    }
    const latest = state.items[state.items.length - 1];
    if (latest) {
      lastSeenKeyRef.current = latest.key;
      saveLastSeenKey(latest.key);
    }
  }, [state.loaded, state.items]);

  // 监听窗口失焦/隐藏与恢复聚焦：记录未读断点并清零托盘未读数
  useEffect(() => {
    const recordLeave = () => {
      const items = stateRef.current.items;
      const latest = items[items.length - 1];
      if (!latest) return;
      const tm = nowTimeHM();
      lastSeenKeyRef.current = latest.key;
      leaveTimeRef.current = tm;
      saveLastSeenKey(latest.key);
      saveDividerTime(tm);
    };

    const handleReturn = () => {
      if (document.visibilityState !== "visible") return;
      dispatch({ type: "set_unread", count: 0 });
      const items = stateRef.current.items;
      const seenKey = lastSeenKeyRef.current;
      if (seenKey && items.length > 0) {
        const idx = items.findIndex((i) => i.key === seenKey);
        if (idx !== -1 && idx < items.length - 1) {
          const t = leaveTimeRef.current || nowTimeHM();
          setFirstUnreadKey(items[idx + 1].key);
          setDividerTime(t);
          saveDividerTime(t);
        }
      }
      const latest = items[items.length - 1];
      if (latest) {
        lastSeenKeyRef.current = latest.key;
        saveLastSeenKey(latest.key);
      }
    };

    const onVisibility = () => {
      if (document.visibilityState === "hidden") recordLeave();
      else handleReturn();
    };

    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("blur", recordLeave);
    window.addEventListener("focus", handleReturn);
    return () => {
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("blur", recordLeave);
      window.removeEventListener("focus", handleReturn);
    };
  }, []);

  const uiZoom = transport.isDesktop ? clampUiZoom(state.desktop.ui_zoom) : webZoom;
  const uiZoomRef = useRef(uiZoom);
  uiZoomRef.current = uiZoom;

  const handleChangeUiZoom = useCallback(
    async (nextPct: number, showToast = false) => {
      const clamped = clampUiZoom(nextPct);
      if (transport.isDesktop) {
        try {
          const updated = await transport.updateDesktopSettings({ ui_zoom: clamped });
          dispatch({ type: "desktop", desktop: updated });
          if (showToast) toast(`界面缩放 ${updated.ui_zoom}%`);
        } catch (e) {
          toast(`缩放设置失败：${(e as Error).message}`, "error");
        }
      } else {
        setWebZoom(clamped);
        if (showToast) toast(`界面缩放 ${clamped}%`);
      }
    },
    [transport, toast],
  );

  // 全局快捷键：/ 聚焦搜索框，Ctrl + +/-/0 调节界面缩放
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey) {
        if (e.key === "=" || e.key === "+") {
          e.preventDefault();
          void handleChangeUiZoom(uiZoomRef.current + UI_ZOOM_STEP, true);
          return;
        }
        if (e.key === "-") {
          e.preventDefault();
          void handleChangeUiZoom(uiZoomRef.current - UI_ZOOM_STEP, true);
          return;
        }
        if (e.key === "0") {
          e.preventDefault();
          void handleChangeUiZoom(100, true);
          return;
        }
      }
      if (e.key !== "/") return;
      const tag = document.activeElement?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      e.preventDefault();
      searchInputRef.current?.focus();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [handleChangeUiZoom]);

  // 响应原生通知点击定位（diting:focus_item）
  const handleFocusItem = useCallback(
    async (payload: FocusItemPayload) => {
      if (!payload?.key) return;
      const targetKey = payload.key;

      // 1. 切回动态列表并清空搜索与可能阻挡目标卡片的筛选条件
      setView("feed");
      setQuery("");
      setSearchDb(null);
      setSearchEngine(null);
      setFilter({ user: null, group: null, kindOff: new Set() });

      // 2. 若目标不在当前列表，通过 get_item_by_key 补载
      let targetTime = payload.time || "";
      if (!stateRef.current.keys.has(targetKey)) {
        try {
          const fetched = await transport.getItemByKey(targetKey);
          if (fetched) {
            dispatch({ type: "upsert_item", item: fetched });
            targetTime = fetched.time || targetTime;
          }
        } catch {
          // 补载失败则忽略
        }
      } else {
        const existing = stateRef.current.items.find((it) => it.key === targetKey);
        if (existing?.time) targetTime = existing.time;
      }

      // 3. 展开目标所在日期
      if (targetTime && targetTime.length >= 10) {
        const d = targetTime.slice(0, 10);
        setToggledDates((prev) => {
          const next = new Map(prev);
          next.set(d, false);
          return next;
        });
      }

      // 4. 展开该卡片并触发 3 秒脉冲高亮
      setOpenKey(targetKey);
      setCollapsedKeys((prev) => {
        if (!prev.has(targetKey)) return prev;
        const next = new Set(prev);
        next.delete(targetKey);
        return next;
      });
      dispatch({ type: "set_focus", key: targetKey });
      if (focusTimerRef.current) clearTimeout(focusTimerRef.current);
      focusTimerRef.current = setTimeout(() => {
        dispatch({ type: "set_focus", key: null });
      }, FOCUS_PULSE_MS);

      // 5. 等列表重排后居中滚动到目标卡片
      pendingFocusKeyRef.current = targetKey;
      setFocusNonce((n) => n + 1);
    },
    [transport],
  );

  // 在目标卡片进入虚拟行后居中滚动定位
  useEffect(() => {
    const targetKey = pendingFocusKeyRef.current;
    if (!targetKey || view !== "feed") return;
    const scrolled = feedRef.current?.scrollToKey(targetKey);
    if (scrolled) {
      pendingFocusKeyRef.current = null;
      const t = setTimeout(() => {
        feedRef.current?.scrollToKey(targetKey);
      }, 90);
      return () => clearTimeout(t);
    }
  }, [focusNonce, view, state.items, filter, toggledDates, searchDb]);

  // 从日报/我的切回动态流时恢复滚到底部（若正在执行通知定位则不覆盖）
  useLayoutEffect(() => {
    if (view === "feed" && state.loaded && !pendingFocusKeyRef.current) {
      feedRef.current?.scrollToBottom(false);
    }
  }, [view, state.loaded]);

  // 收到新动态：去重追加、标记「新」、未读统计、底部跟随、按关注等级播放 1 声提示音
  const handleIncomingNew = useCallback((entries: MessageEntry[]) => {
    const fresh = (entries || []).filter((e) => e && e.key);
    if (!fresh.length) return;

    const wasAtBottom = feedRef.current ? feedRef.current.isAtBottom() : true;
    dispatch({ type: "append", items: fresh, countNew: true });

    setNewKeys((prev) => {
      const next = new Set(prev);
      for (const e of fresh) next.add(e.key);
      return next;
    });
    setTimeout(() => {
      setNewKeys((prev) => {
        const next = new Set(prev);
        for (const e of fresh) next.delete(e.key);
        return next;
      });
    }, NEW_MARK_MS);

    const visibleCount = fresh.filter((e) =>
      matchesFilter(e, filterRef.current, groupOfRef.current, hiddenRef.current),
    ).length;

    const isBackground = document.visibilityState !== "visible" || !document.hasFocus();
    if (isBackground && visibleCount > 0) {
      dispatch({ type: "inc_unread", delta: visibleCount });
    }

    if (wasAtBottom) {
      feedRef.current?.markFollowBottom();
    } else if (visibleCount > 0) {
      setPendingBelow((n) => n + visibleCount);
    }

    const soundId = resolveBatchSound(fresh, stateRef.current.users, stateRef.current.desktop);
    if (soundId) {
      playSound(soundId, stateRef.current.desktop.sound_volume);
    }
  }, []);

  // 启动：拉取首屏快照并订阅所有后端事件
  useEffect(() => {
    let alive = true;
    let unlisten: (() => void) | null = null;

    transport
      .getSnapshot({ limit: 300 })
      .then((snap) => {
        if (alive) dispatch({ type: "snapshot", data: snap });
      })
      .catch((err) => {
        if (alive) {
          toast(`初始化失败：${(err as Error).message}`, "error");
        }
      });

    transport
      .subscribe({
        onHistory: (items) => {
          if (alive) dispatch({ type: "append", items });
        },
        onNew: (items) => {
          if (alive) handleIncomingNew(items);
        },
        onStatus: (status) => {
          if (alive) dispatch({ type: "status", status });
        },
        onMarket: (market) => {
          if (alive) dispatch({ type: "market", market });
        },
        onConfig: (payload) => {
          if (alive) dispatch({ type: "config", payload });
        },
        onCleared: () => {
          if (alive) {
            dispatch({ type: "cleared" });
            setPendingBelow(0);
          }
        },
        onFocusItem: (payload) => {
          if (alive) void handleFocusItem(payload);
        },
        onDesktopChanged: (desktop) => {
          if (alive) dispatch({ type: "desktop", desktop });
        },
        onMySync: (syncState) => {
          if (alive) setMySync(syncState);
        },
        onConnectionChange: (connected) => {
          if (alive) dispatch({ type: "connected", value: connected });
        },
        onReconnect: () => {
          if (!alive) return;
          transport
            .getSnapshot({ limit: 300 })
            .then((snap) => {
              if (alive) dispatch({ type: "snapshot", data: snap });
            })
            .catch(() => {});
        },
      })
      .then((u) => {
        if (alive) unlisten = u;
        else u();
      })
      .catch(() => {});

    return () => {
      alive = false;
      unlisten?.();
    };
  }, [transport, handleIncomingNew, handleFocusItem, toast]);

  // 顶部加载更早历史（防跳动锚定）
  const loadOlder = useCallback(async () => {
    if (olderBusy || !state.hasMore || searchDb !== null || query.trim()) return;
    const first = state.items[0];
    setOlderBusy(true);
    try {
      const resp = await transport.loadOlder({
        before: first ? first.time : "9999-99-99 99:99:99",
        before_key: first?.key,
        limit: 200,
      });
      feedRef.current?.capturePrependAnchor();
      dispatch({ type: "older", items: resp.items || [], hasMore: Boolean(resp.has_more) });
      if (!resp.items?.length) toast("已到最早记录");
    } catch (e) {
      toast(`加载失败：${(e as Error).message}`, "error");
    } finally {
      setOlderBusy(false);
    }
  }, [olderBusy, state.hasMore, state.items, searchDb, query, transport, toast]);

  // 全库 FTS5 / LIKE 检索
  const handleDbSearch = useCallback(async () => {
    const q = query.trim();
    if (!q) return;
    setSearchBusy(true);
    try {
      const resp = await transport.searchMessages({
        query: q,
        limit: 200,
        user: filter.user || undefined,
      });
      setSearchDb(resp.items || []);
      setSearchEngine(resp.engine || "like");
      if (!resp.items?.length) toast("无匹配结果");
    } catch (e) {
      toast(`搜索失败：${(e as Error).message}`, "error");
    } finally {
      setSearchBusy(false);
    }
  }, [query, filter.user, transport, toast]);

  const clearSearch = useCallback(() => {
    setQuery("");
    setSearchDb(null);
    setSearchEngine(null);
  }, []);

  const resetFilters = useCallback(() => {
    clearSearch();
    setFilter({ user: null, group: null, kindOff: new Set() });
  }, [clearSearch]);

  // 顶栏动作回调
  const handleToggleAlwaysOnTop = useCallback(async () => {
    const next = !state.desktop.always_on_top;
    try {
      const confirmed = await transport.setAlwaysOnTop(next);
      dispatch({
        type: "desktop",
        desktop: { ...state.desktop, always_on_top: confirmed },
      });
    } catch (e) {
      toast(`置顶切换失败：${(e as Error).message}`, "error");
    }
  }, [state.desktop, transport, toast]);

  const handleToggleSound = useCallback(async () => {
    const next = !state.desktop.sound_enabled;
    if (!next) {
      void transport.controlMonitor({ action: "stop_tts" }).catch(() => {});
    }
    try {
      const updated = await transport.updateDesktopSettings({ sound_enabled: next });
      dispatch({ type: "desktop", desktop: updated });
    } catch (e) {
      toast(`切换提示音失败：${(e as Error).message}`, "error");
    }
  }, [state.desktop.sound_enabled, transport, toast]);

  const handleToggleRun = useCallback(async () => {
    const action = state.status.running ? "stop" : "start";
    try {
      await transport.controlMonitor({ action });
    } catch (e) {
      toast(`操作失败：${(e as Error).message}`, "error");
    }
  }, [state.status.running, transport, toast]);

  const handleClearList = useCallback(async () => {
    if (!window.confirm("清空当前列表？")) return;
    try {
      await transport.controlMonitor({ action: "clear" });
      toast("已清空列表");
    } catch (e) {
      toast(`清空失败：${(e as Error).message}`, "error");
    }
  }, [transport, toast]);

  const handleCycleTheme = useCallback(() => {
    setTheme((t) => nextTheme(t));
  }, []);

  // 侧栏交互回调
  const handleSelectAll = useCallback(() => {
    setFilter((f) => ({ ...f, user: null, group: null }));
  }, []);

  const handleSelectUser = useCallback((name: string) => {
    setFilter((f) => ({ ...f, group: null, user: f.user === name ? null : name }));
  }, []);

  const handleSelectGroup = useCallback((groupName: string) => {
    setFilter((f) => ({ ...f, user: null, group: f.group === groupName ? null : groupName }));
  }, []);

  const handleToggleGroupFold = useCallback((groupName: string) => {
    setGroupFold((prev) => {
      const next = new Set(prev);
      if (next.has(groupName)) next.delete(groupName);
      else next.add(groupName);
      return next;
    });
  }, []);

  const handleToggleKind = useCallback((kind: string) => {
    setFilter((f) => {
      const next = new Set(f.kindOff);
      if (next.has(kind)) next.delete(kind);
      else next.add(kind);
      return { ...f, kindOff: next };
    });
  }, []);

  // 日期折叠与卡片展开
  const handleToggleDate = useCallback(
    (date: string) => {
      setToggledDates((prev) => {
        const next = new Map(prev);
        const cur = prev.has(date) ? Boolean(prev.get(date)) : date !== todayDate;
        next.set(date, !cur);
        return next;
      });
    },
    [todayDate],
  );

  const handleToggleDefaultExpanded = useCallback(() => {
    setDefaultExpanded((v) => !v);
    setOpenKey(null);
    setCollapsedKeys(new Set());
  }, []);

  const handleToggleOpen = useCallback(
    (key: string) => {
      if (defaultExpanded) {
        setCollapsedKeys((prev) => {
          const next = new Set(prev);
          if (next.has(key)) next.delete(key);
          else next.add(key);
          return next;
        });
      } else {
        setOpenKey((cur) => (cur === key ? null : key));
      }
    },
    [defaultExpanded],
  );

  const handleOpenImage = useCallback((images: string[], index: number) => {
    setLightbox({ images, index });
  }, []);

  const handleOpenExternal = useCallback(
    (url: string) => {
      void transport.openExternalUrl(url).catch((e) => {
        toast(`打开链接失败：${(e as Error).message}`, "error");
      });
    },
    [transport, toast],
  );

  const handleImageUrl = useCallback(
    (remoteUrl: string) => transport.imageUrl(remoteUrl),
    [transport],
  );

  const handleClearPendingBelow = useCallback(() => {
    setPendingBelow(0);
  }, []);

  const handleClearDivider = useCallback(() => {
    setFirstUnreadKey(null);
    setDividerTime(null);
    saveDividerTime(null);
  }, []);

  const handleConfigSaved = useCallback((resp: ManageConfigResp) => {
    dispatch({ type: "config", payload: resp });
  }, []);

  const handleDesktopUpdated = useCallback((desktop: DesktopSettings) => {
    dispatch({ type: "desktop", desktop });
  }, []);

  // 今日统计
  const todayStats = useMemo(() => {
    const counts: Record<string, number> = {};
    let all = 0;
    for (const it of state.items) {
      if (it.time?.startsWith(todayDate)) {
        counts[it.name] = (counts[it.name] || 0) + 1;
        if (!hiddenUsers.has(it.name)) all += 1;
      }
    }
    return { counts, all };
  }, [state.items, todayDate, hiddenUsers]);

  // 列表过滤（实时本地过滤 + 全库搜索结果切换）
  const activeQuery = query.trim();
  const shown = useMemo(
    () => state.items.filter((it) => matchesFilter(it, filter, groupOfUser, hiddenUsers)),
    [state.items, filter, groupOfUser, hiddenUsers],
  );

  const filteredItems = useMemo(() => {
    if (searchDb !== null) {
      return filter.user ? searchDb : searchDb.filter((it) => !hiddenUsers.has(it.name));
    }
    if (!activeQuery) return shown;
    const q = activeQuery.toLowerCase();
    return shown.filter(
      (it) =>
        (it.content && it.content.toLowerCase().includes(q)) ||
        (it.name && it.name.toLowerCase().includes(q)) ||
        (it.bar && it.bar.toLowerCase().includes(q)) ||
        (it.quote_text && it.quote_text.toLowerCase().includes(q)),
    );
  }, [searchDb, activeQuery, shown, filter.user, hiddenUsers]);

  const filtering = Boolean(
    filter.user || filter.group || filter.kindOff.size > 0 || activeQuery || searchDb !== null,
  );

  const appCls = [
    "app",
    transport.isDesktop && "is-desktop",
    rail && "rail",
    dense && "dense",
    showMarket && "with-mkt",
    lightbox && "lb-open",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <div className={appCls}>
      {showMarket && (
        <MarketStrip
          data={state.market}
          onHide={() => setShowMarket(false)}
          isDesktop={transport.isDesktop}
        />
      )}

      <TopBar
        isDesktop={transport.isDesktop}
        showWindowControls={transport.isDesktop && !showMarket}
        view={view}
        onSwitchView={setView}
        rail={rail}
        onToggleRail={() => setRail((r) => !r)}
        status={state.status}
        connected={state.connected}
        loaded={state.loaded}
        query={query}
        onQueryChange={(v) => {
          setQuery(v);
          if (searchDb !== null) {
            setSearchDb(null);
            setSearchEngine(null);
          }
        }}
        onDbSearch={handleDbSearch}
        onClearSearch={clearSearch}
        searchInputRef={searchInputRef}
        alwaysOnTop={state.desktop.always_on_top}
        onToggleAlwaysOnTop={handleToggleAlwaysOnTop}
        soundEnabled={state.desktop.sound_enabled}
        onToggleSound={handleToggleSound}
        dense={dense}
        onToggleDense={() => setDense((d) => !d)}
        defaultExpanded={defaultExpanded}
        onToggleDefaultExpanded={handleToggleDefaultExpanded}
        theme={theme}
        onCycleTheme={handleCycleTheme}
        showMarket={showMarket}
        onToggleMarket={() => setShowMarket((v) => !v)}
        onToggleRun={handleToggleRun}
        onOpenSettings={() => setSettingsOpen(true)}
        onClearList={handleClearList}
      />

      <SideBar
        users={state.users}
        groups={state.groups}
        config={state.config}
        filter={filter}
        groupFold={groupFold}
        todayCounts={todayStats.counts}
        todayAllCount={todayStats.all}
        totalCount={state.totalCount}
        loadedCount={state.items.length}
        shownCount={filteredItems.length}
        filtering={filtering}
        onSelectAll={handleSelectAll}
        onSelectUser={handleSelectUser}
        onSelectGroup={handleSelectGroup}
        onToggleGroupFold={handleToggleGroupFold}
        onToggleKind={handleToggleKind}
      />

      <main className="main">
        {state.loaded && !state.connected && (
          <div className="banner">连接已断开，正在重连…</div>
        )}

        {view === "summary" && state.loaded && (
          <SummaryView
            transport={transport}
            users={state.users}
            initialUser={filter.user}
            toast={toast}
          />
        )}

        {view === "mine" && state.loaded && (
          <MineView
            transport={transport}
            users={state.users}
            syncEvent={mySync}
            toast={toast}
            stockDict={stockSnapshot.dict}
            stockRegex={stockSnapshot.regex}
            onOpenExternal={handleOpenExternal}
          />
        )}

        <div className="feed-stage" hidden={view !== "feed"}>
          <VirtualFeed
            ref={feedRef}
            active={view === "feed"}
            loaded={state.loaded}
            statusText={state.status.text}
            totalItemsCount={state.items.length}
            filteredItems={filteredItems}
            hasMore={state.hasMore}
            olderBusy={olderBusy}
            todayDate={todayDate}
            toggledDates={toggledDates}
            onToggleDate={handleToggleDate}
            colorOf={colorOf}
            openKey={openKey}
            defaultExpanded={defaultExpanded}
            collapsedKeys={collapsedKeys}
            onToggleOpen={handleToggleOpen}
            newKeys={newKeys}
            focusKey={state.focusKey}
            dense={dense}
            activeQuery={activeQuery}
            searchDbCount={searchDb !== null ? searchDb.length : null}
            searchEngine={searchEngine}
            searchBusy={searchBusy}
            onDbSearch={handleDbSearch}
            onClearSearch={clearSearch}
            onResetFilters={resetFilters}
            onLoadOlder={loadOlder}
            firstUnreadKey={firstUnreadKey}
            dividerTime={dividerTime}
            onClearDivider={handleClearDivider}
            pendingBelow={pendingBelow}
            onClearPendingBelow={handleClearPendingBelow}
            stockDict={stockSnapshot.dict}
            stockRegex={stockSnapshot.regex}
            imageUrl={handleImageUrl}
            onOpenImage={handleOpenImage}
            onOpenExternal={handleOpenExternal}
          />
        </div>
      </main>

      {settingsOpen && (
        <SettingsDrawer
          transport={transport}
          users={state.users}
          groups={state.groups}
          config={state.config}
          desktop={state.desktop}
          uiZoom={uiZoom}
          onChangeUiZoom={(pct) => void handleChangeUiZoom(pct)}
          onClose={() => setSettingsOpen(false)}
          onConfigSaved={handleConfigSaved}
          onDesktopUpdated={handleDesktopUpdated}
          toast={toast}
        />
      )}

      {lightbox && (
        <Lightbox
          state={lightbox}
          imageUrl={handleImageUrl}
          onClose={() => setLightbox(null)}
          onIndex={(idx) => setLightbox((lb) => (lb ? { ...lb, index: idx } : null))}
        />
      )}

      <Toast msg={toastMsg} />
    </div>
  );
}
