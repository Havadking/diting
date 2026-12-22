// HTTP/SSE 传输层（M2 局域网副屏预留 + 无 Tauri 环境下的纯浏览器安全降级壳）

import type {
  AppConfig,
  AppInfoResp,
  ConfigEventPayload,
  ControlMonitorParams,
  ControlMonitorResp,
  DesktopSettings,
  DesktopSettingsPatch,
  GetSnapshotParams,
  LoadOlderParams,
  LoadOlderResp,
  ManageConfigParams,
  ManageConfigResp,
  MarketPayload,
  MessageEntry,
  ProbeUserParams,
  ProbeUserResp,
  SearchMessagesParams,
  SearchMessagesResp,
  SnapshotPayload,
  StatusPayload,
} from "../types/domain";
import type { DitingEventHandlers, DitingTransport, UnlistenFn } from "./transport";

export const DEFAULT_APP_CONFIG: AppConfig = {
  poll_interval_seconds: 60,
  append_check_interval_seconds: 300,
  ths_poll_interval_seconds: 180,
  monitor_posts: true,
  monitor_replies: true,
  tts_rate: 1.0,
  tts_volume: 80,
  proxy: null,
  append_window_hours: 24,
};

export const DEFAULT_DESKTOP_SETTINGS: DesktopSettings = {
  always_on_top: false,
  close_to_tray: true,
  start_minimized: false,
  autostart: false,
  notify_enabled: true,
  sound_enabled: true,
  default_sound: "ding",
  sound_volume: 80,
  priority_sounds: {
    high: "alert",
    normal: "ding",
    low: "drop",
  },
  lan_enabled: false,
  lan_port: 17777,
  window_state: null,
};

async function fetchJson<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, { cache: "no-store", ...init });
  const data = (await res.json().catch(() => ({}))) as Record<string, unknown>;
  if (!res.ok || data.ok === false) {
    throw new Error(typeof data.error === "string" ? data.error : `HTTP ${res.status}`);
  }
  return data as unknown as T;
}

