// 核心动态流与配置状态机（Reducer 驱动，按 (time, key) 升序去重）

import { DEFAULT_APP_CONFIG, DEFAULT_DESKTOP_SETTINGS } from "../api/httpTransport";
import type {
  AppConfig,
  ConfigEventPayload,
  DesktopSettings,
  GroupConfig,
  MarketPayload,
  MessageEntry,
  SnapshotPayload,
  StatusPayload,
  UserConfig,
  WatchPriority,
} from "../types/domain";

// 侧栏「未分组」桶筛选哨兵值（全角括号避免与自定义组名冲突）
export const UNGROUPED = "（未分组）";

// 16 色中国传统色板（与 web/app.js 保持一致）
export const PALETTE: ReadonlyArray<readonly [string, string]> = [
  ["胭脂", "#C02C38"],
  ["朱红", "#ED5126"],
  ["橘橙", "#F97D1C"],
  ["土黄", "#D6A01D"],
  ["赭石", "#9A6A3A"],
  ["草绿", "#6A8C2C"],
  ["孔雀绿", "#229453"],
  ["竹绿", "#1BA784"],
  ["翠蓝", "#1E9EB3"],
  ["群青", "#1772B4"],
  ["宝蓝", "#4B5CC4"],
  ["雪青", "#8076A3"],
  ["青莲", "#8B2671"],
  ["品红", "#EF3473"],
  ["海棠", "#DB5A6B"],
  ["青灰", "#5A6E7F"],
];

export const KINDS: Record<string, { fg: string; bg: string }> = {
  发帖: { fg: "var(--k-post-fg)", bg: "var(--k-post-bg)" },
  评论: { fg: "var(--k-reply-fg)", bg: "var(--k-reply-bg)" },
  转发: { fg: "var(--k-repost-fg)", bg: "var(--k-repost-bg)" },
  追加: { fg: "var(--k-append-fg)", bg: "var(--k-append-bg)" },
  推文: { fg: "var(--k-reply-fg)", bg: "var(--k-reply-bg)" },
  转推: { fg: "var(--k-repost-fg)", bg: "var(--k-repost-bg)" },
};

export const FILTER_KINDS = ["发帖", "评论", "转发", "追加"] as const;

export const PRIORITY_LABELS: Record<WatchPriority, string> = {
  high: "高优",
  normal: "普通",
  low: "低优",
};

export interface FeedState {
  items: MessageEntry[];
  keys: Set<string>;
  hasMore: boolean;
  totalCount: number;
  status: StatusPayload;
  users: UserConfig[];
  groups: GroupConfig[];
  config: AppConfig;
  desktop: DesktopSettings;
  market: MarketPayload | null;
  loaded: boolean;
  connected: boolean;
  focusKey: string | null;
  unreadCount: number;
}

export const initialFeedState: FeedState = {
  items: [],
  keys: new Set<string>(),
  hasMore: false,
  totalCount: 0,
  status: {
    text: "连接中…",
    running: false,
    last_check: "",
    last_success_at: null,
    mode: "live",
    health: null,
  },
  users: [],
  groups: [],
  config: { ...DEFAULT_APP_CONFIG },
  desktop: { ...DEFAULT_DESKTOP_SETTINGS },
  market: null,
  loaded: false,
  connected: true,
  focusKey: null,
  unreadCount: 0,
};

export type FeedAction =
  | { type: "snapshot"; data: SnapshotPayload }
  | { type: "append"; items: MessageEntry[]; countNew?: boolean }
  | { type: "older"; items: MessageEntry[]; hasMore: boolean }
  | { type: "upsert_item"; item: MessageEntry }
  | { type: "status"; status: StatusPayload }
  | { type: "market"; market: MarketPayload }
  | { type: "config"; payload: ConfigEventPayload }
  | { type: "desktop"; desktop: DesktopSettings }
  | { type: "cleared" }
  | { type: "connected"; value: boolean }
  | { type: "set_focus"; key: string | null }
  | { type: "set_unread"; count: number }
  | { type: "inc_unread"; delta: number };

