// M2 局域网副屏 HTTP/SSE 传输实现（同源 REST + EventSource 断线补漏 + 无后端降级）

import type {
  AiProfileInput,
  AiSettingsResp,
  AppConfig,
  AppInfoResp,
  ConfigEventPayload,
  ControlMonitorParams,
  ControlMonitorResp,
  DesktopSettings,
  DesktopSettingsPatch,
  GenerateSummaryResp,
  GetSnapshotParams,
  GetSummaryResp,
  LanServerStatus,
  LoadOlderParams,
  LoadOlderResp,
  ManageConfigParams,
  ManageConfigResp,
  MarketPayload,
  MessageEntry,
  MyRepliesQueryReq,
  MyRepliesResp,
  MySyncReq,
  MySyncResp,
  MySyncState,
  ProbeUserParams,
  ProbeUserResp,
  SaveAiSettingsReq,
  SearchMessagesParams,
  SearchMessagesResp,
  SnapshotPayload,
  StatusPayload,
  TestAiResp,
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
  ui_zoom: 100,
  window_state: null,
  tts_provider: "system",
  doubao_api_key: "",
  doubao_default_voice: "multi_female_tuanzi_v3_uranus_bigtts",
  doubao_custom_voices: [],
};

async function requestJson<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, { cache: "no-store", ...init });
  const data = (await res.json().catch(() => ({}))) as Record<string, unknown>;
  if (!res.ok || data.ok === false) {
    throw new Error(typeof data.error === "string" && data.error ? data.error : `HTTP ${res.status}`);
  }
  return data as unknown as T;
}

function postJson<T>(url: string, body: unknown): Promise<T> {
  return requestJson<T>(url, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body ?? {}),
  });
}

