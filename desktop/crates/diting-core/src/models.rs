//! 核心数据结构与前后端契约定义。
//!
//! 所有结构体的 JSON 字段名严格保持 snake_case，与 `docs/desktop-design.md` §5 / §6、
//! 前端 `desktop/src/types/domain.ts` 以及既有 `messages.db` / `config.json` 1:1 精确对齐。

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// 中国传统色 16 色板（与 Python `core.PALETTE` 及前端 `PALETTE` 一致）。
pub const PALETTE: &[(&str, &str)] = &[
    ("胭脂", "#C02C38"),
    ("朱红", "#ED5126"),
    ("橘橙", "#F97D1C"),
    ("土黄", "#D6A01D"),
    ("赭石", "#9A6A3A"),
    ("草绿", "#6A8C2C"),
    ("孔雀绿", "#229453"),
    ("竹绿", "#1BA784"),
    ("翠蓝", "#1E9EB3"),
    ("群青", "#1772B4"),
    ("宝蓝", "#4B5CC4"),
    ("雪青", "#8076A3"),
    ("青莲", "#8B2671"),
    ("品红", "#EF3473"),
    ("海棠", "#DB5A6B"),
    ("青灰", "#5A6E7F"),
];

/// 内置 Web Audio 合成提示音 id 列表。
pub const SOUND_IDS: &[&str] = &["ding", "double", "chime", "bell", "coin", "drop", "alert"];

/// 豆包语音合成大模型 3.0 默认音色 ID。
pub const DEFAULT_DOUBAO_VOICE: &str = "multi_female_tuanzi_v3_uranus_bigtts";

/// 语音播报自定义音色项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TtsVoiceOption {
    pub id: String,
    pub label: String,
}

/// 反序列化辅助：区分 JSON 中字段「缺省」(None) 与「显式传 null」(Some(None))。
pub fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

/// 动态展示条目（同时是 `messages.db` 读出结构与前后端事件载荷）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageEntry {
    /// 全局去重键，带来源前缀：`P`(帖) / `R`(评) / `H`(同花顺) / `A`(追加) / `M`(mock)
    pub key: String,
    /// 博主显示名
    pub name: String,
    /// 严格中文字面量："发帖" | "评论" | "转发" | "追加" | "推文" | "转推"
    pub kind: String,
    #[serde(default)]
    pub icon: String,
    /// 严格格式 `"YYYY-MM-DD HH:MM:SS"`
    pub time: String,
    /// 股吧或标的简称，无时为 `"—"`
    #[serde(default)]
    pub bar: String,
    /// 成品展示正文（已拼好 `[评论《xx》] ` / `[转发自 xx《xx》] ` 前缀）
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub link: String,
    #[serde(default)]
    pub quote_user: String,
    #[serde(default)]
    pub quote_text: String,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub quote_images: Vec<String>,
}

/// 抓取层归一化原始条目（进入 `engine` 加工成 `MessageEntry` 之前的结构）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawItem {
    pub key: String,
    pub kind: String,
    #[serde(default)]
    pub icon: String,
    pub time: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub bar: String,
    #[serde(default)]
    pub ctx_user: String,
    #[serde(default)]
    pub ctx_text: String,
    #[serde(default)]
    pub link: String,
    #[serde(default)]
    pub quote_user: String,
    #[serde(default)]
    pub quote_text: String,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub quote_images: Vec<String>,
    /// 同花顺单帖全文补全所需的 contentId（入库前不落盘）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ths_content_id: Option<String>,
}

/// 关注等级（决定分级提示音与通知优先级）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WatchPriority {
    Low = 0,
    #[default]
    Normal = 1,
    High = 2,
}

/// 启用的监控数据源类型（推特/微博当前已关闭，不暴露到 UI）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UserSource {
    #[default]
    Guba,
    Ths,
}

impl UserSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            UserSource::Guba => "guba",
            UserSource::Ths => "ths",
        }
    }

    /// 生成对应的 `state.json` 来源键（skey）。
    pub fn skey(&self, uid: &str) -> String {
        match self {
            UserSource::Guba => uid.to_string(),
            UserSource::Ths => format!("ths:{}", uid),
        }
    }
}

