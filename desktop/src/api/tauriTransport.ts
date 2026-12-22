// Tauri 2 桌面端传输实现（invoke + listen + diting-img:// 自定义协议）

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn as TauriUnlisten } from "@tauri-apps/api/event";
import type {
  AppInfoResp,
  ConfigEventPayload,
  ControlMonitorParams,
  ControlMonitorResp,
  DesktopSettings,
  DesktopSettingsPatch,
  FocusItemPayload,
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
      ]);

      handlers.onConnectionChange?.(true);

      return () => {
        disposed = true;
        for (const u of unlisteners) {
          try {
            u();
          } catch {
            // 忽略卸载时的清理异常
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