/** 按 (time, key) 严格升序比较（旧在上、最新在下） */
export function compareEntryAsc(a: MessageEntry, b: MessageEntry): number {
  if (a.time < b.time) return -1;
  if (a.time > b.time) return 1;
  if (a.key < b.key) return -1;
  if (a.key > b.key) return 1;
  return 0;
}

interface MergeResult {
  items: MessageEntry[];
  keys: Set<string>;
  added: number;
}

function mergeItems(
  existing: MessageEntry[],
  existingKeys: Set<string>,
  incoming: MessageEntry[],
): MergeResult | null {
  let added = 0;
  let next: MessageEntry[] | null = null;
  let nextKeys: Set<string> | null = null;

  for (const e of incoming) {
    if (!e || !e.key) continue;
    const keysRef = nextKeys ?? existingKeys;
    if (keysRef.has(e.key)) continue;
    if (!next) {
      next = existing.slice();
      nextKeys = new Set(existingKeys);
    }
    nextKeys!.add(e.key);
    next.push(e);
    added += 1;
  }

  if (!next || !nextKeys || added === 0) return null;
  next.sort(compareEntryAsc);
  return { items: next, keys: nextKeys, added };
}

export function feedReducer(state: FeedState, action: FeedAction): FeedState {
  switch (action.type) {
    case "snapshot": {
      const incoming = (action.data.items || []).slice().sort(compareEntryAsc);
      // 已加载后再拉快照（例如重连补漏）时保留已翻出的更早历史，采用合并策略
      const merged = state.loaded ? mergeItems(state.items, state.keys, incoming) : null;
      const items = state.loaded ? (merged ? merged.items : state.items) : incoming;
      const keys = state.loaded
        ? merged
          ? merged.keys
          : state.keys
        : new Set(incoming.map((i) => i.key));

      return {
        ...state,
        items,
        keys,
        hasMore: state.loaded ? state.hasMore : Boolean(action.data.has_more),
        totalCount: Math.max(action.data.total_count ?? items.length, items.length),
        status: action.data.status ?? state.status,
        users: action.data.users ?? state.users,
        groups: action.data.groups ?? state.groups,
        config: action.data.config ?? state.config,
        desktop: action.data.desktop ?? state.desktop,
        market: action.data.market ?? state.market,
        loaded: true,
      };
    }

    case "append": {
      const merged = mergeItems(state.items, state.keys, action.items);
      if (!merged) return state;
      const nextTotal = action.countNew
        ? Math.max(state.totalCount + merged.added, merged.items.length)
        : Math.max(state.totalCount, merged.items.length);
      return {
        ...state,
        items: merged.items,
        keys: merged.keys,
        totalCount: nextTotal,
      };
    }

    case "older": {
      const merged = mergeItems(state.items, state.keys, action.items);
      return {
        ...state,
        items: merged ? merged.items : state.items,
        keys: merged ? merged.keys : state.keys,
        totalCount: merged ? Math.max(state.totalCount, merged.items.length) : state.totalCount,
        hasMore: action.hasMore,
      };
    }

    case "upsert_item": {
      const merged = mergeItems(state.items, state.keys, [action.item]);
      if (!merged) return state;
      return {
        ...state,
        items: merged.items,
        keys: merged.keys,
        totalCount: Math.max(state.totalCount, merged.items.length),
      };
    }

    case "status":
      return { ...state, status: action.status };

    case "market":
      return { ...state, market: action.market };

    case "config":
      return {
        ...state,
        users: action.payload.users ?? state.users,
        groups: action.payload.groups ?? state.groups,
        config: action.payload.config ?? state.config,
      };

    case "desktop":
      return { ...state, desktop: action.desktop };

    case "cleared":
      return {
        ...state,
        items: [],
        keys: new Set<string>(),
        hasMore: true,
        focusKey: null,
      };

    case "connected":
      return { ...state, connected: action.value };

    case "set_focus":
      return state.focusKey === action.key ? state : { ...state, focusKey: action.key };

    case "set_unread":
      return state.unreadCount === action.count ? state : { ...state, unreadCount: Math.max(0, action.count) };

    case "inc_unread":
      return action.delta <= 0
        ? state
        : { ...state, unreadCount: state.unreadCount + action.delta };

    default:
      return state;
  }
}
