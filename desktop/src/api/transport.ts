// 统一前后端传输层抽象（桌面 Tauri IPC 与 M2 局域网 HTTP/SSE 双运行时共用）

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
import { createTauriTransport } from "./tauriTransport";
import { createHttpTransport } from "./httpTransport";

export type UnlistenFn = () => void;

export interface DitingEventHandlers {
  onHistory?: (items: MessageEntry[]) => void;
  onNew?: (items: MessageEntry[]) => void;
  onStatus?: (status: StatusPayload) => void;
  onMarket?: (market: MarketPayload) => void;
  onConfig?: (payload: ConfigEventPayload) => void;
  onCleared?: () => void;
  onFocusItem?: (payload: FocusItemPayload) => void;
  onDesktopChanged?: (desktop: DesktopSettings) => void;
  onConnectionChange?: (connected: boolean) => void;
}

export interface DitingTransport {
  readonly kind: "tauri" | "http";

  // §6.1 M1 Commands
  getSnapshot(params?: GetSnapshotParams): Promise<SnapshotPayload>;
  loadOlder(params: LoadOlderParams): Promise<LoadOlderResp>;
  searchMessages(params: SearchMessagesParams): Promise<SearchMessagesResp>;
  getItemByKey(key: string): Promise<MessageEntry | null>;
  controlMonitor(params: ControlMonitorParams): Promise<ControlMonitorResp>;
  probeUser(params: ProbeUserParams): Promise<ProbeUserResp>;
  manageConfig(params: ManageConfigParams): Promise<ManageConfigResp>;
  getDesktopSettings(): Promise<DesktopSettings>;
  updateDesktopSettings(patch: DesktopSettingsPatch): Promise<DesktopSettings>;
  setAlwaysOnTop(enabled: boolean): Promise<boolean>;
  setUnreadBadge(count: number): Promise<void>;
  openExternalUrl(url: string): Promise<void>;
  getAppInfo(): Promise<AppInfoResp>;

  // §6.2 M1 事件订阅（返回统一取消订阅函数）
  subscribe(handlers: DitingEventHandlers): Promise<UnlistenFn>;

  // 图片本地代理地址
  imageUrl(remoteUrl: string): string;
}

/** 检测当前是否运行在 Tauri 2 桌面容器内 */
export function isTauriRuntime(): boolean {
  if (typeof window === "undefined") return false;
  const w = window as unknown as Record<string, unknown>;
  return "__TAURI_INTERNALS__" in w || "__TAURI__" in w;
}

let cachedTransport: DitingTransport | null = null;

/** 获取全局传输层单例：桌面端自动走 Tauri IPC，普通浏览器降级到 HTTP/Stub */
export function getTransport(): DitingTransport {
  if (!cachedTransport) {
    cachedTransport = isTauriRuntime() ? createTauriTransport() : createHttpTransport();
  }
  return cachedTransport;
}
