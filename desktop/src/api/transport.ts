// 统一前后端传输层抽象（桌面 Tauri IPC 与 M2 局域网 HTTP/SSE 双运行时共用）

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
import { createHttpTransport } from "./httpTransport";
import { createTauriTransport } from "./tauriTransport";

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
  onMySync?: (state: MySyncState) => void;
  onConnectionChange?: (connected: boolean) => void;
  onReconnect?: () => void;
}

export interface DitingTransport {
  readonly kind: "tauri" | "http";
  /** 是否运行在 Tauri 桌面端（用于控制置顶/托盘/自启/局域网开关等桌面专属项显隐） */
  readonly isDesktop: boolean;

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

  // §6.1 M2 Commands（AI 日报 + 我的评论 + 局域网服务）
  getAiSettings(): Promise<AiSettingsResp>;
  saveAiSettings(req: SaveAiSettingsReq): Promise<AiSettingsResp>;
  testAiConnection(profile: AiProfileInput): Promise<TestAiResp>;
  getAiSummary(name: string, date: string): Promise<GetSummaryResp>;
  generateAiSummary(name: string, date: string, force?: boolean): Promise<GenerateSummaryResp>;
  queryMyReplies(params?: MyRepliesQueryReq): Promise<MyRepliesResp>;
  syncMyReplies(req?: MySyncReq): Promise<MySyncResp>;
  toggleLanServer(enabled: boolean, port?: number): Promise<LanServerStatus>;

  // §6.2 M1 + M2 事件订阅（返回统一取消订阅函数）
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

/** 获取全局传输层单例：桌面端走 Tauri IPC，浏览器/局域网副屏走 HTTP/SSE */
export function getTransport(): DitingTransport {
  if (!cachedTransport) {
    cachedTransport = isTauriRuntime() ? createTauriTransport() : createHttpTransport();
  }
  return cachedTransport;
}