export function createHttpTransport(): DitingTransport {
  let localDesktop: DesktopSettings = { ...DEFAULT_DESKTOP_SETTINGS };

  return {
    kind: "http",

    async getSnapshot(params?: GetSnapshotParams): Promise<SnapshotPayload> {
      const limit = params?.limit ?? 300;
      try {
        const d = await fetchJson<Partial<SnapshotPayload>>(`/api/snapshot?limit=${limit}`);
        return {
          items: d.items ?? [],
          has_more: !!d.has_more,
          total_count: d.total_count ?? (d.items?.length ?? 0),
          status: d.status ?? {
            text: "未连接后端",
            running: false,
            last_check: "",
            last_success_at: null,
            mode: "live",
          },
          users: d.users ?? [],
          groups: d.groups ?? [],
          config: { ...DEFAULT_APP_CONFIG, ...(d.config ?? {}) },
          desktop: { ...localDesktop, ...(d.desktop ?? {}) },
          market: d.market ?? null,
        };
      } catch {
        // 无后端时的浏览器预览降级空快照，防止 vite dev 白屏崩溃
        return {
          items: [],
          has_more: false,
          total_count: 0,
          status: {
            text: "离线预览",
            running: false,
            last_check: "",
            last_success_at: null,
            mode: "mock",
          },
          users: [],
          groups: [],
          config: { ...DEFAULT_APP_CONFIG },
          desktop: { ...localDesktop },
          market: null,
        };
      }
    },

    async loadOlder(params: LoadOlderParams): Promise<LoadOlderResp> {
      const q = new URLSearchParams({
        before: params.before,
        limit: String(params.limit ?? 200),
      });
      if (params.before_key) q.set("before_key", params.before_key);
      return fetchJson<LoadOlderResp>(`/api/items?${q.toString()}`);
    },

    async searchMessages(params: SearchMessagesParams): Promise<SearchMessagesResp> {
      const q = new URLSearchParams({
        q: params.query,
        limit: String(params.limit ?? 200),
      });
      if (params.user) q.set("user", params.user);
      if (params.date_from) q.set("from", params.date_from);
      if (params.date_to) q.set("to", params.date_to);
      const d = await fetchJson<{ items?: MessageEntry[]; count?: number; engine?: "fts5" | "like" }>(
        `/api/search?${q.toString()}`,
      );
      const items = d.items ?? [];
      return {
        items,
        count: d.count ?? items.length,
        engine: d.engine ?? "like",
      };
    },

    async getItemByKey(key: string): Promise<MessageEntry | null> {
      try {
        return await fetchJson<MessageEntry | null>(`/api/items/${encodeURIComponent(key)}`);
      } catch {
        return null;
      }
    },

    async controlMonitor(params: ControlMonitorParams): Promise<ControlMonitorResp> {
      return fetchJson<ControlMonitorResp>("/api/control", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(params),
      });
    },

    async probeUser(params: ProbeUserParams): Promise<ProbeUserResp> {
      const q = new URLSearchParams({ uid: params.uid, source: params.source });
      const d = await fetchJson<{ user?: ProbeUserResp; uid?: string; name?: string }>(
        `/api/probe_user?${q.toString()}`,
      );
      if (d.user) return d.user;
      return { uid: d.uid ?? params.uid, name: d.name ?? "" };
    },

    async manageConfig(params: ManageConfigParams): Promise<ManageConfigResp> {
      return fetchJson<ManageConfigResp>("/api/users/manage", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(params),
      });
    },

    async getDesktopSettings(): Promise<DesktopSettings> {
      return { ...localDesktop };
    },

    async updateDesktopSettings(patch: DesktopSettingsPatch): Promise<DesktopSettings> {
      localDesktop = {
        ...localDesktop,
        ...patch,
        priority_sounds: {
          ...localDesktop.priority_sounds,
          ...(patch.priority_sounds ?? {}),
        },
      };
      return { ...localDesktop };
    },

    async setAlwaysOnTop(enabled: boolean): Promise<boolean> {
      localDesktop = { ...localDesktop, always_on_top: enabled };
      return enabled;
    },

    async setUnreadBadge(_count: number): Promise<void> {
      // 浏览器降级模式无需调用系统托盘角标
    },

    async openExternalUrl(url: string): Promise<void> {
      try {
        const parsed = new URL(url);
        if (parsed.protocol === "http:" || parsed.protocol === "https:") {
          window.open(url, "_blank", "noopener,noreferrer");
        }
      } catch {
        // 忽略非法 URL
      }
    },

    async getAppInfo(): Promise<AppInfoResp> {
      try {
        return await fetchJson<AppInfoResp>("/api/info");
      } catch {
        return {
          version: "0.1.0",
          data_dir: "",
          mock: true,
          lan_urls: [],
        };
      }
    },

    async subscribe(handlers: DitingEventHandlers): Promise<UnlistenFn> {
      if (typeof EventSource === "undefined") {
        handlers.onConnectionChange?.(false);
        return () => {};
      }
      let es: EventSource | null = null;
      let alive = true;
      try {
        es = new EventSource("/api/events");
        es.onopen = () => {
          if (alive) handlers.onConnectionChange?.(true);
        };
        es.onerror = () => {
          if (alive) handlers.onConnectionChange?.(false);
        };
        const bind = <T>(name: string, fn?: (payload: T) => void) => {
          if (!fn || !es) return;
          es.addEventListener(name, (ev) => {
            if (!alive) return;
            try {
              fn(JSON.parse((ev as MessageEvent).data) as T);
            } catch {
              // 忽略格式异常的事件载荷
            }
          });
        };
        bind<MessageEntry[]>("history", handlers.onHistory);
        bind<MessageEntry[]>("new", handlers.onNew);
        bind<StatusPayload>("status", handlers.onStatus);
        bind<MarketPayload>("market", handlers.onMarket);
        bind<ConfigEventPayload>("config", handlers.onConfig);
        bind<Record<string, unknown>>("cleared", () => handlers.onCleared?.());
      } catch {
        handlers.onConnectionChange?.(false);
      }

      return () => {
        alive = false;
        es?.close();
      };
    },

    imageUrl(remoteUrl: string): string {
      if (!remoteUrl) return "";
      return `/img?u=${encodeURIComponent(remoteUrl)}`;
    },
  };
}
