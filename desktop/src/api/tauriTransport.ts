// Tauri 2 桌面端传输实现（invoke + listen + diting-img:// 自定义协议）

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn as TauriUnlisten } from "@tauri-apps/api/event";
import type {
  AiProfileInput,
  AiSettingsResp,
  AppInfoResp,
  ConfigEventPayload,
  ControlMonitorParams,
  ControlMonitorResp,
  DesktopSettings,
  DesktopSettingsPatch,
  FocusItemPayload,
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

function isWindowsPlatform(): boolean {
  if (typeof navigator === "undefined") return true;
  const ua = (navigator.userAgent || "").toLowerCase();
  const pf = (navigator.platform || "").toLowerCase();
  return ua.includes("windows") || pf.includes("win");
}

function isAllowedExternalUrl(url: string): boolean {
  try {
    const parsed = new URL(url);
    return parsed.protocol === "http:" || parsed.protocol === "https:";
  } catch {
    return false;
  }
}

export function createTauriTransport(): DitingTransport {
  const isWin = isWindowsPlatform();

  return {
    kind: "tauri",
    isDesktop: true,

    getSnapshot(params?: GetSnapshotParams): Promise<SnapshotPayload> {
      return invoke<SnapshotPayload>("get_snapshot", {
        limit: params?.limit,
      });
    },

    loadOlder(params: LoadOlderParams): Promise<LoadOlderResp> {
      return invoke<LoadOlderResp>("load_older", {
        before: params.before,
        before_key: params.before_key,
        beforeKey: params.before_key,
        limit: params.limit,
      });
    },

    searchMessages(params: SearchMessagesParams): Promise<SearchMessagesResp> {
      return invoke<SearchMessagesResp>("search_messages", {
        query: params.query,
        limit: params.limit,
        user: params.user,
        date_from: params.date_from,
        dateFrom: params.date_from,
        date_to: params.date_to,
        dateTo: params.date_to,
      });
    },

    getItemByKey(key: string): Promise<MessageEntry | null> {
      return invoke<MessageEntry | null>("get_item_by_key", { key });
    },

    controlMonitor(params: ControlMonitorParams): Promise<ControlMonitorResp> {
      return invoke<ControlMonitorResp>("control_monitor", {
        action: params.action,
        text: params.text,
        rate: params.rate,
        volume: params.volume,
        voice: params.voice,
        provider: params.provider,
        api_key: params.api_key,
      });
    },

    probeUser(params: ProbeUserParams): Promise<ProbeUserResp> {
      return invoke<ProbeUserResp>("probe_user", {
        uid: params.uid,
        source: params.source,
      });
    },

    manageConfig(params: ManageConfigParams): Promise<ManageConfigResp> {
      return invoke<ManageConfigResp>("manage_config", {
        action: params.action,
        user: params.user,
        uid: params.uid,
        source: params.source,
        users: params.users,
        groups: params.groups,
        config: params.config,
      });
    },

    getDesktopSettings(): Promise<DesktopSettings> {
      return invoke<DesktopSettings>("get_desktop_settings");
    },

    updateDesktopSettings(patch: DesktopSettingsPatch): Promise<DesktopSettings> {
      return invoke<DesktopSettings>("update_desktop_settings", { patch });
    },

    setAlwaysOnTop(enabled: boolean): Promise<boolean> {
      return invoke<boolean>("set_always_on_top", { enabled });
    },

    setUnreadBadge(count: number): Promise<void> {
      return invoke<void>("set_unread_badge", { count });
    },

    async openExternalUrl(url: string): Promise<void> {
      if (!isAllowedExternalUrl(url)) return;
      await invoke<void>("open_external_url", { url });
    },

    getAppInfo(): Promise<AppInfoResp> {
      return invoke<AppInfoResp>("get_app_info");
    },

    // ---------- M2 Commands ----------

    getAiSettings(): Promise<AiSettingsResp> {
      return invoke<AiSettingsResp>("get_ai_settings");
    },

    saveAiSettings(req: SaveAiSettingsReq): Promise<AiSettingsResp> {
      return invoke<AiSettingsResp>("save_ai_settings", {
        active: req.active,
        prompt: req.prompt,
        profiles: req.profiles,
      });
    },

    testAiConnection(profile: AiProfileInput): Promise<TestAiResp> {
      return invoke<TestAiResp>("test_ai_connection", { profile });
    },

    getAiSummary(name: string, date: string): Promise<GetSummaryResp> {
      return invoke<GetSummaryResp>("get_ai_summary", { name, date });
    },

    generateAiSummary(
      name: string,
      date: string,
      force = false,
    ): Promise<GenerateSummaryResp> {
      return invoke<GenerateSummaryResp>("generate_ai_summary", { name, date, force });
    },

    queryMyReplies(params?: MyRepliesQueryReq): Promise<MyRepliesResp> {
      return invoke<MyRepliesResp>("query_my_replies", {
        q: params?.q,
        to: params?.to,
        before: params?.before,
        before_key: params?.before_key,
        beforeKey: params?.before_key,
        limit: params?.limit,
      });
    },

    syncMyReplies(req?: MySyncReq): Promise<MySyncResp> {
      return invoke<MySyncResp>("sync_my_replies", {
        uid: req?.uid,
        full: req?.full,
        cancel: req?.cancel,
      });
    },

    toggleLanServer(enabled: boolean, port?: number): Promise<LanServerStatus> {
      return invoke<LanServerStatus>("toggle_lan_server", { enabled, port });
    },

    async subscribe(handlers: DitingEventHandlers): Promise<UnlistenFn> {
      const unlisteners: TauriUnlisten[] = [];
      let disposed = false;

      const add = async <T>(eventName: string, fn?: (payload: T) => void) => {
        if (!fn) return;
        const u = await listen<T>(eventName, (ev) => {
          if (!disposed) fn(ev.payload);
        });
        if (disposed) {
          u();
        } else {
          unlisteners.push(u);
        }
      };

      await Promise.all([
        add<MessageEntry[]>("diting:history", handlers.onHistory),
        add<MessageEntry[]>("diting:new", handlers.onNew),
        add<StatusPayload>("diting:status", handlers.onStatus),
        add<MarketPayload>("diting:market", handlers.onMarket),
        add<ConfigEventPayload>("diting:config", handlers.onConfig),
        add<Record<string, unknown>>("diting:cleared", () => handlers.onCleared?.()),
        add<FocusItemPayload>("diting:focus_item", handlers.onFocusItem),
        add<DesktopSettings>("diting:desktop_changed", handlers.onDesktopChanged),
        add<MySyncState>("diting:my_sync", handlers.onMySync),
      ]);

      handlers.onConnectionChange?.(true);

      return () => {
        disposed = true;
        for (const u of unlisteners) {
          try {
            u();
          } catch {
            // 忽略卸载清理异常
          }
        }
      };
    },

    imageUrl(remoteUrl: string): string {
      if (!remoteUrl) return "";
      const q = encodeURIComponent(remoteUrl);
      return isWin
        ? `http://diting-img.localhost/img?u=${q}`
        : `diting-img://localhost/img?u=${q}`;
    },
  };
}