/// 给前端展示与编辑的用户 DTO（对应 `core.list_users()`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserConfig {
    pub uid: String,
    pub name: String,
    pub source: UserSource,
    /// 生效色（`own_color` 优先，其次分组色）
    pub color: Option<String>,
    /// 用户单独指定的颜色（设置抽屉按此回显）
    pub own_color: Option<String>,
    pub group: Option<String>,
    pub mute: bool,
    pub hidden: bool,
    /// 用户专属提示音 id，`None` 时按 `priority` / 默认音
    pub sound: Option<String>,
    pub tts: bool,
    /// 用户专属语音播报音色 id，`None` 时跟随全局默认音色
    #[serde(default)]
    pub tts_voice: Option<String>,
    /// 仅股吧有效：`Some(bool)`；同花顺恒为 `None`
    pub check_appends: Option<bool>,
    #[serde(default)]
    pub priority: WatchPriority,
}

/// 分组配置项（顺序即侧栏展示顺序）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupConfig {
    pub name: String,
    pub color: Option<String>,
}

/// 监控运行参数（映射 `config.json` 顶层标量）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    pub poll_interval_seconds: u64,
    pub append_check_interval_seconds: u64,
    pub ths_poll_interval_seconds: u64,
    pub monitor_posts: bool,
    pub monitor_replies: bool,
    pub tts_rate: f64,
    pub tts_volume: u8,
    pub proxy: Option<String>,
    pub append_window_hours: u64,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            poll_interval_seconds: 60,
            append_check_interval_seconds: 300,
            ths_poll_interval_seconds: 180,
            monitor_posts: true,
            monitor_replies: true,
            tts_rate: 1.0,
            tts_volume: 80,
            proxy: None,
            append_window_hours: 24,
        }
    }
}

/// 按关注等级映射的提示音 id。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrioritySounds {
    pub high: String,
    pub normal: String,
    pub low: String,
}

impl Default for PrioritySounds {
    fn default() -> Self {
        Self {
            high: "alert".to_string(),
            normal: "ding".to_string(),
            low: "drop".to_string(),
        }
    }
}

/// 多显示器窗口位置与尺寸记忆。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedWindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    pub monitor_name: Option<String>,
}

/// 桌面端专属配置（独立落盘 `desktop-settings.json`，不污染 `config.json`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopSettings {
    pub always_on_top: bool,
    pub close_to_tray: bool,
    pub start_minimized: bool,
    pub autostart: bool,
    pub notify_enabled: bool,
    pub sound_enabled: bool,
    pub default_sound: String,
    pub sound_volume: u8,
    pub priority_sounds: PrioritySounds,
    pub lan_enabled: bool,
    pub lan_port: u16,
    /// 界面整体缩放百分比（75..=150，默认 100）
    pub ui_zoom: u16,
    /// UI 界面基准字号（11..=20，默认 13）
    pub ui_font_size: u16,
    /// 正文阅读字号（12..=24，默认 14）
    pub body_font_size: u16,
    pub window_state: Option<SavedWindowState>,
    /// 语音播报引擎：`"system"`（Windows 原生）或 `"doubao"`（豆包 3.0）
    pub tts_provider: String,
    /// 豆包语音合成 3.0 API Key（本地 `desktop-settings.json` 存储，局域网接口脱敏）
    pub doubao_api_key: String,
    /// 豆包语音全局默认音色 ID
    pub doubao_default_voice: String,
    /// 用户手动添加的额外豆包音色列表
    pub doubao_custom_voices: Vec<TtsVoiceOption>,
}

