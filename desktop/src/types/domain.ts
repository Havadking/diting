// 谛听桌面端领域类型契约（与 src-tauri/src/models.rs 及 docs/desktop-design.md §5.2、§6 保持 1:1 对齐）

export type MessageKind = "发帖" | "评论" | "转发" | "追加" | "推文" | "转推";
export type WatchPriority = "high" | "normal" | "low";
export type UserSource = "guba" | "ths";
export type MarketPhase = "pre" | "open" | "lunch" | "closed" | "holiday";
export type SoundId = "ding" | "double" | "chime" | "bell" | "coin" | "drop" | "alert";
export type ThemeMode = "system" | "light" | "dark";
export type TtsProvider = "system" | "doubao";

export interface TtsVoiceOption {
  id: string;
  label: string;
}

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
  tts_voice: string | null;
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
  ui_zoom: number;
  window_state: SavedWindowState | null;
  tts_provider: TtsProvider;
  doubao_api_key: string;
  doubao_default_voice: string;
  doubao_custom_voices: TtsVoiceOption[];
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
  voice?: string;
  provider?: TtsProvider;
  api_key?: string;
}

export interface ControlMonitorResp {
  ok: boolean;
  error?: string;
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
  tts_voice: string | null;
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
  ui_zoom?: number;
  tts_provider?: TtsProvider;
  doubao_api_key?: string;
  doubao_default_voice?: string;
  doubao_custom_voices?: TtsVoiceOption[];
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

// ---------- M2 视图、AI 日报、我的评论与局域网服务类型 ----------

export type AppView = "feed" | "summary" | "mine";

export type AiThinkingMode = "" | "off" | "low" | "high" | "max";

export interface AiProfileView {
  id: string;
  name: string;
  base_url: string;
  model: string;
  thinking: string;
  key_hint: string;
  has_key: boolean;
}

export interface AiProfileInput {
  id: string;
  name: string;
  base_url: string;
  model: string;
  thinking?: string;
  api_key?: string;
}

export interface AiSettingsResp {
  active: string;
  profiles: AiProfileView[];
  prompt: string;
  default_prompt: string;
}

export interface SaveAiSettingsReq {
  active: string;
  prompt: string;
  profiles: AiProfileInput[];
}

export interface TestAiResp {
  reply: string;
}

export interface SummaryRecord {
  name: string;
  date: string;
  model: string;
  created_at: string;
  item_count: number;
  text: string;
}

export interface GetSummaryResp {
  summary: SummaryRecord | null;
  current_count: number;
  done: string[];
}

export interface GenerateSummaryResp {
  summary: SummaryRecord;
  cached: boolean;
}

export interface MyReplyEntry {
  key: string;
  uid?: string;
  time: string;
  content: string;
  bar: string;
  code?: string;
  post_id?: string;
  post_title: string;
  post_user: string;
  post_user_id?: string;
  to_user: string;
  to_user_id?: string;
  to_text: string;
  link: string;
}

export interface MyReplyTarget {
  user?: string;
  name?: string;
  count: number;
  uid?: string;
}

export type MyReplyRange =
  | { earliest?: string | null; latest?: string | null }
  | [string, string];

export interface MySyncMeta {
  uid?: string;
  nickname?: string | null;
  complete: boolean | number;
  next_page?: number;
  last_sync?: string | null;
  last_error?: string | null;
}

export interface MySyncState {
  running: boolean;
  uid?: string;
  page: number;
  added: number;
  text: string;
  error?: string | null;
  done_at?: string | null;
}

export interface MyRepliesQueryReq {
  q?: string;
  to?: string;
  before?: string;
  before_key?: string;
  limit?: number;
}

export interface MyRepliesResp {
  uid: string;
  sync: MySyncState | null;
  items: MyReplyEntry[];
  has_more: boolean;
  total?: number;
  matched?: number;
  targets?: MyReplyTarget[];
  range?: MyReplyRange | null;
  meta?: MySyncMeta | null;
}

export interface MySyncReq {
  uid?: string;
  full?: boolean;
  cancel?: boolean;
}

export interface MySyncResp {
  uid: string;
  sync: MySyncState;
}

export interface LanServerStatus {
  running: boolean;
  port: number;
  urls: string[];
}
