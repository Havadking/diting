// 谛听桌面端领域类型契约（与 src-tauri/src/models.rs 及 docs/desktop-design.md §5.2、§6 保持 1:1 对齐）

export type MessageKind = "发帖" | "评论" | "转发" | "追加" | "推文" | "转推";
export type WatchPriority = "high" | "normal" | "low";
export type UserSource = "guba" | "ths";
export type MarketPhase = "pre" | "open" | "lunch" | "closed" | "holiday";
export type SoundId = "ding" | "double" | "chime" | "bell" | "coin" | "drop" | "alert";
export type ThemeMode = "system" | "light" | "dark";

export interface MessageEntry {
  key: string;
  name: string;
  kind: MessageKind | string;
  icon: string;
  time: string;
  bar: string;
  content: string;
  link: string;
  quote_user: string;
  quote_text: string;
  images: string[];
  quote_images: string[];
}

export interface UserConfig {
  uid: string;
  name: string;
  source: UserSource;
  color: string | null;
  own_color: string | null;
  group: string | null;
  mute: boolean;
  hidden: boolean;
  sound: string | null;
  tts: boolean;
  check_appends: boolean | null;
  priority: WatchPriority;
}

export interface GroupConfig {
  name: string;
  color: string | null;
}

export interface AppConfig {
  poll_interval_seconds: number;
  append_check_interval_seconds: number;
  ths_poll_interval_seconds: number;
  monitor_posts: boolean;
  monitor_replies: boolean;
  tts_rate: number;
  tts_volume: number;
  proxy: string | null;
  append_window_hours: number;
}

export interface PrioritySounds {
  high: SoundId | string;
  normal: SoundId | string;
  low: SoundId | string;
}

export interface SavedWindowState {
  x: number;
  y: number;
  width: number;
  height: number;
  maximized: boolean;
  monitor_name: string | null;
}

export interface DesktopSettings {
  always_on_top: boolean;
  close_to_tray: boolean;
  start_minimized: boolean;
  autostart: boolean;
  notify_enabled: boolean;
  sound_enabled: boolean;
  default_sound: SoundId | string;
  sound_volume: number;
  priority_sounds: PrioritySounds;
  lan_enabled: boolean;
  lan_port: number;
  window_state: SavedWindowState | null;
}

export interface MarketIndex {
  code: string;
  nm: string;
  px: number;
  chg: number;
}

export interface MarketVol {
  ratio: number;
  diff: number;
  tag: "more" | "less" | "flat";
  vs: string;
}

export interface MarketKospi {
  px: number;
  chg: number;
  open: boolean;
  line?: number[];
  prev?: number;
  slots?: number;
}

export interface MarketPayload {
  phase: MarketPhase;
  at: string;
  trade_date: string;
  idx: MarketIndex[];
  amt: number;
  vol: MarketVol | null;
  kospi: MarketKospi | null;
  err: string | null;
}

export interface HealthSummary {
  state: "ok" | "degraded" | "down";
  failing_count: number;
  total_count: number;
}

export interface StatusPayload {
  text: string;
  running: boolean;
  last_check: string;
  last_success_at: string | null;
  mode: "live" | "mock";
  health?: HealthSummary | null;
}

export interface SnapshotPayload {
  items: MessageEntry[];
  has_more: boolean;
  total_count: number;
  status: StatusPayload;
  users: UserConfig[];
  groups: GroupConfig[];
  config: AppConfig;
  desktop: DesktopSettings;
  market: MarketPayload | null;
}

export interface FocusItemPayload {
  key: string;
  name: string;
  time: string;
}

// ---------- §6.1 Commands 请求与响应类型 ----------

export interface GetSnapshotParams {
  limit?: number;
}

export interface LoadOlderParams {
  before: string;
  before_key?: string;
  limit?: number;
}

export interface LoadOlderResp {
  items: MessageEntry[];
  has_more: boolean;
}

export interface SearchMessagesParams {
  query: string;
  limit?: number;
  user?: string;
  date_from?: string;
  date_to?: string;
}

export interface SearchMessagesResp {
  items: MessageEntry[];
  count: number;
  engine: "fts5" | "like";
}

export type ControlAction =
  | "start"
  | "stop"
  | "clear"
  | "test_toast"
  | "test_tts"
  | "stop_tts"
  | "quit";

export interface ControlMonitorParams {
  action: ControlAction;
  text?: string;
  rate?: number;
  volume?: number;
}

export interface ControlMonitorResp {
  ok: boolean;
}

export interface ProbeUserParams {
  uid: string;
  source: UserSource;
}

export interface ProbeUserResp {
  uid: string;
  name: string;
}

export interface ManageConfigUserAdd {
  uid: string;
  name?: string;
  source: UserSource;
  group?: string | null;
  priority?: WatchPriority;
}

export interface ManageConfigUserUpdate {
  uid: string;
  source: UserSource;
  name: string;
  color: string | null;
  group: string | null;
  mute: boolean;
  hidden: boolean;
  sound: string | null;
  tts: boolean;
  check_appends?: boolean | null;
  priority: WatchPriority;
}

export interface ManageConfigParams {
  action: "add" | "delete" | "update_all";
  user?: ManageConfigUserAdd;
  uid?: string;
  source?: UserSource;
  users?: ManageConfigUserUpdate[];
  groups?: GroupConfig[];
  config?: Partial<AppConfig>;
}

export interface ManageConfigResp {
  users: UserConfig[];
  groups: GroupConfig[];
  config: AppConfig;
}

export interface DesktopSettingsPatch {
  always_on_top?: boolean;
  close_to_tray?: boolean;
  start_minimized?: boolean;
  autostart?: boolean;
  notify_enabled?: boolean;
  sound_enabled?: boolean;
  default_sound?: SoundId | string;
  sound_volume?: number;
  priority_sounds?: PrioritySounds;
  lan_enabled?: boolean;
  lan_port?: number;
}

export interface AppInfoResp {
  version: string;
  data_dir: string;
  mock: boolean;
  lan_urls: string[];
}

export interface ConfigEventPayload {
  users: UserConfig[];
  groups: GroupConfig[];
  config: AppConfig;
}

export interface FilterState {
  user: string | null;
  group: string | null;
  kindOff: Set<string>;
}