export function createHttpTransport(): DitingTransport {
  let localDesktop: DesktopSettings = { ...DEFAULT_DESKTOP_SETTINGS };

  return {
    kind: "http",
    isDesktop: false,

    async getSnapshot(params?: GetSnapshotParams): Promise<SnapshotPayload> {
      const limit = params?.limit ?? 300;
      try {
        const d = await requestJson<Partial<SnapshotPayload>>(`/api/snapshot?limit=${limit}`);
        if (d.desktop) {
          localDesktop = {
            ...localDesktop,
            ...d.desktop,
            priority_sounds: {
              ...localDesktop.priority_sounds,
              ...(d.desktop.priority_sounds ?? {}),
            },
          };
        }
        return {
          items: d.items ?? [],
          has_more: Boolean(d.has_more),
          total_count: d.total_count ?? d.items?.length ?? 0,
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
          desktop: { ...localDesktop },
          market: d.market ?? null,
        };
      } catch {
        // 无后端时的纯浏览器安全降级快照（避免 vite dev 白屏）
        return {
          items: [],
          has_more: false,
          total_count: 0,
          status: {
            text: "未连接",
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
      const d = await requestJson<{ items?: MessageEntry[]; has_more?: boolean }>(
        `/api/items?${q.toString()}`,
      );
      return {
        items: d.items ?? [],
        has_more: Boolean(d.has_more),
      };
    },

    async searchMessages(params: SearchMessagesParams): Promise<SearchMessagesResp> {
      const q = new URLSearchParams({
        q: params.query,
        limit: String(params.limit ?? 200),
      });
      if (params.user) q.set("user", params.user);
      if (params.date_from) q.set("from", params.date_from);
      if (params.date_to) q.set("to", params.date_to);
      const d = await requestJson<{
        items?: MessageEntry[];
        count?: number;
        engine?: "fts5" | "like";
      }>(`/api/search?${q.toString()}`);
      const items = d.items ?? [];
      return {
        items,
        count: d.count ?? items.length,
        engine: d.engine ?? "like",
      };
    },

    async getItemByKey(key: string): Promise<MessageEntry | null> {
      try {
        const d = await requestJson<{ item?: MessageEntry | null } & Partial<MessageEntry>>(
          `/api/items/${encodeURIComponent(key)}`,
        );
        if ("item" in d) return d.item ?? null;
        return d.key ? (d as MessageEntry) : null;
      } catch {
        return null;
      }
    },

    controlMonitor(params: ControlMonitorParams): Promise<ControlMonitorResp> {
      return postJson<ControlMonitorResp>("/api/control", params);
    },

    async probeUser(params: ProbeUserParams): Promise<ProbeUserResp> {
      const q = new URLSearchParams({ uid: params.uid, source: params.source });
      const d = await requestJson<{ user?: ProbeUserResp; uid?: string; name?: string }>(
        `/api/probe_user?${q.toString()}`,
      );
      if (d.user) return d.user;
      return { uid: d.uid ?? params.uid, name: d.name ?? "" };
    },

    async manageConfig(params: ManageConfigParams): Promise<ManageConfigResp> {
      const d = await postJson<Partial<ManageConfigResp>>("/api/users/manage", params);
      if (d.users && d.groups && d.config) {
        return { users: d.users, groups: d.groups, config: d.config };
      }
      // 兼容仅返回 { ok: true } 的后端，回拉一次快照对齐配置
      const snap = await this.getSnapshot({ limit: 1 });
      return { users: snap.users, groups: snap.groups, config: snap.config };
    },

    async getDesktopSettings(): Promise<DesktopSettings> {
      try {
        const d = await requestJson<Partial<DesktopSettings>>("/api/desktop/settings");
        localDesktop = {
          ...localDesktop,
          ...d,
          priority_sounds: {
            ...localDesktop.priority_sounds,
            ...(d.priority_sounds ?? {}),
          },
        };
      } catch {
        // 忽略只读获取失败
      }
      return { ...localDesktop };
    },

    async updateDesktopSettings(patch: DesktopSettingsPatch): Promise<DesktopSettings> {
      // 浏览器端仅保留本地声音/音量偏好，桌面原生设置只在 Tauri 端落盘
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
      // 浏览器端无系统托盘角标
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
        return await requestJson<AppInfoResp>("/api/info");
      } catch {
        return {
          version: "0.1.0",
          data_dir: "",
          mock: false,
          lan_urls: [],
        };
      }
    },

    // ---------- M2 REST 接口 ----------

    getAiSettings(): Promise<AiSettingsResp> {
      return requestJson<AiSettingsResp>("/api/ai/settings");
    },

    saveAiSettings(req: SaveAiSettingsReq): Promise<AiSettingsResp> {
      return postJson<AiSettingsResp>("/api/ai/settings", req);
    },

    testAiConnection(profile: AiProfileInput): Promise<TestAiResp> {
      return postJson<TestAiResp>("/api/ai/test", { profile });
    },

    getAiSummary(name: string, date: string): Promise<GetSummaryResp> {
      const q = new URLSearchParams({ name, date });
      return requestJson<GetSummaryResp>(`/api/ai/summary?${q.toString()}`);
    },

    generateAiSummary(
      name: string,
      date: string,
      force = false,
    ): Promise<GenerateSummaryResp> {
      return postJson<GenerateSummaryResp>("/api/ai/summary", { name, date, force });
    },

    queryMyReplies(params?: MyRepliesQueryReq): Promise<MyRepliesResp> {
      const q = new URLSearchParams();
      if (params?.q) q.set("q", params.q);
      if (params?.to) q.set("to", params.to);
      if (params?.before) q.set("before", params.before);
      if (params?.before_key) q.set("before_key", params.before_key);
      if (params?.limit) q.set("limit", String(params.limit));
      const qs = q.toString();
      return requestJson<MyRepliesResp>(`/api/my/replies${qs ? `?${qs}` : ""}`);
    },

    syncMyReplies(req?: MySyncReq): Promise<MySyncResp> {
      return postJson<MySyncResp>("/api/my/sync", req ?? {});
    },

    async toggleLanServer(enabled: boolean, port?: number): Promise<LanServerStatus> {
      return {
        running: enabled,
        port: port ?? localDesktop.lan_port,
        urls: [],
      };
    },

    async subscribe(handlers: DitingEventHandlers): Promise<UnlistenFn> {
      if (typeof EventSource === "undefined") {
        handlers.onConnectionChange?.(false);
        return () => {};
      }

      let es: EventSource | null = null;
      let alive = true;
      let everOpened = false;

      try {
        es = new EventSource("/api/events");
        es.onopen = () => {
          if (!alive) return;
          handlers.onConnectionChange?.(true);
          if (everOpened) {
            // SSE 断线重连后通知上层重新拉取快照合并补漏
            handlers.onReconnect?.();
          }
          everOpened = true;
        };
        es.onerror = () => {
          if (alive) handlers.onConnectionChange?.(false);
        };

        const bind = <T>(eventName: string, fn?: (payload: T) => void) => {
          if (!fn || !es) return;
          es.addEventListener(eventName, (ev) => {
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
        bind<MySyncState>("my_sync", handlers.onMySync);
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