impl Default for DesktopSettings {
    fn default() -> Self {
        Self {
            always_on_top: false,
            close_to_tray: true,
            start_minimized: false,
            autostart: false,
            notify_enabled: true,
            sound_enabled: true,
            default_sound: "ding".to_string(),
            sound_volume: 80,
            priority_sounds: PrioritySounds::default(),
            lan_enabled: false,
            lan_port: 17777,
            ui_zoom: 100,
            ui_font_size: crate::ui_prefs::UI_FONT_DEFAULT,
            body_font_size: crate::ui_prefs::BODY_FONT_DEFAULT,
            window_state: None,
            tts_provider: "system".to_string(),
            doubao_api_key: String::new(),
            doubao_default_voice: DEFAULT_DOUBAO_VOICE.to_string(),
            doubao_custom_voices: Vec::new(),
        }
    }
}

impl DesktopSettings {
    /// 生成面向局域网副屏的脱敏副本，避免暴露本机 API Key。
    pub fn redacted_for_lan(&self) -> Self {
        let mut copy = self.clone();
        copy.doubao_api_key.clear();
        copy
    }
}

/// 桌面配置局部更新补丁（供 `update_desktop_settings` 使用）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopSettingsPatch {
    pub always_on_top: Option<bool>,
    pub close_to_tray: Option<bool>,
    pub start_minimized: Option<bool>,
    pub autostart: Option<bool>,
    pub notify_enabled: Option<bool>,
    pub sound_enabled: Option<bool>,
    pub default_sound: Option<String>,
    pub sound_volume: Option<u8>,
    pub priority_sounds: Option<PrioritySounds>,
    pub lan_enabled: Option<bool>,
    pub lan_port: Option<u16>,
    pub ui_zoom: Option<u16>,
    pub ui_font_size: Option<u16>,
    pub body_font_size: Option<u16>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub window_state: Option<Option<SavedWindowState>>,
    pub tts_provider: Option<String>,
    pub doubao_api_key: Option<String>,
    pub doubao_default_voice: Option<String>,
    pub doubao_custom_voices: Option<Vec<TtsVoiceOption>>,
}

/// 大盘条载荷（与 `docs/market-strip-design.md` §5 完全同构）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketPayload {
    pub phase: String,
    pub at: String,
    pub trade_date: String,
    pub idx: Vec<MarketIndex>,
    pub amt: f64,
    pub vol: Option<MarketVol>,
    pub kospi: Option<MarketKospi>,
    pub err: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketIndex {
    pub code: String,
    pub nm: String,
    pub px: f64,
    pub chg: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketVol {
    pub ratio: f64,
    pub diff: i64,
    pub tag: String,
    pub vs: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketKospi {
    pub px: f64,
    pub chg: f64,
    pub open: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<Vec<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prev: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slots: Option<usize>,
}

/// 抓取健康度摘要（M3 扩展，M1 可为 `None`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthSummary {
    /// `"ok"` | `"degraded"` | `"down"`
    pub state: String,
    pub failing_count: usize,
    pub total_count: usize,
}

/// 状态栏与监控运行状态载荷。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusPayload {
    pub text: String,
    pub running: bool,
    pub last_check: String,
    pub last_success_at: Option<String>,
    /// `"live"` | `"mock"`
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health: Option<HealthSummary>,
}

/// 首屏快照载荷（对应 `get_snapshot` / `GET /api/snapshot`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotPayload {
    pub items: Vec<MessageEntry>,
    pub has_more: bool,
    pub total_count: u64,
    pub status: StatusPayload,
    pub users: Vec<UserConfig>,
    pub groups: Vec<GroupConfig>,
    pub config: AppConfig,
    pub desktop: DesktopSettings,
    pub market: Option<MarketPayload>,
}

/// 点击 Windows 通知后的定位事件载荷（`diting:focus_item`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusItemPayload {
    pub key: String,
    pub name: String,
    pub time: String,
}

/// 配置变更广播载荷（`diting:config`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigEventPayload {
    pub users: Vec<UserConfig>,
    pub groups: Vec<GroupConfig>,
    pub config: AppConfig,
}

// ---------- M1 Command 请求/响应结构（对应 docs/desktop-design.md §6.1）----------

/// `load_older` 响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadOlderResp {
    pub items: Vec<MessageEntry>,
    pub has_more: bool,
}

/// `search_messages` 查询参数。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchReq {
    pub query: String,
    pub limit: Option<usize>,
    pub user: Option<String>,
    pub date_from: Option<String>,
    pub date_to: Option<String>,
}

/// `search_messages` 响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResp {
    pub items: Vec<MessageEntry>,
    pub count: usize,
    /// `"fts5"` 或 `"like"`
    pub engine: String,
}

/// `control_monitor` 请求。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlReq {
    /// `"start"` | `"stop"` | `"clear"` | `"test_toast"` | `"test_tts"` | `"stop_tts"` | `"quit"`
    pub action: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub rate: Option<f64>,
    #[serde(default)]
    pub volume: Option<u8>,
    #[serde(default)]
    pub voice: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
}

/// 通用动作执行结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionResp {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `probe_user` 响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeUserResp {
    pub uid: String,
    pub name: String,
}

/// 新增用户请求体。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ManageUserAdd {
    pub uid: String,
    pub name: Option<String>,
    pub source: Option<UserSource>,
    pub color: Option<String>,
    pub group: Option<String>,
    pub mute: Option<bool>,
    pub hidden: Option<bool>,
    pub sound: Option<String>,
    pub tts: Option<bool>,
    pub tts_voice: Option<String>,
    pub check_appends: Option<bool>,
    pub priority: Option<WatchPriority>,
}

/// 批量更新时的单用户补丁。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ManageUserPatch {
    pub uid: String,
    pub source: Option<UserSource>,
    pub name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub color: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub group: Option<Option<String>>,
    pub mute: Option<bool>,
    pub hidden: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub sound: Option<Option<String>>,
    pub tts: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub tts_voice: Option<Option<String>>,
    pub check_appends: Option<bool>,
    pub priority: Option<WatchPriority>,
}

/// 运行参数局部补丁。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfigPatch {
    pub poll_interval_seconds: Option<u64>,
    pub append_check_interval_seconds: Option<u64>,
    pub ths_poll_interval_seconds: Option<u64>,
    pub monitor_posts: Option<bool>,
    pub monitor_replies: Option<bool>,
    pub tts_rate: Option<f64>,
    pub tts_volume: Option<u8>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub proxy: Option<Option<String>>,
    pub append_window_hours: Option<u64>,
}

/// `manage_config` 请求（支持 `add` / `delete` / `update_all`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ManageConfigReq {
    pub action: String,
    pub user: Option<ManageUserAdd>,
    pub uid: Option<String>,
    pub source: Option<UserSource>,
    pub users: Option<Vec<ManageUserPatch>>,
    pub groups: Option<Vec<GroupConfig>>,
    pub config: Option<AppConfigPatch>,
}

/// `manage_config` 响应。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManageConfigResp {
    pub users: Vec<UserConfig>,
    pub groups: Vec<GroupConfig>,
    pub config: AppConfig,
}

impl From<ManageConfigResp> for ConfigEventPayload {
    fn from(r: ManageConfigResp) -> Self {
        Self {
            users: r.users,
            groups: r.groups,
            config: r.config,
        }
    }
}

/// `get_app_info` 响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppInfoResp {
    pub version: String,
    pub data_dir: String,
    pub mock: bool,
    pub lan_urls: Vec<String>,
}

// ---------- 磁盘 config.json 原始结构（保留全部未知字段）----------

/// 磁盘 `config.json` 原始结构。
///
/// 通过 `#[serde(flatten)] pub extra` 完整保留下线中的 `twitter_*` / `weibo_*` / `push` 等字段，
/// 通过 `IndexMap` 严格保留 `groups` 的插入顺序。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RawConfigFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poll_interval_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor_posts: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor_replies: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub append_check_interval_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ths_poll_interval_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub append_window_hours: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts_rate: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts_volume: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub my_uid: Option<String>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub groups: IndexMap<String, String>,
    #[serde(default)]
    pub users: Vec<RawUserEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ths_users: Vec<RawUserEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ai: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 磁盘 `config.json` 中的单个监控用户记录。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RawUserEntry {
    pub uid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mute: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts_voice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check_appends: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<WatchPriority>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
