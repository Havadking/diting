//! 谛听 GPUI 主视图协调器：虚拟动态流、事件总线桥接、搜索、配图缓存、托盘与设置弹窗。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::{Duration as ChronoDuration, NaiveDate};
use diting_core::crawler::images::image_cache_path;
use diting_core::db::my_replies::{MyReplyEntry, MyReplyTarget, MySyncMeta, MySyncState};
use diting_core::db::summaries::SummaryRecord;
use diting_core::engine::my_sync::{MyRepliesQueryReq, MySyncReq};
use diting_core::engine::sound::{play_sound_async, resolve_batch_sound, SOUNDS};
use diting_core::engine::summary::{
    AiProfileInput, AiSettingsResp, GenerateSummaryReq, SaveAiSettingsReq, TestAiReq,
    THINKING_MODES,
};
use diting_core::engine::{EngineEvent, MonitorEngine};
use diting_core::models::{
    AppConfig, AppConfigPatch, DesktopSettings, DesktopSettingsPatch, FocusItemPayload,
    GroupConfig, ManageConfigReq, ManageUserAdd, ManageUserPatch, MarketPayload, MessageEntry,
    SearchReq, StatusPayload, TtsVoiceOption, UserConfig, UserSource, WatchPriority, PALETTE,
};
use diting_core::paths::DataPaths;
use diting_core::ui_prefs::{
    clamp_body_font_size, clamp_ui_font_size, clamp_ui_zoom, load_ui_prefs, save_ui_prefs, AppView,
    ThemeMode, UiPrefs, BODY_FONT_DEFAULT, UI_FONT_DEFAULT, UI_ZOOM_STEP,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::platform::tray::TrayManager;
use crate::platform::{autostart, notify, window as win_platform, PlatformCommand};
use crate::theme::{apply_kit_theme, apply_window_typography, ui_scale, DitingPalette};
use crate::ui::date_picker::{
    render_date_picker_modal, DateFilter, DatePickerAction, DatePickerProps,
};
use crate::ui::feed_card::{
    date_start_row_index, pick_top_visible_row, render_feed_row, render_sticky_date_bar,
    resolve_sticky_date, FeedCardAction, FeedRow, StickyDateAction,
};
use crate::ui::lightbox::{render_lightbox, LightboxAction, LightboxState};
use crate::ui::market_strip::render_market_strip;
use crate::ui::mine_view::{render_mine_view, MineAction, MineViewProps};
use crate::ui::settings_modal::{
    merged_doubao_voices, render_settings_modal, SettingsAction, SettingsProps, SettingsTab,
    PRESET_DOUBAO_VOICES,
};
use crate::ui::sidebar::{render_sidebar, SidebarAction, SidebarProps, UNGROUPED_KEY};
use crate::ui::summary_view::{
    render_summary_view, LedgerFilter, SummaryAction, SummaryViewProps,
};
use crate::ui::title_bar::{render_title_bar, TopBarAction, TopBarProps};
use crate::utils::content::{today_str, weekday_of};
use crate::utils::stock::IncrementalStockDict;

const ESTIMATED_ROW_PX: f32 = 135.0;

/// 用于在 `rebuild_rows` 后定位并恢复原阅读位置的稳定行锚点。
#[derive(Clone, Debug, PartialEq, Eq)]
enum RowAnchor {
    LoadMore,
    DateHeader(String),
    Item(String),
    UnreadDivider,
    BottomSpacer,
}

impl RowAnchor {
    fn of(row: &FeedRow) -> Self {
        match row {
            FeedRow::LoadMore { .. } => Self::LoadMore,
            FeedRow::DateHeader { date, .. } => Self::DateHeader(date.clone()),
            FeedRow::Item { entry, .. } => Self::Item(entry.key.clone()),
            FeedRow::UnreadDivider { .. } => Self::UnreadDivider,
            FeedRow::BottomSpacer => Self::BottomSpacer,
        }
    }
}

/// 重建动态流列表后的滚动位置策略。
#[derive(Clone, Debug)]
enum ScrollPolicy {
    /// 重置到最底部（初始加载、切换筛选/视图/日期/清空）
    ToBottom,
    /// 若原本在底部则继续贴底，否则严格保持原阅读锚点不动（新消息到达、高亮自动取消）
    PreserveOrFollowBottom,
    /// 始终保持当前阅读锚点不动（展开/收起卡片、点击加载更早动态开始、配置刷新）
    PreserveAnchor,
    /// 折叠/展开指定日期分组时，保持原视口锚点或该日期分组标题在原位，绝不跳底
    AnchorDateHeader(String),
    /// 展开并精准滚动到指定日期第一条动态卡片顶部
    ScrollToDateStart(String),
    /// 顶部追加更早历史后，保持原首条内容行在视野中（上方露出 1 条新加载的历史）
    AnchorAfterPrepend,
}

/// 单用户 / 单分组筛选视图的独立范围标识。
#[derive(Clone, Debug, PartialEq, Eq)]
enum FeedScope {
    User(String),
    Group(String),
}

/// 单用户 / 单分组视图的独立分页缓冲（与全局 `items` 与侧栏计数严格解耦）。
struct ScopedFeedState {
    scope: FeedScope,
    names: Vec<String>,
    items: Vec<MessageEntry>,
    has_more: bool,
    loading: bool,
    seq: u64,
}

fn merge_sorted_entries(target: &mut Vec<MessageEntry>, incoming: Vec<MessageEntry>) {
    if incoming.is_empty() {
        return;
    }
    let mut seen: HashSet<String> = target.iter().map(|i| i.key.clone()).collect();
    let mut added = false;
    for it in incoming {
        if seen.insert(it.key.clone()) {
            target.push(it);
            added = true;
        }
    }
    if added {
        target.sort_by(|a, b| a.time.cmp(&b.time).then_with(|| a.key.cmp(&b.key)));
    }
}

/// 追踪每一帧实际 prepaint 绘制出的视口顶边可见行，解决 `ListAlignment::Bottom` 贴底或折叠当天时
/// `ListState::logical_scroll_top()` 返回底部锚点而非视口最顶部真实可见行的问题。
#[derive(Default)]
struct VisibleTopTracker {
    frame_rows: Vec<(usize, Bounds<Pixels>)>,
    confirmed_epoch: u64,
    confirmed_logical_top: ListOffset,
    confirmed_top_ix: Option<usize>,
}

impl VisibleTopTracker {
    fn begin_frame(&mut self) {
        self.frame_rows.clear();
    }

    fn record_row(&mut self, ix: usize, bounds: Bounds<Pixels>) {
        if let Some(existing) = self.frame_rows.iter_mut().find(|(i, _)| *i == ix) {
            existing.1 = bounds;
        } else {
            self.frame_rows.push((ix, bounds));
        }
    }

    fn finish_frame(
        &mut self,
        vp_top: Pixels,
        vp_bottom: Pixels,
        epoch: u64,
        logical_top: ListOffset,
    ) -> Option<usize> {
        let top_ix = pick_top_visible_row(&self.frame_rows, vp_top, vp_bottom)?;
        self.confirmed_epoch = epoch;
        self.confirmed_logical_top = logical_top;
        self.confirmed_top_ix = Some(top_ix);
        Some(top_ix)
    }

    fn effective_top_ix(&self, epoch: u64, logical_top: ListOffset) -> usize {
        if self.confirmed_epoch == epoch && self.confirmed_logical_top == logical_top {
            if let Some(ix) = self.confirmed_top_ix {
                return ix;
            }
        }
        logical_top.item_ix
    }
}

/// 按全列表真实总条目数比例映射的滚动条句柄。
///
/// 解决 GPUI `ListState` 惰性测量导致刚打开时未渲染条目高度为 0、滑块过长且无法一把拉到顶的问题。
#[derive(Clone)]
struct FeedScrollbarHandle {
    list: ListState,
    row_count: Arc<AtomicUsize>,
}

impl FeedScrollbarHandle {
    fn new(list: ListState) -> Self {
        Self {
            list,
            row_count: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn set_row_count(&self, count: usize) {
        self.row_count.store(count, Ordering::Relaxed);
    }
}

impl ScrollbarHandle for FeedScrollbarHandle {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.list.viewport_bounds()
    }

    fn content_size(&self) -> gpui_kit::Size<Pixels> {
        let vp = self.list.viewport_bounds().size;
        let count = self.row_count.load(Ordering::Relaxed);
        let est_h = (count as f32 * ESTIMATED_ROW_PX).max(f32::from(vp.height));
        size(vp.width, px(est_h))
    }

    fn offset(&self) -> Point<Pixels> {
        let vp_h = f32::from(self.list.viewport_bounds().size.height).max(1.0);
        let count = self.row_count.load(Ordering::Relaxed);
        if count <= 1 {
            return Point::default();
        }
        let total_h = (count as f32 * ESTIMATED_ROW_PX).max(vp_h);
        let max_scroll = (total_h - vp_h).max(0.0);
        if max_scroll <= 0.0 {
            return Point::default();
        }
        let visible_est = (vp_h / ESTIMATED_ROW_PX).max(1.0);
        let max_top_ix = (count as f32 - visible_est).max(1.0);
        let top_ix = self.list.logical_scroll_top().item_ix as f32;
        let progress = (top_ix / max_top_ix).clamp(0.0, 1.0);
        point(px(0.0), px(-progress * max_scroll))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let vp_h = f32::from(self.list.viewport_bounds().size.height).max(1.0);
        let count = self.row_count.load(Ordering::Relaxed);
        if count == 0 {
            return;
        }
        let total_h = (count as f32 * ESTIMATED_ROW_PX).max(vp_h);
        let max_scroll = (total_h - vp_h).max(1.0);
        let progress = (-f32::from(offset.y) / max_scroll).clamp(0.0, 1.0);

        if progress >= 0.995 {
            self.list.scroll_to(ListOffset {
                item_ix: count,
                offset_in_item: px(0.0),
            });
        } else if progress <= 0.005 {
            self.list.scroll_to(ListOffset {
                item_ix: 0,
                offset_in_item: px(0.0),
            });
        } else {
            let visible_est = (vp_h / ESTIMATED_ROW_PX).max(1.0);
            let max_top_ix = (count as f32 - visible_est).max(1.0);
            let target_ix = ((progress * max_top_ix).round() as usize).min(count - 1);
            self.list.scroll_to(ListOffset {
                item_ix: target_ix,
                offset_in_item: px(0.0),
            });
        }
    }
}

pub struct DitingApp {
    engine: MonitorEngine,
    paths: DataPaths,
    tray: Option<TrayManager>,
    cmd_tx: UnboundedSender<PlatformCommand>,

    // 引擎快照数据
    items: Vec<MessageEntry>,
    has_more: bool,
    older_busy: bool,
    scoped_feed: Option<ScopedFeedState>,
    scoped_seq: u64,
    status: StatusPayload,
    users: Vec<UserConfig>,
    groups: Vec<GroupConfig>,
    config: AppConfig,
    desktop: DesktopSettings,
    market: Option<MarketPayload>,

    // 界面偏好（落盘 ui-prefs.json）
    prefs: UiPrefs,
    kind_off: HashSet<String>,
    group_fold: HashSet<String>,

    // 动态流派生缓存与虚拟列表状态
    rows: Vec<FeedRow>,
    rows_epoch: u64,
    user_counts: HashMap<String, usize>,
    total_visible: usize,
    list_state: ListState,
    scrollbar_handle: FeedScrollbarHandle,
    visible_top: Rc<RefCell<VisibleTopTracker>>,
    stock_dict: IncrementalStockDict,

    // 交互态
    toggled_keys: HashSet<String>,
    new_keys: HashSet<String>,
    focused_key: Option<String>,
    tray_unread: u32,
    feed_unread: u32,
    lightbox: Option<LightboxState>,
    settings_open: bool,
    settings_tab: SettingsTab,
    add_source: UserSource,
    probe_busy: bool,
    avatars: HashMap<String, PathBuf>,
    avatar_refresh_busy: bool,
    settings_hint: Option<String>,
    toast_banner: Option<String>,

    // 搜索状态
    search_input: Entity<InputState>,
    add_uid_input: Entity<InputState>,
    add_name_input: Entity<InputState>,
    search_query: String,
    search_results: Option<Vec<MessageEntry>>,
    search_engine: Option<String>,
    search_seq: u64,

    // 二期：AI 日报状态
    summary_date: String,
    summary_user: Option<String>,
    summary_record: Option<SummaryRecord>,
    summary_done_users: HashSet<String>,
    summary_current_count: usize,
    summary_busy: bool,
    summary_error: Option<String>,
    summary_ledger_filter: LedgerFilter,
    summary_raw_mode: bool,

    // 二期：「我的评论」状态
    mine_uid_input: Entity<InputState>,
    mine_uid_editing: bool,
    mine_search_input: Entity<InputState>,
    mine_items: Vec<MyReplyEntry>,
    mine_selected_key: Option<String>,
    mine_total: u64,
    mine_matched: u64,
    mine_has_more: bool,
    mine_loading_more: bool,
    mine_targets: Vec<MyReplyTarget>,
    mine_selected_target: Option<String>,
    mine_target_picker_open: bool,
    mine_meta: Option<MySyncMeta>,
    mine_sync: MySyncState,

    // 二期：AI / TTS / 分组 / 代理 高级设置表单状态
    new_group_input: Entity<InputState>,
    proxy_input: Entity<InputState>,
    ai_settings: Option<AiSettingsResp>,
    ai_name_input: Entity<InputState>,
    ai_url_input: Entity<InputState>,
    ai_model_input: Entity<InputState>,
    ai_key_input: Entity<InputState>,
    ai_prompt_input: Entity<InputState>,
    ai_thinking: String,
    ai_busy: bool,
    tts_key_input: Entity<InputState>,
    tts_voice_input: Entity<InputState>,
    new_voice_label_input: Entity<InputState>,
    new_voice_id_input: Entity<InputState>,

    // 历史日期直跳模式
    date_filter: Option<DateFilter>,
    date_items: Option<Vec<MessageEntry>>,
    date_picker_open: bool,
    font_panel_open: bool,
    available_dates: Vec<(String, u64)>,

    // 按需图片下载去重集合
    inflight_images: Arc<std::sync::Mutex<HashSet<String>>>,

    _subscriptions: Vec<Subscription>,
}

impl DitingApp {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        engine: MonitorEngine,
        paths: DataPaths,
        tray: Option<TrayManager>,
        cmd_tx: UnboundedSender<PlatformCommand>,
        cmd_rx: UnboundedReceiver<PlatformCommand>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = engine.snapshot(300);
        let mut prefs = load_ui_prefs(&paths.ui_prefs_path());
        // 启动时始终展开当天分组，避免误折叠导致一打开看不到当天动态
        prefs.collapsed_dates.remove(&today_str());
        if prefs.ui_zoom == 100 && snap.desktop.ui_zoom != 100 {
            prefs.ui_zoom = clamp_ui_zoom(snap.desktop.ui_zoom);
        }
        if prefs.ui_font_size == UI_FONT_DEFAULT && snap.desktop.ui_font_size != UI_FONT_DEFAULT {
            prefs.ui_font_size = clamp_ui_font_size(snap.desktop.ui_font_size);
        }
        if prefs.body_font_size == BODY_FONT_DEFAULT
            && snap.desktop.body_font_size != BODY_FONT_DEFAULT
        {
            prefs.body_font_size = clamp_body_font_size(snap.desktop.body_font_size);
        }

        // 应用初始主题与字号缩放
        apply_kit_theme(prefs.theme, window, cx);
        apply_window_typography(prefs.ui_zoom, prefs.ui_font_size, window, cx);

        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("搜索历史动态…"));
        let add_uid_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("输入 UID 或主页/帖子链接"));
        let add_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("昵称（可留空由探测自动填充）"));
        let mine_uid_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("输入我的股吧 UID"));
        let mine_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索我的评论…"));
        let new_group_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("输入新分组名称"));
        let proxy_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx)
                .placeholder("留空直连，如 http://127.0.0.1:7890");
            if let Some(p) = &snap.config.proxy {
                s.set_value(p.clone(), window, cx);
            }
            s
        });
        let ai_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("配置名称（如 DeepSeek）"));
        let ai_url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("接口地址（如 https://api.deepseek.com/v1）")
        });
        let ai_model_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("模型名（如 deepseek-chat）"));
        let ai_key_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("API Key（留空则沿用已存密钥）"));
        let ai_prompt_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("留空使用默认结构化提示词");
            if let Ok(ai) = engine.get_ai_settings() {
                if !ai.prompt.is_empty() {
                    s.set_value(ai.prompt, window, cx);
                }
            }
            s
        });
        let tts_key_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("豆包 3.0 API Key");
            if !snap.desktop.doubao_api_key.is_empty() {
                s.set_value(snap.desktop.doubao_api_key.clone(), window, cx);
            }
            s
        });
        let tts_voice_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("默认音色 ID");
            if !snap.desktop.doubao_default_voice.is_empty() {
                s.set_value(snap.desktop.doubao_default_voice.clone(), window, cx);
            }
            s
        });
        let new_voice_label_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("音色名称（如 温柔女声）"));
        let new_voice_id_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("豆包音色 ID（如 zh_female_...）"));

        let kind_off: HashSet<String> = prefs.filter.kind_off.iter().cloned().collect();
        let group_fold: HashSet<String> = prefs.group_fold.iter().cloned().collect();

        let mut stock_dict = IncrementalStockDict::new();
        stock_dict.ingest(&snap.items);

        // 最新在最下方：使用 ListAlignment::Bottom 天然锚定底部
        let list_state = ListState::new(0, ListAlignment::Bottom, px(600.0));
        let scrollbar_handle = FeedScrollbarHandle::new(list_state.clone());

        // 订阅搜索框变更
        let sub_search = cx.subscribe_in(
            &search_input,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let q = state.read(cx).value().to_string();
                    this.on_search_changed(q, cx);
                }
            },
        );
        let sub_mine_search = cx.subscribe_in(
            &mine_search_input,
            window,
            |this, _state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.refresh_mine(cx);
                }
            },
        );

        let default_summary_user = snap.users.first().map(|u| u.name.clone());
        let initial_ai_settings = engine.get_ai_settings().ok();
        let initial_avatars = engine.cached_avatars();

        // 初始条目按时间正序排列（最旧在上、最新在最下方）
        let mut initial_items = snap.items;
        initial_items.sort_by(|a, b| a.time.cmp(&b.time).then_with(|| a.key.cmp(&b.key)));

        let mut app = Self {
            engine: engine.clone(),
            paths,
            tray,
            cmd_tx,
            items: initial_items,
            has_more: snap.has_more,
            older_busy: false,
            scoped_feed: None,
            scoped_seq: 0,
            status: snap.status,
            users: snap.users,
            groups: snap.groups,
            config: snap.config,
            desktop: snap.desktop,
            market: snap.market,
            prefs,
            kind_off,
            group_fold,
            rows: Vec::new(),
            rows_epoch: 0,
            user_counts: HashMap::new(),
            total_visible: 0,
            list_state,
            scrollbar_handle,
            visible_top: Rc::new(RefCell::new(VisibleTopTracker::default())),
            stock_dict,
            toggled_keys: HashSet::new(),
            new_keys: HashSet::new(),
            focused_key: None,
            tray_unread: 0,
            feed_unread: 0,
            lightbox: None,
            settings_open: false,
            settings_tab: SettingsTab::Users,
            add_source: UserSource::Guba,
            probe_busy: false,
            avatars: initial_avatars,
            avatar_refresh_busy: false,
            settings_hint: None,
            toast_banner: None,
            search_input,
            add_uid_input,
            add_name_input,
            search_query: String::new(),
            search_results: None,
            search_engine: None,
            search_seq: 0,
            summary_date: today_str(),
            summary_user: default_summary_user,
            summary_record: None,
            summary_done_users: HashSet::new(),
            summary_current_count: 0,
            summary_busy: false,
            summary_error: None,
            summary_ledger_filter: LedgerFilter::All,
            summary_raw_mode: false,
            mine_uid_input,
            mine_uid_editing: false,
            mine_search_input,
            mine_items: Vec::new(),
            mine_selected_key: None,
            mine_total: 0,
            mine_matched: 0,
            mine_has_more: false,
            mine_loading_more: false,
            mine_targets: Vec::new(),
            mine_selected_target: None,
            mine_target_picker_open: false,
            mine_meta: None,
            mine_sync: MySyncState::default(),
            new_group_input,
            proxy_input,
            ai_settings: initial_ai_settings,
            ai_name_input,
            ai_url_input,
            ai_model_input,
            ai_key_input,
            ai_prompt_input,
            ai_thinking: String::new(),
            ai_busy: false,
            tts_key_input,
            tts_voice_input,
            new_voice_label_input,
            new_voice_id_input,
            date_filter: None,
            date_items: None,
            date_picker_open: false,
            font_panel_open: false,
            available_dates: Vec::new(),
            inflight_images: Arc::new(std::sync::Mutex::new(HashSet::new())),
            _subscriptions: vec![sub_search, sub_mine_search],
        };

        app.rebuild_rows();
        if let Some(scope) = app.current_filter_scope() {
            app.activate_scope(Some(scope), cx);
        }
        app.refresh_summary();
        app.refresh_mine_initial(window, cx);
        app.spawn_engine_event_pump(cx);
        app.spawn_platform_command_pump(cmd_rx, window, cx);
        app
    }

    fn persist_prefs(&mut self) {
        self.prefs.filter.kind_off = self.kind_off.iter().cloned().collect();
        self.prefs.group_fold = self.group_fold.iter().cloned().collect();
        if let Err(err) = save_ui_prefs(&self.paths.ui_prefs_path(), &self.prefs) {
            tracing::warn!("保存 ui-prefs.json 失败: {err}");
        }
    }

    fn show_banner(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.toast_banner = Some(msg.into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2400))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.toast_banner = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn spawn_engine_event_pump(&self, cx: &mut Context<Self>) {
        let mut rx = self.engine.subscribe();
        cx.spawn(async move |this, cx| {
            loop {
                let evt = cx
                    .background_executor()
                    .spawn({
                        let mut rx_opt = None;
                        std::mem::swap(&mut rx_opt, &mut Some(rx));
                        async move {
                            let mut r = rx_opt.unwrap();
                            let res = r.recv().await;
                            (r, res)
                        }
                    })
                    .await;
                rx = evt.0;
                match evt.1 {
                    Ok(ev) => {
                        let ok = this.update(cx, |this, cx| {
                            this.handle_engine_event(ev, cx);
                        });
                        if ok.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        })
        .detach();
    }

    fn spawn_platform_command_pump(
        &self,
        mut cmd_rx: UnboundedReceiver<PlatformCommand>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            while let Some(cmd) = cmd_rx.recv().await {
                let res = cx.update_window(win_handle, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.handle_platform_command(cmd, window, cx);
                    });
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn handle_engine_event(&mut self, ev: EngineEvent, cx: &mut Context<Self>) {
        match ev {
            EngineEvent::History(entries) => {
                self.merge_entries(entries, false);
                self.rebuild_rows_with(ScrollPolicy::PreserveOrFollowBottom);
                cx.notify();
            }
            EngineEvent::New(entries) => {
                if entries.is_empty() {
                    return;
                }
                if let Some(sound_id) = resolve_batch_sound(&entries, &self.users, &self.desktop) {
                    play_sound_async(&sound_id, self.desktop.sound_volume);
                }
                let keys: Vec<String> = entries.iter().map(|e| e.key.clone()).collect();
                for k in &keys {
                    self.new_keys.insert(k.clone());
                }
                self.tray_unread = self.tray_unread.saturating_add(entries.len() as u32);
                let visible_new = entries
                    .iter()
                    .filter(|e| self.matches_current_filter(e))
                    .count() as u32;
                let near_bottom = self.is_near_bottom();
                if !near_bottom {
                    self.feed_unread = self.feed_unread.saturating_add(visible_new);
                }
                if let Some(tray) = &self.tray {
                    tray.update_status(self.status.running, self.tray_unread);
                }
                self.merge_entries(entries, true);
                self.rebuild_rows_with(ScrollPolicy::PreserveOrFollowBottom);
                cx.notify();

                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_secs(3))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        for k in &keys {
                            this.new_keys.remove(k);
                        }
                        this.rebuild_rows_with(ScrollPolicy::PreserveOrFollowBottom);
                        cx.notify();
                    });
                })
                .detach();
            }
            EngineEvent::Status(st) => {
                self.status = st;
                if let Some(tray) = &self.tray {
                    tray.update_status(self.status.running, self.tray_unread);
                }
                cx.notify();
            }
            EngineEvent::Market(m) => {
                self.market = Some(m);
                cx.notify();
            }
            EngineEvent::Config(cfg) => {
                self.users = cfg.users;
                self.groups = cfg.groups;
                self.config = cfg.config;
                if let Some(ref scoped) = self.scoped_feed {
                    let new_names = self.resolve_scope_names(&scoped.scope);
                    if new_names != scoped.names {
                        let scope = scoped.scope.clone();
                        self.activate_scope(Some(scope), cx);
                        cx.notify();
                        return;
                    }
                }
                self.rebuild_rows_with(ScrollPolicy::PreserveAnchor);
                cx.notify();
            }
            EngineEvent::Cleared => {
                self.items.clear();
                if let Some(ref mut scoped) = self.scoped_feed {
                    scoped.items.clear();
                    scoped.has_more = !scoped.names.is_empty();
                    scoped.loading = false;
                }
                self.tray_unread = 0;
                self.feed_unread = 0;
                self.rebuild_rows();
                cx.notify();
            }
            EngineEvent::DesktopChanged(d) => {
                self.desktop = d;
                if let Some(tray) = &self.tray {
                    tray.update_checks(
                        self.desktop.always_on_top,
                        !self.desktop.sound_enabled,
                        self.desktop.autostart,
                    );
                }
                cx.notify();
            }
            EngineEvent::Toast { title, body, focus } => {
                if self.desktop.notify_enabled {
                    let _ = notify::send_toast(&title, &body, focus, self.cmd_tx.clone());
                }
            }
            EngineEvent::MySync(st) => {
                let finished = !st.running && self.mine_sync.running;
                self.mine_sync = st;
                if finished {
                    self.refresh_mine(cx);
                }
                cx.notify();
            }
            EngineEvent::AvatarsUpdated(map) => {
                self.avatars = map;
                self.rebuild_rows_with(ScrollPolicy::PreserveAnchor);
                cx.notify();
            }
        }
    }

    fn handle_platform_command(
        &mut self,
        cmd: PlatformCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match cmd {
            PlatformCommand::ShowWindow => {
                win_platform::bring_to_front();
                window.activate_window();
                self.tray_unread = 0;
                if let Some(tray) = &self.tray {
                    tray.update_status(self.status.running, 0);
                }
                cx.notify();
            }
            PlatformCommand::ToggleRunning => {
                self.toggle_running(cx);
            }
            PlatformCommand::ToggleAlwaysOnTop => {
                self.toggle_always_on_top(cx);
            }
            PlatformCommand::ToggleMute => {
                self.toggle_sound(cx);
            }
            PlatformCommand::ToggleAutostart => {
                self.toggle_autostart(cx);
            }
            PlatformCommand::TestToast => {
                self.engine.test_toast();
                self.show_banner("已发送测试通知", cx);
            }
            PlatformCommand::FocusItem(payload) => {
                self.focus_item(payload, cx);
            }
            PlatformCommand::Quit => {
                self.persist_prefs();
                self.engine.shutdown();
                cx.quit();
            }
        }
    }

    fn merge_entries(&mut self, incoming: Vec<MessageEntry>, _is_new: bool) {
        self.stock_dict.ingest(&incoming);
        if let Some(ref mut scoped) = self.scoped_feed {
            let matched: Vec<MessageEntry> = incoming
                .iter()
                .filter(|it| scoped.names.iter().any(|n| n == &it.name))
                .cloned()
                .collect();
            merge_sorted_entries(&mut scoped.items, matched);
        }
        merge_sorted_entries(&mut self.items, incoming);
    }

    fn current_filter_scope(&self) -> Option<FeedScope> {
        if let Some(ref u) = self.prefs.filter.user {
            Some(FeedScope::User(u.clone()))
        } else {
            self.prefs
                .filter
                .group
                .as_ref()
                .map(|g| FeedScope::Group(g.clone()))
        }
    }

    fn resolve_scope_names(&self, scope: &FeedScope) -> Vec<String> {
        match scope {
            FeedScope::User(u) => vec![u.clone()],
            FeedScope::Group(g) => self
                .users
                .iter()
                .filter(|u| {
                    if u.hidden {
                        return false;
                    }
                    let ug = u.group.as_deref().unwrap_or("");
                    if g == UNGROUPED_KEY {
                        ug.is_empty() || !self.groups.iter().any(|cfg| cfg.name == ug)
                    } else {
                        ug == g.as_str()
                    }
                })
                .map(|u| u.name.clone())
                .collect(),
        }
    }

    fn activate_scope(&mut self, scope: Option<FeedScope>, cx: &mut Context<Self>) {
        self.scoped_seq = self.scoped_seq.wrapping_add(1);
        let seq = self.scoped_seq;

        let Some(scope) = scope else {
            self.scoped_feed = None;
            self.rebuild_rows();
            return;
        };

        let names = self.resolve_scope_names(&scope);
        let seeded: Vec<MessageEntry> = self
            .items
            .iter()
            .filter(|it| names.iter().any(|n| n == &it.name))
            .cloned()
            .collect();

        if names.is_empty() {
            self.scoped_feed = Some(ScopedFeedState {
                scope,
                names,
                items: Vec::new(),
                has_more: false,
                loading: false,
                seq,
            });
            self.rebuild_rows();
            return;
        }

        self.scoped_feed = Some(ScopedFeedState {
            scope,
            names: names.clone(),
            items: seeded,
            has_more: true,
            loading: true,
            seq,
        });
        self.rebuild_rows();

        let engine = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.load_older_for_names(&names, None, None, 200) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(ref mut scoped) = this.scoped_feed else {
                    return;
                };
                if scoped.seq != seq {
                    return;
                }
                scoped.loading = false;
                match res {
                    Ok(resp) => {
                        this.stock_dict.ingest(&resp.items);
                        scoped.has_more = resp.has_more;
                        merge_sorted_entries(&mut scoped.items, resp.items);
                    }
                    Err(err) => {
                        scoped.has_more = false;
                        this.show_banner(format!("加载历史失败：{err}"), cx);
                    }
                }
                this.rebuild_rows_with(ScrollPolicy::ToBottom);
                cx.notify();
            });
        })
        .detach();
    }

    fn focus_item(&mut self, payload: FocusItemPayload, cx: &mut Context<Self>) {
        // 清除筛选以便定位到目标动态
        self.prefs.filter.user = None;
        self.prefs.filter.group = None;
        self.scoped_seq = self.scoped_seq.wrapping_add(1);
        self.scoped_feed = None;
        self.kind_off.clear();
        self.search_results = None;
        self.search_query.clear();

        if !self.items.iter().any(|i| i.key == payload.key) {
            if let Ok(Some(entry)) = self.engine.get_item_by_key(&payload.key) {
                self.merge_entries(vec![entry], false);
            }
        }
        // 通知直达定位时，确保目标动态必然处于展开态（兼容全局展开/摘要异或语义）
        if self.prefs.default_expanded {
            self.toggled_keys.remove(&payload.key);
        } else {
            self.toggled_keys.insert(payload.key.clone());
        }
        self.focused_key = Some(payload.key.clone());
        self.rebuild_rows();

        if let Some(idx) = self.rows.iter().position(|r| {
            matches!(r, FeedRow::Item { entry, .. } if entry.key == payload.key)
        }) {
            self.list_state.scroll_to_reveal_item(idx);
        }
        cx.notify();

        let key_clear = payload.key;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(3))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.focused_key.as_deref() == Some(key_clear.as_str()) {
                    this.focused_key = None;
                    this.rebuild_rows_with(ScrollPolicy::PreserveAnchor);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn on_search_changed(&mut self, query: String, cx: &mut Context<Self>) {
        self.search_query = query.clone();
        self.search_seq = self.search_seq.wrapping_add(1);
        let seq = self.search_seq;
        let trimmed = query.trim().to_string();

        if trimmed.is_empty() {
            self.search_results = None;
            self.search_engine = None;
            let expected = self.current_filter_scope();
            let mismatch = self.scoped_feed.as_ref().map(|s| &s.scope) != expected.as_ref();
            if mismatch && self.date_items.is_none() {
                self.activate_scope(expected, cx);
            } else {
                self.rebuild_rows();
            }
            cx.notify();
            return;
        }

        let engine = self.engine.clone();
        let user_filter = self.prefs.filter.user.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            let req = SearchReq {
                query: trimmed,
                limit: Some(300),
                user: user_filter,
                date_from: None,
                date_to: None,
            };
            let res = cx
                .background_executor()
                .spawn(async move { engine.search_messages(req) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.search_seq != seq {
                    return;
                }
                match res {
                    Ok(mut resp) => {
                        resp.items
                            .sort_by(|a, b| a.time.cmp(&b.time).then_with(|| a.key.cmp(&b.key)));
                        this.stock_dict.ingest(&resp.items);
                        this.search_results = Some(resp.items);
                        this.search_engine = Some(resp.engine);
                        this.rebuild_rows();
                        cx.notify();
                    }
                    Err(err) => {
                        this.show_banner(format!("搜索失败：{err}"), cx);
                    }
                }
            });
        })
        .detach();
    }

    /// 判断单条动态是否符合当前侧栏（用户/分组）与类型筛选条件。
    fn matches_current_filter(&self, it: &MessageEntry) -> bool {
        if self.kind_off.contains(&it.kind) {
            return false;
        }
        let user_cfg = self.users.iter().find(|u| u.name == it.name);
        let is_hidden = user_cfg.map(|u| u.hidden).unwrap_or(false);
        if let Some(ref u) = self.prefs.filter.user {
            if it.name != *u {
                return false;
            }
        } else if is_hidden {
            return false;
        }
        if let Some(ref g) = self.prefs.filter.group {
            let ug = user_cfg.and_then(|u| u.group.as_deref()).unwrap_or("");
            if g == UNGROUPED_KEY {
                if !ug.is_empty() && self.groups.iter().any(|cfg| cfg.name == ug) {
                    return false;
                }
            } else if ug != g.as_str() {
                return false;
            }
        }
        true
    }

    /// 判断当前动态流是否停留在最底部附近（不受未测量条目影响）。
    fn is_near_bottom(&self) -> bool {
        if self.rows.is_empty() {
            return true;
        }
        let last_ix = self.rows.len() - 1;
        if self.list_state.logical_scroll_top().item_ix >= last_ix.saturating_sub(1) {
            return true;
        }
        if let Some(bounds) = self.list_state.bounds_for_item(last_ix) {
            let vp_bottom = self.list_state.viewport_bounds().bottom();
            if bounds.origin.y <= vp_bottom + px(80.0) {
                return true;
            }
        }
        false
    }

    fn rebuild_rows(&mut self) {
        self.rebuild_rows_with(ScrollPolicy::ToBottom);
    }

    fn rebuild_rows_with(&mut self, policy: ScrollPolicy) {
        // 在替换 rows 之前记录当前视口滚动锚点与是否贴底
        let was_near_bottom = self.is_near_bottom();
        let old_top = self.list_state.logical_scroll_top();
        let old_top_anchor = self.rows.get(old_top.item_ix).map(RowAnchor::of);
        // 顶部追加历史时，记录当前视口顶部起第一条真正的内容行（跳过 LoadMore）
        let old_first_content_anchor = self
            .rows
            .iter()
            .skip(old_top.item_ix)
            .find(|r| !matches!(r, FeedRow::LoadMore { .. }))
            .map(RowAnchor::of);

        let mut user_color_map: HashMap<&str, Option<String>> = HashMap::new();
        let mut user_avatar_map: HashMap<&str, Option<PathBuf>> = HashMap::new();
        let mut group_of_user: HashMap<&str, &str> = HashMap::new();
        let mut hidden_users: HashSet<&str> = HashSet::new();

        for u in &self.users {
            user_color_map.insert(u.name.as_str(), u.color.clone());
            let av = self.avatars.get(&u.source.skey(&u.uid)).cloned();
            user_avatar_map.insert(u.name.as_str(), av);
            if let Some(g) = &u.group {
                group_of_user.insert(u.name.as_str(), g.as_str());
            }
            if u.hidden {
                hidden_users.insert(u.name.as_str());
            }
        }

        // 侧边栏计数始终以全局实时流（或当前搜索/日期直跳结果）为准，
        // 不受单用户/单分组独立翻页缓冲区影响，避免其他用户计数被连带拉高。
        let sidebar_source: &[MessageEntry] = self
            .search_results
            .as_deref()
            .or(self.date_items.as_deref())
            .unwrap_or(&self.items);

        let using_scoped = self.search_results.is_none()
            && self.date_items.is_none()
            && self.scoped_feed.is_some();

        let feed_source: &[MessageEntry] = if let Some(ref sr) = self.search_results {
            sr
        } else if let Some(ref di) = self.date_items {
            di
        } else if let Some(ref scoped) = self.scoped_feed {
            &scoped.items
        } else {
            &self.items
        };

        // 统计各用户计数（仅受类型过滤影响，供侧栏展示）
        self.user_counts.clear();
        self.total_visible = 0;
        for it in sidebar_source {
            if self.kind_off.contains(&it.kind) {
                continue;
            }
            *self.user_counts.entry(it.name.clone()).or_insert(0) += 1;
            if !hidden_users.contains(it.name.as_str()) {
                self.total_visible += 1;
            }
        }

        // 过滤当前动态流
        let filtered: Vec<&MessageEntry> = feed_source
            .iter()
            .filter(|it| {
                if let Some(ref u) = self.prefs.filter.user {
                    if it.name != *u {
                        return false;
                    }
                } else if hidden_users.contains(it.name.as_str()) {
                    return false;
                }
                if let Some(ref g) = self.prefs.filter.group {
                    let ug = group_of_user.get(it.name.as_str()).copied().unwrap_or("");
                    if g == UNGROUPED_KEY {
                        if !ug.is_empty() && self.groups.iter().any(|cfg| cfg.name == ug) {
                            return false;
                        }
                    } else if ug != g.as_str() {
                        return false;
                    }
                }
                !self.kind_off.contains(&it.kind)
            })
            .collect();

        // 按日期分组构建扁平行
        let mut date_groups: Vec<(String, Vec<&MessageEntry>)> = Vec::new();
        for it in filtered {
            let date = if it.time.len() >= 10 {
                it.time[..10].to_string()
            } else {
                "未知日期".to_string()
            };
            if let Some(last) = date_groups.last_mut() {
                if last.0 == date {
                    last.1.push(it);
                    continue;
                }
            }
            date_groups.push((date, vec![it]));
        }

        let today = today_str();
        let mut rows = Vec::with_capacity(feed_source.len() + date_groups.len() + 2);
        let mut divider_placed = false;

        // 顶部放「加载更早动态」（仅在实时流模式下显示）
        if self.search_results.is_none() && self.date_items.is_none() {
            if let Some(ref scoped) = self.scoped_feed {
                if !scoped.items.is_empty() || scoped.loading || scoped.has_more {
                    rows.push(FeedRow::LoadMore {
                        busy: scoped.loading,
                        has_more: scoped.has_more,
                    });
                }
            } else if !self.items.is_empty() {
                rows.push(FeedRow::LoadMore {
                    busy: self.older_busy,
                    has_more: self.has_more,
                });
            }
        }

        let feed_last_key = feed_source.last().map(|i| i.key.as_str());

        for (date, entries) in date_groups {
            let default_collapsed = false;
            let collapsed = self
                .prefs
                .collapsed_dates
                .get(&date)
                .copied()
                .unwrap_or(default_collapsed && date != today);

            rows.push(FeedRow::DateHeader {
                date: date.clone(),
                count: entries.len(),
                collapsed,
            });

            if !collapsed {
                for entry in entries {
                    let expanded = self.prefs.default_expanded
                        ^ self.toggled_keys.contains(&entry.key);
                    rows.push(FeedRow::Item {
                        entry: entry.clone(),
                        user_color: user_color_map
                            .get(entry.name.as_str())
                            .cloned()
                            .flatten(),
                        avatar_path: user_avatar_map
                            .get(entry.name.as_str())
                            .cloned()
                            .flatten(),
                        is_new: self.new_keys.contains(&entry.key),
                        is_focused: self.focused_key.as_deref() == Some(entry.key.as_str()),
                        expanded,
                    });
                    // 正序排列下，未读断点线放在上次已读那一条的正下方（最新未读在其下方）
                    if !divider_placed
                        && !using_scoped
                        && self.prefs.last_seen_key.as_deref() == Some(entry.key.as_str())
                        && feed_last_key != Some(entry.key.as_str())
                    {
                        divider_placed = true;
                        rows.push(FeedRow::UnreadDivider {
                            time_label: self.prefs.divider_time.clone().unwrap_or_default(),
                        });
                    }
                }
            }
        }

        // 底部留白占位，确保最后一张卡片完整露出圆角底边且不被右下角悬浮按钮遮挡
        if !rows.is_empty() {
            rows.push(FeedRow::BottomSpacer);
        }

        // 记录最新一条（正序末尾）为下次未读断点参考
        if self.prefs.last_seen_key.is_none() {
            if let Some(latest) = self.items.last() {
                self.prefs.last_seen_key = Some(latest.key.clone());
            }
        }

        self.rows = rows;
        self.rows_epoch = self.rows_epoch.wrapping_add(1);
        let new_len = self.rows.len();
        self.scrollbar_handle.set_row_count(new_len);
        self.list_state.reset(new_len);

        if new_len == 0 {
            return;
        }

        // 根据策略恢复滚动位置，避免操作顶部/中间内容时被误重置回底部
        match policy {
            ScrollPolicy::ToBottom => {
                // ListAlignment::Bottom 下 reset 默认停底
            }
            ScrollPolicy::PreserveOrFollowBottom => {
                if !was_near_bottom {
                    if let Some(anchor) = old_top_anchor {
                        if let Some(new_ix) =
                            self.rows.iter().position(|r| RowAnchor::of(r) == anchor)
                        {
                            self.list_state.scroll_to(ListOffset {
                                item_ix: new_ix,
                                offset_in_item: old_top.offset_in_item,
                            });
                        } else {
                            self.list_state.scroll_to(ListOffset {
                                item_ix: old_top.item_ix.min(new_len - 1),
                                offset_in_item: old_top.offset_in_item,
                            });
                        }
                    }
                }
            }
            ScrollPolicy::PreserveAnchor => {
                if let Some(anchor) = old_top_anchor {
                    if let Some(new_ix) = self.rows.iter().position(|r| RowAnchor::of(r) == anchor)
                    {
                        self.list_state.scroll_to(ListOffset {
                            item_ix: new_ix,
                            offset_in_item: old_top.offset_in_item,
                        });
                    } else {
                        self.list_state.scroll_to(ListOffset {
                            item_ix: old_top.item_ix.min(new_len - 1),
                            offset_in_item: px(0.0),
                        });
                    }
                }
            }
            ScrollPolicy::AnchorDateHeader(target_date) => {
                // 优先保持原视口顶部锚点不动（展开/折叠下方某天时画面丝滑就地展开）；
                // 若原顶部行本身在被折叠的日期内而消失，则定位到该日期标题处。
                if let Some(anchor) = old_top_anchor {
                    if let Some(new_ix) = self.rows.iter().position(|r| RowAnchor::of(r) == anchor)
                    {
                        self.list_state.scroll_to(ListOffset {
                            item_ix: new_ix,
                            offset_in_item: old_top.offset_in_item,
                        });
                        return;
                    }
                }
                let target_anchor = RowAnchor::DateHeader(target_date);
                if let Some(date_ix) = self
                    .rows
                    .iter()
                    .position(|r| RowAnchor::of(r) == target_anchor)
                {
                    self.list_state.scroll_to(ListOffset {
                        item_ix: date_ix,
                        offset_in_item: px(0.0),
                    });
                }
            }
            ScrollPolicy::ScrollToDateStart(target_date) => {
                if let Some(target_ix) = date_start_row_index(&self.rows, &target_date) {
                    self.list_state.scroll_to(ListOffset {
                        item_ix: target_ix,
                        offset_in_item: px(0.0),
                    });
                }
            }
            ScrollPolicy::AnchorAfterPrepend => {
                if let Some(anchor) = old_first_content_anchor {
                    if let Some(new_ix) = self.rows.iter().position(|r| RowAnchor::of(r) == anchor)
                    {
                        // 向上多露出 1 行刚加载出来的更早内容，给用户即时视觉反馈
                        let target_ix = new_ix.saturating_sub(1);
                        self.list_state.scroll_to(ListOffset {
                            item_ix: target_ix,
                            offset_in_item: px(0.0),
                        });
                        return;
                    }
                }
                self.list_state.scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.0),
                });
            }
        }
    }

    fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        if !self.rows.is_empty() {
            self.list_state.scroll_to(ListOffset {
                item_ix: self.rows.len(),
                offset_in_item: px(0.0),
            });
        }
        self.feed_unread = 0;
        self.tray_unread = 0;
        if let Some(latest) = self.items.last() {
            self.prefs.last_seen_key = Some(latest.key.clone());
            self.persist_prefs();
        }
        if let Some(tray) = &self.tray {
            tray.update_status(self.status.running, 0);
        }
        cx.notify();
    }

    fn resolve_or_schedule_image(
        &self,
        url: &str,
        this_weak: WeakEntity<Self>,
        cx: &App,
    ) -> Option<PathBuf> {
        let local = image_cache_path(&self.paths.images_dir(), url);
        if local.is_file() {
            return Some(local);
        }
        let mut guard = self.inflight_images.lock().ok()?;
        if !guard.insert(url.to_string()) {
            return None;
        }
        drop(guard);

        let engine = self.engine.clone();
        let url_owned = url.to_string();
        let inflight = Arc::clone(&self.inflight_images);
        cx.spawn(async move |cx| {
            let url_bg = url_owned.clone();
            let fetched = cx
                .background_executor()
                .spawn(async move {
                    diting_core::runtime::tokio_handle()
                        .block_on(engine.fetch_protocol_image(&url_bg))
                        .is_ok()
                })
                .await;
            if let Ok(mut g) = inflight.lock() {
                g.remove(&url_owned);
            }
            if fetched {
                let _ = this_weak.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
        None
    }

    fn toggle_running(&mut self, cx: &mut Context<Self>) {
        if self.status.running {
            self.engine.stop();
        } else if let Err(err) = self.engine.start() {
            self.show_banner(format!("启动监控失败：{err}"), cx);
        }
    }

    fn toggle_always_on_top(&mut self, cx: &mut Context<Self>) {
        let next = !self.desktop.always_on_top;
        win_platform::set_always_on_top(next);
        let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
            always_on_top: Some(next),
            ..Default::default()
        });
        cx.notify();
    }

    fn toggle_sound(&mut self, cx: &mut Context<Self>) {
        let next = !self.desktop.sound_enabled;
        let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
            sound_enabled: Some(next),
            ..Default::default()
        });
        cx.notify();
    }

    fn toggle_autostart(&mut self, cx: &mut Context<Self>) {
        let next = !self.desktop.autostart;
        match autostart::set_enabled(next) {
            Ok(()) => {
                let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
                    autostart: Some(next),
                    ..Default::default()
                });
            }
            Err(err) => self.show_banner(err, cx),
        }
        cx.notify();
    }

    fn set_zoom(&mut self, next_pct: u16, window: &mut Window, cx: &mut Context<Self>) {
        let clamped = clamp_ui_zoom(next_pct);
        self.prefs.ui_zoom = clamped;
        apply_window_typography(clamped, self.prefs.ui_font_size, window, cx);
        self.persist_prefs();
        let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
            ui_zoom: Some(clamped),
            ..Default::default()
        });
        cx.notify();
    }

    fn set_ui_font_size(&mut self, next_px: u16, window: &mut Window, cx: &mut Context<Self>) {
        let clamped = clamp_ui_font_size(next_px);
        self.prefs.ui_font_size = clamped;
        apply_window_typography(self.prefs.ui_zoom, clamped, window, cx);
        self.persist_prefs();
        let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
            ui_font_size: Some(clamped),
            ..Default::default()
        });
        cx.notify();
    }

    fn set_body_font_size(&mut self, next_px: u16, _window: &mut Window, cx: &mut Context<Self>) {
        let clamped = clamp_body_font_size(next_px);
        self.prefs.body_font_size = clamped;
        self.persist_prefs();
        let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
            body_font_size: Some(clamped),
            ..Default::default()
        });
        cx.notify();
    }

    fn reset_typography(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.ui_zoom = 100;
        self.prefs.ui_font_size = UI_FONT_DEFAULT;
        self.prefs.body_font_size = BODY_FONT_DEFAULT;
        apply_window_typography(100, UI_FONT_DEFAULT, window, cx);
        self.persist_prefs();
        let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
            ui_zoom: Some(100),
            ui_font_size: Some(UI_FONT_DEFAULT),
            body_font_size: Some(BODY_FONT_DEFAULT),
            ..Default::default()
        });
        cx.notify();
    }

    fn load_older(&mut self, cx: &mut Context<Self>) {
        // 单用户 / 单分组视图：只查该筛选范围内的更早历史，绝不写入全局 self.items
        if let Some(ref mut scoped) = self.scoped_feed {
            if scoped.loading || !scoped.has_more {
                return;
            }
            let (before, before_key) = match scoped.items.first() {
                Some(oldest) => (Some(oldest.time.clone()), Some(oldest.key.clone())),
                None => (None, None),
            };
            let names = scoped.names.clone();
            let seq = scoped.seq;
            scoped.loading = true;
            self.rebuild_rows_with(ScrollPolicy::PreserveAnchor);
            cx.notify();

            let engine = self.engine.clone();
            cx.spawn(async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        engine.load_older_for_names(
                            &names,
                            before.as_deref(),
                            before_key.as_deref(),
                            200,
                        )
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let Some(ref mut scoped) = this.scoped_feed else {
                        return;
                    };
                    if scoped.seq != seq {
                        return;
                    }
                    scoped.loading = false;
                    match res {
                        Ok(resp) => {
                            this.stock_dict.ingest(&resp.items);
                            scoped.has_more = resp.has_more;
                            merge_sorted_entries(&mut scoped.items, resp.items);
                        }
                        Err(err) => this.show_banner(format!("加载历史失败：{err}"), cx),
                    }
                    this.rebuild_rows_with(ScrollPolicy::AnchorAfterPrepend);
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        // 全部动态模式：沿用全局二元游标翻页
        if self.older_busy || !self.has_more {
            return;
        }
        // 正序排列下，最旧的一条在 items[0]
        let (before, before_key) = match self.items.first() {
            Some(oldest) => (oldest.time.clone(), oldest.key.clone()),
            None => return,
        };
        self.older_busy = true;
        self.rebuild_rows_with(ScrollPolicy::PreserveAnchor);
        cx.notify();

        let engine = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.load_older(&before, Some(&before_key), 200) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.older_busy = false;
                match res {
                    Ok(resp) => {
                        this.has_more = resp.has_more;
                        this.merge_entries(resp.items, false);
                    }
                    Err(err) => this.show_banner(format!("加载历史失败：{err}"), cx),
                }
                this.rebuild_rows_with(ScrollPolicy::AnchorAfterPrepend);
                cx.notify();
            });
        })
        .detach();
    }

    fn handle_top_action(
        &mut self,
        action: TopBarAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            TopBarAction::SwitchView(v) => {
                self.prefs.view = v;
                self.persist_prefs();
                match v {
                    AppView::Summary => self.refresh_summary(),
                    AppView::Mine => self.refresh_mine(cx),
                    AppView::Feed => {}
                }
                cx.notify();
            }
            TopBarAction::ToggleRunning => self.toggle_running(cx),
            TopBarAction::ToggleKind(k) => {
                if !self.kind_off.remove(&k) {
                    self.kind_off.insert(k);
                }
                self.persist_prefs();
                self.rebuild_rows();
                cx.notify();
            }
            TopBarAction::OpenDatePicker => {
                self.font_panel_open = false;
                self.available_dates = self.engine.list_message_dates().unwrap_or_default();
                self.date_picker_open = true;
                cx.notify();
            }
            TopBarAction::ClearSearch => {
                self.search_input.update(cx, |s, cx| s.set_value("", window, cx));
                self.search_query.clear();
                self.search_results = None;
                self.search_engine = None;
                let expected = self.current_filter_scope();
                let mismatch = self.scoped_feed.as_ref().map(|s| &s.scope) != expected.as_ref();
                if mismatch && self.date_items.is_none() {
                    self.activate_scope(expected, cx);
                } else {
                    self.rebuild_rows();
                }
                cx.notify();
            }
            TopBarAction::ToggleMarket => {
                self.prefs.show_market = !self.prefs.show_market;
                self.persist_prefs();
                cx.notify();
            }
            TopBarAction::ToggleSound => self.toggle_sound(cx),
            TopBarAction::ToggleDense => {
                self.prefs.dense = !self.prefs.dense;
                self.toggled_keys.clear();
                self.persist_prefs();
                self.rebuild_rows_with(ScrollPolicy::PreserveAnchor);
                cx.notify();
            }
            TopBarAction::ToggleDefaultExpanded => {
                self.prefs.default_expanded = !self.prefs.default_expanded;
                self.toggled_keys.clear();
                self.persist_prefs();
                self.rebuild_rows_with(ScrollPolicy::PreserveAnchor);
                cx.notify();
            }
            TopBarAction::ClearFeed => {
                self.engine.clear();
                self.show_banner("已清空当前显示列表（历史记录仍保存在数据库）", cx);
            }
            TopBarAction::CycleTheme => {
                self.prefs.theme = self.prefs.theme.next();
                apply_kit_theme(self.prefs.theme, window, cx);
                self.persist_prefs();
                cx.notify();
            }
            TopBarAction::SetTheme(mode) => {
                self.prefs.theme = mode;
                apply_kit_theme(mode, window, cx);
                self.persist_prefs();
                cx.notify();
            }
            TopBarAction::ToggleDisplayPanel => {
                self.font_panel_open = !self.font_panel_open;
                cx.notify();
            }
            TopBarAction::ToggleAlwaysOnTop => self.toggle_always_on_top(cx),
            TopBarAction::OpenSettings => {
                self.font_panel_open = false;
                self.settings_open = true;
                self.settings_hint = None;
                self.ai_settings = self.engine.get_ai_settings().ok();
                cx.notify();
            }
        }
    }

    fn handle_sidebar_action(&mut self, action: SidebarAction, cx: &mut Context<Self>) {
        let mut filter_changed = true;
        match action {
            SidebarAction::SelectAll => {
                self.prefs.filter.user = None;
                self.prefs.filter.group = None;
                self.feed_unread = 0;
            }
            SidebarAction::SelectGroup(g) => {
                self.prefs.filter.user = None;
                self.prefs.filter.group = Some(g);
                self.feed_unread = 0;
            }
            SidebarAction::SelectUser(u) => {
                self.prefs.filter.user = Some(u);
                self.prefs.filter.group = None;
                self.feed_unread = 0;
            }
            SidebarAction::ToggleGroupFold(g) => {
                if !self.group_fold.remove(&g) {
                    self.group_fold.insert(g);
                }
                filter_changed = false;
            }
            SidebarAction::ToggleRail => {
                self.prefs.rail = !self.prefs.rail;
                filter_changed = false;
            }
        }
        self.persist_prefs();
        if filter_changed {
            if self.search_results.is_none() && self.date_items.is_none() {
                let next_scope = self.current_filter_scope();
                self.activate_scope(next_scope, cx);
            } else {
                // 搜索或历史日期直跳模式下直接本地重筛，并清掉过期的 scoped_feed
                self.scoped_seq = self.scoped_seq.wrapping_add(1);
                self.scoped_feed = None;
                self.rebuild_rows();
            }
        }
        cx.notify();
    }

    fn handle_sticky_date_action(&mut self, action: StickyDateAction, cx: &mut Context<Self>) {
        match action {
            StickyDateAction::ToggleDate(d) => {
                self.handle_feed_action(FeedCardAction::ToggleDate(d), cx);
            }
            StickyDateAction::JumpToStart(d) => {
                self.jump_to_date_start(d, cx);
            }
        }
    }

    fn jump_to_date_start(&mut self, date: String, cx: &mut Context<Self>) {
        let is_collapsed = self
            .prefs
            .collapsed_dates
            .get(&date)
            .copied()
            .unwrap_or(false);
        if is_collapsed {
            self.prefs.collapsed_dates.insert(date.clone(), false);
            self.persist_prefs();
            self.rebuild_rows_with(ScrollPolicy::ScrollToDateStart(date));
        } else if let Some(target_ix) = date_start_row_index(&self.rows, &date) {
            self.list_state.scroll_to(ListOffset {
                item_ix: target_ix,
                offset_in_item: px(0.0),
            });
        }
        cx.notify();
    }

    fn handle_feed_action(&mut self, action: FeedCardAction, cx: &mut Context<Self>) {
        match action {
            FeedCardAction::ToggleDate(d) => {
                let cur = self.prefs.collapsed_dates.get(&d).copied().unwrap_or(false);
                self.prefs.collapsed_dates.insert(d.clone(), !cur);
                self.persist_prefs();
                self.rebuild_rows_with(ScrollPolicy::AnchorDateHeader(d));
                cx.notify();
            }
            FeedCardAction::ToggleExpand(k) => {
                if !self.toggled_keys.remove(&k) {
                    self.toggled_keys.insert(k);
                }
                self.rebuild_rows_with(ScrollPolicy::PreserveAnchor);
                cx.notify();
            }
            FeedCardAction::CopyText(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.show_banner("已复制到剪贴板", cx);
            }
            FeedCardAction::OpenLink(url) => {
                if let Err(err) = open::that(&url) {
                    self.show_banner(format!("打开链接失败：{err}"), cx);
                }
            }
            FeedCardAction::OpenLightbox(urls, idx) => {
                self.lightbox = LightboxState::open(urls, idx);
                cx.notify();
            }
            FeedCardAction::LoadOlder => self.load_older(cx),
        }
    }

    fn handle_lightbox_action(&mut self, action: LightboxAction, cx: &mut Context<Self>) {
        match action {
            LightboxAction::Close => self.lightbox = None,
            LightboxAction::Prev => {
                if let Some(lb) = &mut self.lightbox {
                    lb.prev();
                }
            }
            LightboxAction::Next => {
                if let Some(lb) = &mut self.lightbox {
                    lb.next();
                }
            }
            LightboxAction::ZoomIn => {
                if let Some(lb) = &mut self.lightbox {
                    lb.zoom_in();
                }
            }
            LightboxAction::ZoomOut => {
                if let Some(lb) = &mut self.lightbox {
                    lb.zoom_out();
                }
            }
            LightboxAction::ZoomReset => {
                if let Some(lb) = &mut self.lightbox {
                    lb.zoom_reset();
                }
            }
            LightboxAction::OpenLocalFile(path) => {
                let _ = open::that(path);
            }
        }
        cx.notify();
    }

    fn handle_settings_action(
        &mut self,
        action: SettingsAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            SettingsAction::Close => {
                self.settings_open = false;
                cx.notify();
            }
            SettingsAction::SwitchTab(tab) => {
                self.settings_tab = tab;
                cx.notify();
            }
            SettingsAction::SetAddSource(src) => {
                self.add_source = src;
                cx.notify();
            }
            SettingsAction::ProbeNewUser => {
                let uid_raw = self.add_uid_input.read(cx).value().trim().to_string();
                if uid_raw.is_empty() {
                    self.settings_hint = Some("请先输入 UID 或用户链接".to_string());
                    cx.notify();
                    return;
                }
                self.probe_busy = true;
                self.settings_hint = Some("正在探测用户昵称…".to_string());
                cx.notify();

                let engine = self.engine.clone();
                let src = self.add_source;
                let win_handle = window.window_handle();
                cx.spawn(async move |this, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            diting_core::runtime::tokio_handle()
                                .block_on(engine.probe_user(&uid_raw, src))
                        })
                        .await;
                    let _ = cx.update_window(win_handle, |_, window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.probe_busy = false;
                            match res {
                                Ok(resp) => {
                                    this.add_uid_input.update(cx, |s, cx| {
                                        s.set_value(resp.uid.clone(), window, cx)
                                    });
                                    this.add_name_input.update(cx, |s, cx| {
                                        s.set_value(resp.name.clone(), window, cx)
                                    });
                                    this.settings_hint =
                                        Some(format!("探测成功：{} ({})", resp.name, resp.uid));
                                }
                                Err(err) => {
                                    this.settings_hint = Some(format!("探测失败：{err}"));
                                }
                            }
                            cx.notify();
                        });
                    });
                })
                .detach();
            }
            SettingsAction::AddUser => {
                let uid = self.add_uid_input.read(cx).value().trim().to_string();
                let name = self.add_name_input.read(cx).value().trim().to_string();
                if uid.is_empty() {
                    self.settings_hint = Some("UID 不能为空".to_string());
                    cx.notify();
                    return;
                }
                let req = ManageConfigReq {
                    action: "add".to_string(),
                    user: Some(ManageUserAdd {
                        uid: uid.clone(),
                        name: if name.is_empty() { None } else { Some(name) },
                        source: Some(self.add_source),
                        ..Default::default()
                    }),
                    ..Default::default()
                };
                match self.engine.manage_config(req) {
                    Ok(_) => {
                        self.add_uid_input.update(cx, |s, cx| s.set_value("", window, cx));
                        self.add_name_input.update(cx, |s, cx| s.set_value("", window, cx));
                        self.settings_hint = Some(format!("已添加监控用户：{uid}"));
                    }
                    Err(err) => self.settings_hint = Some(format!("添加失败：{err}")),
                }
                cx.notify();
            }
            SettingsAction::RefreshAvatars => {
                if self.avatar_refresh_busy {
                    return;
                }
                self.avatar_refresh_busy = true;
                self.settings_hint = Some("正在抓取用户头像…".to_string());
                cx.notify();
                let engine = self.engine.clone();
                cx.spawn(async move |this, cx| {
                    let (ok, total) = cx
                        .background_executor()
                        .spawn(async move {
                            diting_core::runtime::tokio_handle()
                                .block_on(engine.refresh_avatars_async(true))
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.avatar_refresh_busy = false;
                        this.avatars = this.engine.cached_avatars();
                        this.rebuild_rows_with(ScrollPolicy::PreserveAnchor);
                        let msg = if total == 0 {
                            "暂无可刷新的监控用户".to_string()
                        } else {
                            format!("头像刷新完成：成功 {ok} / {total}")
                        };
                        this.settings_hint = Some(msg.clone());
                        this.show_banner(msg, cx);
                    });
                })
                .detach();
            }
            SettingsAction::CycleUserColor(source, uid) => {
                let cur_own = self
                    .users
                    .iter()
                    .find(|u| u.source == source && u.uid == uid)
                    .and_then(|u| u.own_color.clone());
                let next_color: Option<String> = match cur_own {
                    None => Some(PALETTE[0].1.to_string()),
                    Some(hex) => {
                        if let Some(pos) = PALETTE
                            .iter()
                            .position(|(_, c)| c.eq_ignore_ascii_case(&hex))
                        {
                            if pos + 1 < PALETTE.len() {
                                Some(PALETTE[pos + 1].1.to_string())
                            } else {
                                None
                            }
                        } else {
                            Some(PALETTE[0].1.to_string())
                        }
                    }
                };
                self.patch_user(
                    ManageUserPatch {
                        uid,
                        source: Some(source),
                        color: Some(next_color),
                        ..Default::default()
                    },
                    cx,
                );
            }
            SettingsAction::CycleUserGroup(source, uid) => {
                let cur_group = self
                    .users
                    .iter()
                    .find(|u| u.source == source && u.uid == uid)
                    .and_then(|u| u.group.clone());
                let next_group: Option<String> = if self.groups.is_empty() {
                    None
                } else {
                    match cur_group.as_deref() {
                        None | Some("") => Some(self.groups[0].name.clone()),
                        Some(gname) => {
                            if let Some(pos) = self.groups.iter().position(|g| g.name == gname) {
                                if pos + 1 < self.groups.len() {
                                    Some(self.groups[pos + 1].name.clone())
                                } else {
                                    None
                                }
                            } else {
                                Some(self.groups[0].name.clone())
                            }
                        }
                    }
                };
                self.patch_user(
                    ManageUserPatch {
                        uid,
                        source: Some(source),
                        group: Some(next_group),
                        ..Default::default()
                    },
                    cx,
                );
            }
            SettingsAction::CycleUserSound(source, uid) => {
                let cur = self
                    .users
                    .iter()
                    .find(|u| u.source == source && u.uid == uid)
                    .and_then(|u| u.sound.clone());
                let next: Option<String> = match cur.as_deref() {
                    None => Some(SOUNDS[0].id.to_string()),
                    Some(sid) => {
                        if let Some(pos) = SOUNDS.iter().position(|s| s.id == sid) {
                            if pos + 1 < SOUNDS.len() {
                                Some(SOUNDS[pos + 1].id.to_string())
                            } else {
                                None
                            }
                        } else {
                            Some(SOUNDS[0].id.to_string())
                        }
                    }
                };
                if let Some(ref sid) = next {
                    play_sound_async(sid, self.desktop.sound_volume);
                }
                self.patch_user(
                    ManageUserPatch {
                        uid,
                        source: Some(source),
                        sound: Some(next),
                        ..Default::default()
                    },
                    cx,
                );
            }
            SettingsAction::ToggleUserTts(source, uid, val) => {
                self.patch_user(
                    ManageUserPatch {
                        uid,
                        source: Some(source),
                        tts: Some(val),
                        ..Default::default()
                    },
                    cx,
                );
            }
            SettingsAction::CycleUserTtsVoice(source, uid) => {
                let all_voices = merged_doubao_voices(&self.desktop.doubao_custom_voices);
                let cur = self
                    .users
                    .iter()
                    .find(|u| u.source == source && u.uid == uid)
                    .and_then(|u| u.tts_voice.clone());
                let next: Option<String> = match cur.as_deref() {
                    None => all_voices.first().map(|v| v.id.clone()),
                    Some(vid) => {
                        if let Some(pos) = all_voices.iter().position(|v| v.id == vid) {
                            if pos + 1 < all_voices.len() {
                                Some(all_voices[pos + 1].id.clone())
                            } else {
                                None
                            }
                        } else {
                            all_voices.first().map(|v| v.id.clone())
                        }
                    }
                };
                self.patch_user(
                    ManageUserPatch {
                        uid,
                        source: Some(source),
                        tts_voice: Some(next),
                        ..Default::default()
                    },
                    cx,
                );
            }
            SettingsAction::ToggleUserMute(source, uid, val) => {
                self.patch_user(
                    ManageUserPatch {
                        uid,
                        source: Some(source),
                        mute: Some(val),
                        ..Default::default()
                    },
                    cx,
                );
            }
            SettingsAction::ToggleUserHidden(source, uid, val) => {
                self.patch_user(
                    ManageUserPatch {
                        uid,
                        source: Some(source),
                        hidden: Some(val),
                        ..Default::default()
                    },
                    cx,
                );
            }
            SettingsAction::ToggleUserAppends(source, uid, val) => {
                self.patch_user(
                    ManageUserPatch {
                        uid,
                        source: Some(source),
                        check_appends: Some(val),
                        ..Default::default()
                    },
                    cx,
                );
            }
            SettingsAction::CycleUserPriority(source, uid, prio) => {
                self.patch_user(
                    ManageUserPatch {
                        uid,
                        source: Some(source),
                        priority: Some(prio),
                        ..Default::default()
                    },
                    cx,
                );
            }
            SettingsAction::DeleteUser(source, uid) => {
                let req = ManageConfigReq {
                    action: "delete".to_string(),
                    uid: Some(uid),
                    source: Some(source),
                    ..Default::default()
                };
                if let Err(err) = self.engine.manage_config(req) {
                    self.settings_hint = Some(format!("删除失败：{err}"));
                }
                cx.notify();
            }
            SettingsAction::AddGroup => {
                let name = self.new_group_input.read(cx).value().trim().to_string();
                if name.is_empty() {
                    self.settings_hint = Some("分组名不能为空".to_string());
                    cx.notify();
                    return;
                }
                if self.groups.iter().any(|g| g.name == name) {
                    self.settings_hint = Some("该分组已存在".to_string());
                    cx.notify();
                    return;
                }
                let mut next = self.groups.clone();
                let color = PALETTE[next.len() % PALETTE.len()].1.to_string();
                next.push(GroupConfig {
                    name: name.clone(),
                    color: Some(color),
                });
                let _ = self.engine.manage_config(ManageConfigReq {
                    action: "update_all".to_string(),
                    groups: Some(next),
                    ..Default::default()
                });
                self.new_group_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.settings_hint = Some(format!("已新建分组：{name}"));
                cx.notify();
            }
            SettingsAction::DeleteGroup(idx) => {
                if idx < self.groups.len() {
                    let mut next = self.groups.clone();
                    let removed = next.remove(idx);
                    let _ = self.engine.manage_config(ManageConfigReq {
                        action: "update_all".to_string(),
                        groups: Some(next),
                        ..Default::default()
                    });
                    self.settings_hint = Some(format!("已删除分组：{}", removed.name));
                }
                cx.notify();
            }
            SettingsAction::MoveGroup(idx, delta) => {
                let target = idx as i32 + delta;
                if target >= 0 && (target as usize) < self.groups.len() {
                    let mut next = self.groups.clone();
                    next.swap(idx, target as usize);
                    let _ = self.engine.manage_config(ManageConfigReq {
                        action: "update_all".to_string(),
                        groups: Some(next),
                        ..Default::default()
                    });
                }
                cx.notify();
            }
            SettingsAction::CycleGroupColor(idx) => {
                if idx < self.groups.len() {
                    let mut next = self.groups.clone();
                    let next_col = match next[idx].color.as_deref() {
                        None => Some(PALETTE[0].1.to_string()),
                        Some(hex) => {
                            if let Some(pos) = PALETTE
                                .iter()
                                .position(|(_, c)| c.eq_ignore_ascii_case(hex))
                            {
                                if pos + 1 < PALETTE.len() {
                                    Some(PALETTE[pos + 1].1.to_string())
                                } else {
                                    None
                                }
                            } else {
                                Some(PALETTE[0].1.to_string())
                            }
                        }
                    };
                    next[idx].color = next_col;
                    let _ = self.engine.manage_config(ManageConfigReq {
                        action: "update_all".to_string(),
                        groups: Some(next),
                        ..Default::default()
                    });
                }
                cx.notify();
            }
            SettingsAction::AdjustPollInterval(delta) => {
                let next = (self.config.poll_interval_seconds as i64 + delta).clamp(15, 600) as u64;
                let _ = self.engine.manage_config(ManageConfigReq {
                    action: "update_all".to_string(),
                    config: Some(AppConfigPatch {
                        poll_interval_seconds: Some(next),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                cx.notify();
            }
            SettingsAction::AdjustThsInterval(delta) => {
                let next =
                    (self.config.ths_poll_interval_seconds as i64 + delta).clamp(30, 1800) as u64;
                let _ = self.engine.manage_config(ManageConfigReq {
                    action: "update_all".to_string(),
                    config: Some(AppConfigPatch {
                        ths_poll_interval_seconds: Some(next),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                cx.notify();
            }
            SettingsAction::AdjustAppendInterval(delta) => {
                let next = (self.config.append_check_interval_seconds as i64 + delta)
                    .clamp(60, 3600) as u64;
                let _ = self.engine.manage_config(ManageConfigReq {
                    action: "update_all".to_string(),
                    config: Some(AppConfigPatch {
                        append_check_interval_seconds: Some(next),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                cx.notify();
            }
            SettingsAction::AdjustAppendWindow(delta) => {
                let next = (self.config.append_window_hours as i64 + delta).clamp(6, 168) as u64;
                let _ = self.engine.manage_config(ManageConfigReq {
                    action: "update_all".to_string(),
                    config: Some(AppConfigPatch {
                        append_window_hours: Some(next),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                cx.notify();
            }
            SettingsAction::SaveProxy => {
                let raw = self.proxy_input.read(cx).value().trim().to_string();
                let proxy_val = if raw.is_empty() { None } else { Some(raw) };
                let _ = self.engine.manage_config(ManageConfigReq {
                    action: "update_all".to_string(),
                    config: Some(AppConfigPatch {
                        proxy: Some(proxy_val),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                self.settings_hint = Some("已保存 HTTP 代理配置".to_string());
                cx.notify();
            }
            SettingsAction::ToggleMonitorPosts => {
                let _ = self.engine.manage_config(ManageConfigReq {
                    action: "update_all".to_string(),
                    config: Some(AppConfigPatch {
                        monitor_posts: Some(!self.config.monitor_posts),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                cx.notify();
            }
            SettingsAction::ToggleMonitorReplies => {
                let _ = self.engine.manage_config(ManageConfigReq {
                    action: "update_all".to_string(),
                    config: Some(AppConfigPatch {
                        monitor_replies: Some(!self.config.monitor_replies),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                cx.notify();
            }
            SettingsAction::ToggleNotify => {
                let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
                    notify_enabled: Some(!self.desktop.notify_enabled),
                    ..Default::default()
                });
                cx.notify();
            }
            SettingsAction::ToggleSound => self.toggle_sound(cx),
            SettingsAction::AdjustSoundVolume(delta) => {
                let next = (self.desktop.sound_volume as i16 + delta).clamp(0, 100) as u8;
                let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
                    sound_volume: Some(next),
                    ..Default::default()
                });
                play_sound_async(&self.desktop.default_sound, next);
                cx.notify();
            }
            SettingsAction::SelectDefaultSound(sid) => {
                let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
                    default_sound: Some(sid),
                    ..Default::default()
                });
                cx.notify();
            }
            SettingsAction::CyclePrioritySound(prio) => {
                let mut ps = self.desktop.priority_sounds.clone();
                let cur = match prio {
                    WatchPriority::High => &mut ps.high,
                    WatchPriority::Normal => &mut ps.normal,
                    WatchPriority::Low => &mut ps.low,
                };
                let pos = SOUNDS.iter().position(|s| s.id == cur.as_str()).unwrap_or(0);
                let next_id = SOUNDS[(pos + 1) % SOUNDS.len()].id.to_string();
                *cur = next_id.clone();
                let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
                    priority_sounds: Some(ps),
                    ..Default::default()
                });
                play_sound_async(&next_id, self.desktop.sound_volume);
                cx.notify();
            }
            SettingsAction::PreviewSound(sid) => {
                play_sound_async(&sid, self.desktop.sound_volume);
            }
            SettingsAction::ToggleAlwaysOnTop => self.toggle_always_on_top(cx),
            SettingsAction::ToggleCloseToTray => {
                let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
                    close_to_tray: Some(!self.desktop.close_to_tray),
                    ..Default::default()
                });
                cx.notify();
            }
            SettingsAction::ToggleStartMinimized => {
                let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
                    start_minimized: Some(!self.desktop.start_minimized),
                    ..Default::default()
                });
                cx.notify();
            }
            SettingsAction::ToggleAutostart => self.toggle_autostart(cx),
            SettingsAction::AdjustUiFontSize(delta) => {
                let next = (self.prefs.ui_font_size as i16 + delta).max(1) as u16;
                self.set_ui_font_size(next, window, cx);
            }
            SettingsAction::AdjustBodyFontSize(delta) => {
                let next = (self.prefs.body_font_size as i16 + delta).max(1) as u16;
                self.set_body_font_size(next, window, cx);
            }
            SettingsAction::AdjustUiZoom(delta) => {
                let next = (self.prefs.ui_zoom as i16 + delta).max(50) as u16;
                self.set_zoom(next, window, cx);
            }
            SettingsAction::ResetTypography => {
                self.reset_typography(window, cx);
            }
            SettingsAction::TestToast => {
                self.engine.test_toast();
                self.settings_hint = Some("已发送测试系统通知".to_string());
                cx.notify();
            }
            SettingsAction::TestTts(voice_override) => {
                let engine = self.engine.clone();
                let voice_arg = voice_override.or_else(|| {
                    let v = self.tts_voice_input.read(cx).value().trim().to_string();
                    if v.is_empty() { None } else { Some(v) }
                });
                let key_arg = {
                    let k = self.tts_key_input.read(cx).value().trim().to_string();
                    if k.is_empty() { None } else { Some(k) }
                };
                let provider_arg = Some(self.desktop.tts_provider.clone());
                self.settings_hint = Some("正在试听语音播报…".to_string());
                cx.notify();
                cx.spawn(async move |this, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            diting_core::runtime::tokio_handle().block_on(engine.test_tts(
                                Some("谛听桌面端语音播报测试正常".to_string()),
                                None,
                                None,
                                voice_arg,
                                provider_arg,
                                key_arg,
                            ))
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.settings_hint = Some(match res {
                            Ok(()) => "语音播报测试已发送".to_string(),
                            Err(e) => format!("语音播报失败：{e}"),
                        });
                        cx.notify();
                    });
                })
                .detach();
            }
            SettingsAction::SelectAiProfile(id) => {
                if let Some(ai) = &self.ai_settings {
                    let profiles: Vec<AiProfileInput> = ai
                        .profiles
                        .iter()
                        .map(|p| AiProfileInput {
                            id: Some(p.id.clone()),
                            name: p.name.clone(),
                            base_url: p.base_url.clone(),
                            model: p.model.clone(),
                            thinking: p.thinking.clone(),
                            api_key: None,
                        })
                        .collect();
                    let req = SaveAiSettingsReq {
                        active: id.clone(),
                        prompt: ai.prompt.clone(),
                        profiles,
                    };
                    match self.engine.save_ai_settings(req) {
                        Ok(resp) => {
                            if let Some(sel) = resp.profiles.iter().find(|p| p.id == id) {
                                self.ai_name_input
                                    .update(cx, |s, cx| s.set_value(sel.name.clone(), window, cx));
                                self.ai_url_input.update(cx, |s, cx| {
                                    s.set_value(sel.base_url.clone(), window, cx)
                                });
                                self.ai_model_input
                                    .update(cx, |s, cx| s.set_value(sel.model.clone(), window, cx));
                                self.ai_key_input
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                self.ai_thinking = sel.thinking.clone();
                            }
                            self.ai_settings = Some(resp);
                            self.settings_hint = Some("已切换当前 AI 接口".to_string());
                        }
                        Err(e) => self.settings_hint = Some(format!("切换失败：{e}")),
                    }
                }
                cx.notify();
            }
            SettingsAction::DeleteAiProfile(id) => {
                if let Some(ai) = &self.ai_settings {
                    let profiles: Vec<AiProfileInput> = ai
                        .profiles
                        .iter()
                        .filter(|p| p.id != id)
                        .map(|p| AiProfileInput {
                            id: Some(p.id.clone()),
                            name: p.name.clone(),
                            base_url: p.base_url.clone(),
                            model: p.model.clone(),
                            thinking: p.thinking.clone(),
                            api_key: None,
                        })
                        .collect();
                    let next_active = if ai.active == id {
                        profiles
                            .first()
                            .and_then(|p| p.id.clone())
                            .unwrap_or_default()
                    } else {
                        ai.active.clone()
                    };
                    let req = SaveAiSettingsReq {
                        active: next_active,
                        prompt: ai.prompt.clone(),
                        profiles,
                    };
                    match self.engine.save_ai_settings(req) {
                        Ok(resp) => {
                            self.ai_settings = Some(resp);
                            self.settings_hint = Some("已删除 AI 接口配置".to_string());
                        }
                        Err(e) => self.settings_hint = Some(format!("删除失败：{e}")),
                    }
                }
                cx.notify();
            }
            SettingsAction::CycleAiThinking => {
                let idx = THINKING_MODES
                    .iter()
                    .position(|m| *m == self.ai_thinking)
                    .unwrap_or(0);
                self.ai_thinking = THINKING_MODES[(idx + 1) % THINKING_MODES.len()].to_string();
                cx.notify();
            }
            SettingsAction::SaveAiProfile => {
                let name = self.ai_name_input.read(cx).value().trim().to_string();
                let base_url = self.ai_url_input.read(cx).value().trim().to_string();
                let model = self.ai_model_input.read(cx).value().trim().to_string();
                let api_key = self.ai_key_input.read(cx).value().trim().to_string();
                if name.is_empty() || base_url.is_empty() || model.is_empty() {
                    self.settings_hint = Some("名称、接口地址与模型名均不能为空".to_string());
                    cx.notify();
                    return;
                }
                let mut profiles: Vec<AiProfileInput> = self
                    .ai_settings
                    .as_ref()
                    .map(|ai| {
                        ai.profiles
                            .iter()
                            .map(|p| AiProfileInput {
                                id: Some(p.id.clone()),
                                name: p.name.clone(),
                                base_url: p.base_url.clone(),
                                model: p.model.clone(),
                                thinking: p.thinking.clone(),
                                api_key: None,
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                let target_id = if let Some(existing) = profiles.iter_mut().find(|p| p.name == name) {
                    existing.base_url = base_url;
                    existing.model = model;
                    existing.thinking = self.ai_thinking.clone();
                    if !api_key.is_empty() {
                        existing.api_key = Some(api_key);
                    }
                    existing.id.clone().unwrap_or_default()
                } else {
                    let new_id = format!("p{}", chrono::Local::now().timestamp_millis());
                    profiles.push(AiProfileInput {
                        id: Some(new_id.clone()),
                        name,
                        base_url,
                        model,
                        thinking: self.ai_thinking.clone(),
                        api_key: if api_key.is_empty() {
                            None
                        } else {
                            Some(api_key)
                        },
                    });
                    new_id
                };

                let prompt = self
                    .ai_settings
                    .as_ref()
                    .map(|a| a.prompt.clone())
                    .unwrap_or_default();
                let req = SaveAiSettingsReq {
                    active: target_id,
                    prompt,
                    profiles,
                };
                match self.engine.save_ai_settings(req) {
                    Ok(resp) => {
                        self.ai_settings = Some(resp);
                        self.ai_key_input.update(cx, |s, cx| s.set_value("", window, cx));
                        self.settings_hint = Some("已保存 AI 接口配置".to_string());
                    }
                    Err(e) => self.settings_hint = Some(format!("保存失败：{e}")),
                }
                cx.notify();
            }
            SettingsAction::TestAiConnection => {
                let name = self.ai_name_input.read(cx).value().trim().to_string();
                let base_url = self.ai_url_input.read(cx).value().trim().to_string();
                let model = self.ai_model_input.read(cx).value().trim().to_string();
                let api_key = self.ai_key_input.read(cx).value().trim().to_string();
                let existing_id = self
                    .ai_settings
                    .as_ref()
                    .and_then(|ai| ai.profiles.iter().find(|p| p.name == name))
                    .map(|p| p.id.clone());

                self.ai_busy = true;
                self.settings_hint = Some("正在测试 AI 接口连通性…".to_string());
                cx.notify();

                let engine = self.engine.clone();
                let thinking = self.ai_thinking.clone();
                cx.spawn(async move |this, cx| {
                    let req = TestAiReq {
                        profile: AiProfileInput {
                            id: existing_id,
                            name,
                            base_url,
                            model,
                            thinking,
                            api_key: if api_key.is_empty() {
                                None
                            } else {
                                Some(api_key)
                            },
                        },
                    };
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            diting_core::runtime::tokio_handle()
                                .block_on(engine.test_ai_connection(req))
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.ai_busy = false;
                        this.settings_hint = Some(match res {
                            Ok(r) => format!("连接成功：{}", r.reply),
                            Err(e) => format!("连接失败：{e}"),
                        });
                        cx.notify();
                    });
                })
                .detach();
            }
            SettingsAction::SetTtsProvider(provider) => {
                let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
                    tts_provider: Some(provider),
                    ..Default::default()
                });
                cx.notify();
            }
            SettingsAction::AdjustTtsRate(delta) => {
                let next = ((self.config.tts_rate + delta) * 10.0).round() / 10.0;
                let clamped = next.clamp(0.5, 2.0);
                let _ = self.engine.manage_config(ManageConfigReq {
                    action: "update_all".to_string(),
                    config: Some(AppConfigPatch {
                        tts_rate: Some(clamped),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                cx.notify();
            }
            SettingsAction::AdjustTtsVolume(delta) => {
                let next = (self.config.tts_volume as i16 + delta).clamp(0, 100) as u8;
                let _ = self.engine.manage_config(ManageConfigReq {
                    action: "update_all".to_string(),
                    config: Some(AppConfigPatch {
                        tts_volume: Some(next),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                cx.notify();
            }
            SettingsAction::SaveAiPrompt => {
                if let Some(ai) = &self.ai_settings {
                    let prompt = self.ai_prompt_input.read(cx).value().trim().to_string();
                    let profiles: Vec<AiProfileInput> = ai
                        .profiles
                        .iter()
                        .map(|p| AiProfileInput {
                            id: Some(p.id.clone()),
                            name: p.name.clone(),
                            base_url: p.base_url.clone(),
                            model: p.model.clone(),
                            thinking: p.thinking.clone(),
                            api_key: None,
                        })
                        .collect();
                    let req = SaveAiSettingsReq {
                        active: ai.active.clone(),
                        prompt,
                        profiles,
                    };
                    match self.engine.save_ai_settings(req) {
                        Ok(resp) => {
                            self.ai_settings = Some(resp);
                            self.settings_hint = Some("已保存自定义日报提示词".to_string());
                        }
                        Err(e) => self.settings_hint = Some(format!("保存提示词失败：{e}")),
                    }
                }
                cx.notify();
            }
            SettingsAction::ResetAiPrompt => {
                self.ai_prompt_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                if let Some(ai) = &self.ai_settings {
                    let profiles: Vec<AiProfileInput> = ai
                        .profiles
                        .iter()
                        .map(|p| AiProfileInput {
                            id: Some(p.id.clone()),
                            name: p.name.clone(),
                            base_url: p.base_url.clone(),
                            model: p.model.clone(),
                            thinking: p.thinking.clone(),
                            api_key: None,
                        })
                        .collect();
                    let req = SaveAiSettingsReq {
                        active: ai.active.clone(),
                        prompt: String::new(),
                        profiles,
                    };
                    if let Ok(resp) = self.engine.save_ai_settings(req) {
                        self.ai_settings = Some(resp);
                    }
                }
                self.settings_hint = Some("已恢复默认日报提示词".to_string());
                cx.notify();
            }
            SettingsAction::SelectDefaultDoubaoVoice(vid) => {
                self.tts_voice_input
                    .update(cx, |s, cx| s.set_value(vid.clone(), window, cx));
                let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
                    doubao_default_voice: Some(vid),
                    ..Default::default()
                });
                self.settings_hint = Some("已更新默认豆包音色".to_string());
                cx.notify();
            }
            SettingsAction::AddCustomDoubaoVoice => {
                let id = self.new_voice_id_input.read(cx).value().trim().to_string();
                let label_raw = self
                    .new_voice_label_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_string();
                if id.is_empty() {
                    self.settings_hint = Some("豆包音色 ID 不能为空".to_string());
                    cx.notify();
                    return;
                }
                let all_voices = merged_doubao_voices(&self.desktop.doubao_custom_voices);
                if all_voices.iter().any(|v| v.id == id) {
                    self.settings_hint = Some("该音色 ID 已在音色库中".to_string());
                    cx.notify();
                    return;
                }
                let label = if label_raw.is_empty() {
                    id.clone()
                } else {
                    label_raw
                };
                let mut next_custom = self.desktop.doubao_custom_voices.clone();
                next_custom.push(TtsVoiceOption {
                    id: id.clone(),
                    label: label.clone(),
                });
                let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
                    doubao_custom_voices: Some(next_custom),
                    ..Default::default()
                });
                self.new_voice_label_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.new_voice_id_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.settings_hint = Some(format!("已添加自定义音色：{label}"));
                cx.notify();
            }
            SettingsAction::RemoveCustomDoubaoVoice(id) => {
                let next_custom: Vec<TtsVoiceOption> = self
                    .desktop
                    .doubao_custom_voices
                    .iter()
                    .filter(|v| v.id != id)
                    .cloned()
                    .collect();
                let next_default = if self.desktop.doubao_default_voice == id {
                    Some(PRESET_DOUBAO_VOICES[0].0.to_string())
                } else {
                    None
                };
                if let Some(ref nd) = next_default {
                    self.tts_voice_input
                        .update(cx, |s, cx| s.set_value(nd.clone(), window, cx));
                }
                let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
                    doubao_custom_voices: Some(next_custom),
                    doubao_default_voice: next_default,
                    ..Default::default()
                });
                self.settings_hint = Some("已删除自定义音色".to_string());
                cx.notify();
            }
            SettingsAction::SaveTtsSettings => {
                let key = self.tts_key_input.read(cx).value().trim().to_string();
                let voice = self.tts_voice_input.read(cx).value().trim().to_string();
                let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
                    doubao_api_key: Some(key),
                    doubao_default_voice: if voice.is_empty() { None } else { Some(voice) },
                    ..Default::default()
                });
                self.settings_hint = Some("已保存语音播报配置".to_string());
                cx.notify();
            }
        }
    }

    fn refresh_summary(&mut self) {
        let Some(name) = self.summary_user.clone() else {
            self.summary_record = None;
            self.summary_current_count = 0;
            return;
        };
        self.summary_error = None;
        match self.engine.get_ai_summary(&name, &self.summary_date) {
            Ok(resp) => {
                self.summary_record = resp.summary;
                self.summary_current_count = resp.current_count;
                self.summary_done_users = resp.done.into_iter().collect();
            }
            Err(e) => {
                self.summary_error = Some(format!("加载日报失败：{e}"));
            }
        }
    }

    fn shift_summary_date(&mut self, delta_days: i64) {
        if let Ok(d) = NaiveDate::parse_from_str(&self.summary_date, "%Y-%m-%d") {
            let next = d + ChronoDuration::days(delta_days);
            self.summary_date = next.format("%Y-%m-%d").to_string();
        }
        self.refresh_summary();
    }

    fn handle_summary_action(&mut self, action: SummaryAction, cx: &mut Context<Self>) {
        match action {
            SummaryAction::PrevDay => {
                self.shift_summary_date(-1);
                cx.notify();
            }
            SummaryAction::NextDay => {
                self.shift_summary_date(1);
                cx.notify();
            }
            SummaryAction::Today => {
                self.summary_date = today_str();
                self.refresh_summary();
                cx.notify();
            }
            SummaryAction::SelectUser(name) => {
                self.summary_user = Some(name);
                self.summary_ledger_filter = LedgerFilter::All;
                self.refresh_summary();
                cx.notify();
            }
            SummaryAction::SetLedgerFilter(f) => {
                self.summary_ledger_filter = f;
                cx.notify();
            }
            SummaryAction::ToggleRawMode(raw) => {
                self.summary_raw_mode = raw;
                cx.notify();
            }
            SummaryAction::CopyMarkdown(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.show_banner("已复制日报 Markdown", cx);
            }
            SummaryAction::OpenAiSettings => {
                self.settings_open = true;
                self.settings_tab = SettingsTab::Ai;
                self.ai_settings = self.engine.get_ai_settings().ok();
                cx.notify();
            }
            SummaryAction::Generate { force } => {
                let Some(name) = self.summary_user.clone() else {
                    return;
                };
                if self.summary_busy {
                    return;
                }
                self.summary_busy = true;
                self.summary_error = None;
                cx.notify();

                let engine = self.engine.clone();
                let date = self.summary_date.clone();
                cx.spawn(async move |this, cx| {
                    let req = GenerateSummaryReq {
                        name: name.clone(),
                        date: date.clone(),
                        force,
                    };
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            diting_core::runtime::tokio_handle()
                                .block_on(engine.generate_ai_summary(req))
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.summary_busy = false;
                        match res {
                            Ok(resp) => {
                                this.summary_record = Some(resp.summary);
                                this.summary_done_users.insert(name);
                            }
                            Err(e) => {
                                this.summary_error = Some(format!("生成日报失败：{e}"));
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }

    fn refresh_mine_initial(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Ok(resp) = self.engine.query_my_replies(MyRepliesQueryReq {
            limit: Some(80),
            ..Default::default()
        }) {
            if !resp.uid.is_empty() {
                self.mine_uid_input
                    .update(cx, |s, cx| s.set_value(resp.uid.clone(), window, cx));
            }
            self.apply_mine_resp(resp, false);
        }
    }

    fn refresh_mine(&mut self, cx: &mut Context<Self>) {
        let q = self.mine_search_input.read(cx).value().trim().to_string();
        let req = MyRepliesQueryReq {
            q: if q.is_empty() { None } else { Some(q) },
            to: self.mine_selected_target.clone(),
            limit: Some(80),
            ..Default::default()
        };
        if let Ok(resp) = self.engine.query_my_replies(req) {
            self.apply_mine_resp(resp, false);
        }
    }

    fn apply_mine_resp(&mut self, resp: diting_core::engine::my_sync::MyRepliesResp, append: bool) {
        if append {
            let mut seen: HashSet<String> = self.mine_items.iter().map(|i| i.key.clone()).collect();
            for it in resp.items {
                if seen.insert(it.key.clone()) {
                    self.mine_items.push(it);
                }
            }
        } else {
            self.mine_items = resp.items;
            if let Some(t) = resp.total {
                self.mine_total = t;
            }
            if let Some(m) = resp.matched {
                self.mine_matched = m;
            }
            if let Some(targets) = resp.targets {
                self.mine_targets = targets;
            }
            if resp.meta.is_some() {
                self.mine_meta = resp.meta;
            }
        }
        self.mine_has_more = resp.has_more;
        self.mine_sync = resp.sync;
    }

    fn handle_mine_action(&mut self, action: MineAction, cx: &mut Context<Self>) {
        match action {
            MineAction::Sync { full } => {
                let uid = self.mine_uid_input.read(cx).value().trim().to_string();
                let req = MySyncReq {
                    uid: if uid.is_empty() { None } else { Some(uid) },
                    full: Some(full),
                    cancel: Some(false),
                };
                match self.engine.sync_my_replies(req) {
                    Ok(resp) => {
                        self.mine_sync = resp.sync;
                        self.mine_uid_editing = false;
                    }
                    Err(e) => self.show_banner(format!("启动同步失败：{e}"), cx),
                }
                cx.notify();
            }
            MineAction::CancelSync => {
                let _ = self.engine.sync_my_replies(MySyncReq {
                    cancel: Some(true),
                    ..Default::default()
                });
                cx.notify();
            }
            MineAction::SelectTarget(target) => {
                self.mine_selected_target = target;
                self.mine_target_picker_open = false;
                self.mine_selected_key = None;
                self.refresh_mine(cx);
                cx.notify();
            }
            MineAction::SelectItem(key) => {
                self.mine_selected_key = Some(key);
                cx.notify();
            }
            MineAction::ToggleTargetPicker => {
                self.mine_target_picker_open = !self.mine_target_picker_open;
                cx.notify();
            }
            MineAction::ToggleUidEdit => {
                self.mine_uid_editing = !self.mine_uid_editing;
                cx.notify();
            }
            MineAction::LoadMore => {
                if self.mine_loading_more || !self.mine_has_more {
                    return;
                }
                let Some(last) = self.mine_items.last() else {
                    return;
                };
                self.mine_loading_more = true;
                let q = self.mine_search_input.read(cx).value().trim().to_string();
                let req = MyRepliesQueryReq {
                    q: if q.is_empty() { None } else { Some(q) },
                    to: self.mine_selected_target.clone(),
                    before: Some(last.time.clone()),
                    before_key: Some(last.key.clone()),
                    limit: Some(80),
                    ..Default::default()
                };
                if let Ok(resp) = self.engine.query_my_replies(req) {
                    self.apply_mine_resp(resp, true);
                }
                self.mine_loading_more = false;
                cx.notify();
            }
            MineAction::CopyText(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.show_banner("已复制到剪贴板", cx);
            }
            MineAction::OpenLink(url) => {
                let _ = open::that(&url);
            }
        }
    }

    fn apply_date_filter(&mut self, filter: Option<DateFilter>, cx: &mut Context<Self>) {
        self.date_picker_open = false;
        self.date_filter = filter.clone();
        match filter {
            None => {
                self.date_items = None;
            }
            Some(DateFilter::Single(d)) => {
                match self.engine.load_messages_by_date_range(&d, &d, 5000) {
                    Ok(items) => {
                        self.stock_dict.ingest(&items);
                        self.date_items = Some(items);
                    }
                    Err(e) => {
                        self.show_banner(format!("查询日期失败：{e}"), cx);
                        self.date_items = Some(Vec::new());
                    }
                }
            }
            Some(DateFilter::RecentDays(days)) => {
                let end_str = today_str();
                let start_str = NaiveDate::parse_from_str(&end_str, "%Y-%m-%d")
                    .map(|d| (d - ChronoDuration::days(i64::from(days.saturating_sub(1)))).format("%Y-%m-%d").to_string())
                    .unwrap_or_else(|_| end_str.clone());
                match self
                    .engine
                    .load_messages_by_date_range(&start_str, &end_str, 5000)
                {
                    Ok(items) => {
                        self.stock_dict.ingest(&items);
                        self.date_items = Some(items);
                    }
                    Err(e) => {
                        self.show_banner(format!("查询近 {days} 天失败：{e}"), cx);
                        self.date_items = Some(Vec::new());
                    }
                }
            }
        }
        self.feed_unread = 0;
        if self.date_items.is_none() && self.search_results.is_none() {
            let expected = self.current_filter_scope();
            let mismatch = self.scoped_feed.as_ref().map(|s| &s.scope) != expected.as_ref();
            if mismatch {
                self.activate_scope(expected, cx);
                cx.notify();
                return;
            }
        }
        self.rebuild_rows();
        cx.notify();
    }

    fn shift_date_filter(&mut self, delta_days: i64, cx: &mut Context<Self>) {
        let base_str = match &self.date_filter {
            Some(DateFilter::Single(d)) => d.clone(),
            _ => today_str(),
        };
        if let Ok(d) = NaiveDate::parse_from_str(&base_str, "%Y-%m-%d") {
            let next = (d + ChronoDuration::days(delta_days))
                .format("%Y-%m-%d")
                .to_string();
            self.apply_date_filter(Some(DateFilter::Single(next)), cx);
        }
    }

    fn handle_date_picker_action(&mut self, action: DatePickerAction, cx: &mut Context<Self>) {
        match action {
            DatePickerAction::Close => {
                self.date_picker_open = false;
                cx.notify();
            }
            DatePickerAction::ClearToLive => {
                self.apply_date_filter(None, cx);
            }
            DatePickerAction::SelectSingle(d) => {
                self.apply_date_filter(Some(DateFilter::Single(d)), cx);
            }
            DatePickerAction::SelectOffsetDays(offset) => {
                if let Ok(today) = NaiveDate::parse_from_str(&today_str(), "%Y-%m-%d") {
                    let target = (today + ChronoDuration::days(offset))
                        .format("%Y-%m-%d")
                        .to_string();
                    self.apply_date_filter(Some(DateFilter::Single(target)), cx);
                }
            }
            DatePickerAction::SelectRecentDays(days) => {
                self.apply_date_filter(Some(DateFilter::RecentDays(days)), cx);
            }
        }
    }

    fn patch_user(&mut self, patch: ManageUserPatch, cx: &mut Context<Self>) {
        let req = ManageConfigReq {
            action: "update_all".to_string(),
            users: Some(vec![patch]),
            ..Default::default()
        };
        if let Err(err) = self.engine.manage_config(req) {
            self.settings_hint = Some(format!("保存用户配置失败：{err}"));
        }
        cx.notify();
    }
}

impl Render for DitingApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = DitingPalette::for_mode(self.prefs.theme, window);
        let entity = cx.entity().clone();

        // 顶部融合标题栏
        let search_info = self.search_results.as_ref().map(|r| {
            let eng = self.search_engine.as_deref().unwrap_or("");
            format!("{} 条 ({eng})", r.len())
        });
        let e_top = entity.clone();
        let title_bar = render_title_bar(
            TopBarProps {
                active_view: self.prefs.view,
                status: &self.status,
                search_input: &self.search_input,
                search_active: !self.search_query.trim().is_empty(),
                search_info,
                kind_off: &self.kind_off,
                date_label: self.date_filter.as_ref().map(|f| f.chip_label()),
                show_market: self.prefs.show_market,
                sound_enabled: self.desktop.sound_enabled,
                dense: self.prefs.dense,
                default_expanded: self.prefs.default_expanded,
                ui_zoom: self.prefs.ui_zoom,
                ui_font_size: self.prefs.ui_font_size,
                body_font_size: self.prefs.body_font_size,
                display_panel_open: self.font_panel_open,
                always_on_top: self.desktop.always_on_top,
                is_maximized: window.is_maximized(),
                palette: &palette,
            },
            move |action, window, cx| {
                e_top.update(cx, |this, cx| this.handle_top_action(action, window, cx));
            },
        );

        // 左侧边栏
        let e_side = entity.clone();
        let sidebar = render_sidebar(
            SidebarProps {
                rail: self.prefs.rail,
                ui_zoom: self.prefs.ui_zoom,
                ui_font_size: self.prefs.ui_font_size,
                users: &self.users,
                groups: &self.groups,
                filter: &self.prefs.filter,
                group_fold: &self.group_fold,
                user_counts: &self.user_counts,
                avatars: &self.avatars,
                total_visible: self.total_visible,
                palette: &palette,
            },
            move |action, _window, cx| {
                e_side.update(cx, |this, cx| this.handle_sidebar_action(action, cx));
            },
        );

        // 虚拟滚动动态流
        self.visible_top.borrow_mut().begin_frame();
        let e_feed = entity.clone();
        let tracker_row = self.visible_top.clone();
        let feed_area: AnyElement = if self.rows.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(palette.ink_3)
                .child(if self.search_results.is_some() {
                    "没有匹配的动态"
                } else {
                    "暂无动态"
                })
                .into_any_element()
        } else {
            list(self.list_state.clone(), move |ix, window, cx| {
                let p_row = DitingPalette::for_mode(e_feed.read(cx).prefs.theme, window);
                let row_opt = e_feed.read(cx).rows.get(ix).cloned();
                let Some(row) = row_opt else {
                    return div().into_any_element();
                };
                let dense = e_feed.read(cx).prefs.dense;
                let zoom_pct = e_feed.read(cx).prefs.ui_zoom;
                let ui_font_size = e_feed.read(cx).prefs.ui_font_size;
                let body_font_size = e_feed.read(cx).prefs.body_font_size;
                let kw = e_feed.read(cx).search_query.clone();
                let e_img = e_feed.clone();
                let e_act = e_feed.clone();
                let tr = tracker_row.clone();

                let view_ref = e_feed.read(cx);
                let weak = e_img.downgrade();
                let row_el = render_feed_row(
                    &row,
                    dense,
                    zoom_pct,
                    ui_font_size,
                    body_font_size,
                    &kw,
                    &view_ref.stock_dict,
                    &|url| e_img.read(cx).resolve_or_schedule_image(url, weak.clone(), cx),
                    &p_row,
                    move |action, _w, cx| {
                        e_act.update(cx, |this, cx| this.handle_feed_action(action, cx));
                    },
                );

                div()
                    .relative()
                    .w_full()
                    .child(row_el)
                    .child(
                        canvas(
                            move |bounds, _w, _cx| {
                                tr.borrow_mut().record_row(ix, bounds);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .into_any_element()
            })
            .flex_1()
            .w_full()
            .h_full()
            .into_any_element()
        };

        // 主界面容器 + 键盘事件（Esc / 灯箱左右键）
        let e_key = entity.clone();
        let e_mkt_hide = entity.clone();
        let mut root = div()
            .relative()
            .v_flex()
            .size_full()
            .bg(palette.canvas)
            .text_color(palette.ink)
            .on_key_down(move |ev, _window, cx| {
                let key = ev.keystroke.key.as_str();
                e_key.update(cx, |this, cx| {
                    if key == "escape" {
                        if this.lightbox.is_some() {
                            this.lightbox = None;
                            cx.notify();
                        } else if this.font_panel_open {
                            this.font_panel_open = false;
                            cx.notify();
                        } else if this.date_picker_open {
                            this.date_picker_open = false;
                            cx.notify();
                        } else if this.settings_open {
                            this.settings_open = false;
                            cx.notify();
                        }
                    } else if this.lightbox.is_some() {
                        if key == "left" {
                            if let Some(lb) = &mut this.lightbox {
                                lb.prev();
                                cx.notify();
                            }
                        } else if key == "right" {
                            if let Some(lb) = &mut this.lightbox {
                                lb.next();
                                cx.notify();
                            }
                        }
                    }
                });
            })
            .child(title_bar)
            .when(self.prefs.show_market, |el| {
                el.child(render_market_strip(
                    self.market.as_ref(),
                    &palette,
                    move |window, cx| {
                        e_mkt_hide.update(cx, |this, cx| {
                            this.handle_top_action(TopBarAction::ToggleMarket, window, cx);
                        });
                    },
                ))
            })
            .child(match self.prefs.view {
                AppView::Feed => {
                    let logical_top = self.list_state.logical_scroll_top();
                    let effective_top_ix = self
                        .visible_top
                        .borrow()
                        .effective_top_ix(self.rows_epoch, logical_top);
                    let sticky_info = resolve_sticky_date(&self.rows, effective_top_ix);
                    let is_single_history =
                        matches!(self.date_filter, Some(DateFilter::Single(_)));
                    let show_sticky_bar = !is_single_history && sticky_info.is_some();

                    h_flex()
                        .flex_1()
                        .w_full()
                        .min_h_0()
                        .px(px(10.0))
                        .pb(px(10.0))
                        .gap(px(8.0))
                        .child(sidebar)
                        .child(
                            v_flex()
                                .flex_1()
                                .h_full()
                                .min_w_0()
                                .rounded(px(10.0))
                                .bg(if self.prefs.dense {
                                    palette.card
                                } else {
                                    palette.bg
                                })
                                .border_1()
                                .border_color(palette.line)
                                .shadow_xs()
                                .overflow_hidden()
                                .when_some(self.date_filter.clone(), |col, df| {
                                    let e_prev = entity.clone();
                                    let e_next = entity.clone();
                                    let e_live = entity.clone();
                                    let e_jump = entity.clone();
                                    let e_fold = entity.clone();
                                    let count: usize = self
                                        .rows
                                        .iter()
                                        .filter_map(|r| match r {
                                            FeedRow::DateHeader { count, .. } => Some(*count),
                                            _ => None,
                                        })
                                        .sum();
                                    let desc = match &df {
                                        DateFilter::Single(d) => {
                                            format!("{d} {} · {count} 条", weekday_of(d))
                                        }
                                        DateFilter::RecentDays(n) => {
                                            format!("最近 {n} 天 · {count} 条")
                                        }
                                    };
                                    let single_day_info = match &df {
                                        DateFilter::Single(_) => sticky_info.clone(),
                                        DateFilter::RecentDays(_) => None,
                                    };
                                    col.child(
                                        h_flex()
                                            .w_full()
                                            .px_4()
                                            .py_1p5()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .bg(palette.accent_soft)
                                            .border_b_1()
                                            .border_color(palette.line)
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(palette.accent)
                                                    .child(format!("历史查看：{desc}")),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .items_center()
                                                    .flex_shrink_0()
                                                    .when_some(single_day_info, |r, s_info| {
                                                        let d_jump = s_info.date.clone();
                                                        let d_fold = s_info.date.clone();
                                                        let folded = s_info.collapsed;
                                                        r.child(
                                                            div()
                                                                .id("hist-day-start")
                                                                .px_2()
                                                                .py_0p5()
                                                                .rounded_sm()
                                                                .bg(palette.card)
                                                                .text_xs()
                                                                .text_color(palette.ink)
                                                                .cursor_pointer()
                                                                .hover(|s| s.bg(palette.hover))
                                                                .on_click(move |_, _w, cx| {
                                                                    let d = d_jump.clone();
                                                                    e_jump.update(cx, |this, cx| {
                                                                        this.jump_to_date_start(
                                                                            d, cx,
                                                                        );
                                                                    });
                                                                })
                                                                .child("↑ 当天开始"),
                                                        )
                                                        .child(
                                                            div()
                                                                .id("hist-day-toggle")
                                                                .px_2()
                                                                .py_0p5()
                                                                .rounded_sm()
                                                                .bg(palette.card)
                                                                .text_xs()
                                                                .text_color(if folded {
                                                                    palette.accent
                                                                } else {
                                                                    palette.ink
                                                                })
                                                                .cursor_pointer()
                                                                .hover(|s| s.bg(palette.hover))
                                                                .on_click(move |_, _w, cx| {
                                                                    let d = d_fold.clone();
                                                                    e_fold.update(cx, |this, cx| {
                                                                        this.handle_feed_action(
                                                                            FeedCardAction::ToggleDate(d),
                                                                            cx,
                                                                        );
                                                                    });
                                                                })
                                                                .child(if folded {
                                                                    "展开"
                                                                } else {
                                                                    "折叠"
                                                                }),
                                                        )
                                                    })
                                                    .when(matches!(df, DateFilter::Single(_)), |r| {
                                                        r.child(
                                                            div()
                                                                .id("hist-prev-day")
                                                                .px_2()
                                                                .py_0p5()
                                                                .rounded_sm()
                                                                .bg(palette.card)
                                                                .text_xs()
                                                                .text_color(palette.ink)
                                                                .cursor_pointer()
                                                                .hover(|s| s.bg(palette.hover))
                                                                .on_click(move |_, _w, cx| {
                                                                    e_prev.update(cx, |this, cx| {
                                                                        this.shift_date_filter(
                                                                            -1, cx,
                                                                        )
                                                                    });
                                                                })
                                                                .child("‹ 前一天"),
                                                        )
                                                        .child(
                                                            div()
                                                                .id("hist-next-day")
                                                                .px_2()
                                                                .py_0p5()
                                                                .rounded_sm()
                                                                .bg(palette.card)
                                                                .text_xs()
                                                                .text_color(palette.ink)
                                                                .cursor_pointer()
                                                                .hover(|s| s.bg(palette.hover))
                                                                .on_click(move |_, _w, cx| {
                                                                    e_next.update(cx, |this, cx| {
                                                                        this.shift_date_filter(
                                                                            1, cx,
                                                                        )
                                                                    });
                                                                })
                                                                .child("后一天 ›"),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .id("hist-back-live")
                                                            .px_2()
                                                            .py_0p5()
                                                            .rounded_sm()
                                                            .bg(palette.accent)
                                                            .text_xs()
                                                            .text_color(rgb(0xffffff))
                                                            .cursor_pointer()
                                                            .on_click(move |_, _w, cx| {
                                                                e_live.update(cx, |this, cx| {
                                                                    this.apply_date_filter(
                                                                        None, cx,
                                                                    )
                                                                });
                                                            })
                                                            .child("返回实时流"),
                                                    ),
                                            ),
                                    )
                                })
                                .when(show_sticky_bar, |col| {
                                    let Some(info) = sticky_info.as_ref() else {
                                        return col;
                                    };
                                    let e_sticky = entity.clone();
                                    col.child(render_sticky_date_bar(
                                        info,
                                        self.prefs.dense,
                                        self.prefs.ui_zoom,
                                        self.prefs.ui_font_size,
                                        &palette,
                                        move |action, _w, cx| {
                                            e_sticky.update(cx, |this, cx| {
                                                this.handle_sticky_date_action(action, cx);
                                            });
                                        },
                                    ))
                                })
                                .child(
                                    div()
                                        .relative()
                                        .flex_1()
                                        .w_full()
                                        .min_h_0()
                                        .child(feed_area)
                                        .when(!self.rows.is_empty(), |el| {
                                            let tracker_obs = self.visible_top.clone();
                                            let list_obs = self.list_state.clone();
                                            let e_obs = entity.clone();
                                            let rendered_sticky = sticky_info.clone();
                                            let obs_epoch = self.rows_epoch;
                                            el.child(
                                                canvas(
                                                    move |_bounds, window, cx| {
                                                        let vp = list_obs.viewport_bounds();
                                                        let post_logical =
                                                            list_obs.logical_scroll_top();
                                                        let Some(actual_top_ix) =
                                                            tracker_obs.borrow_mut().finish_frame(
                                                                vp.top(),
                                                                vp.bottom(),
                                                                obs_epoch,
                                                                post_logical,
                                                            )
                                                        else {
                                                            return;
                                                        };
                                                        let actual_sticky = resolve_sticky_date(
                                                            &e_obs.read(cx).rows,
                                                            actual_top_ix,
                                                        );
                                                        if actual_sticky != rendered_sticky {
                                                            let e_next = e_obs.clone();
                                                            window.on_next_frame(
                                                                move |_window, cx| {
                                                                    e_next.update(cx, |_, cx| {
                                                                        cx.notify()
                                                                    });
                                                                },
                                                            );
                                                        }
                                                    },
                                                    |_, _, _, _| {},
                                                )
                                                .absolute()
                                                .size_0(),
                                            )
                                        })
                                        .when(!self.rows.is_empty(), |el| {
                                            el.child(
                                                Scrollbar::vertical(&self.scrollbar_handle)
                                                    .mode(ScrollbarMode::Always),
                                            )
                                        })
                                        .when(!self.rows.is_empty(), |el| {
                                            let e_bot = entity.clone();
                                            let unread = self.feed_unread;
                                            el.child(
                                                div()
                                                    .id("btn-scroll-bottom")
                                                    .absolute()
                                                    .bottom_4()
                                                    .right(px(24.0))
                                                    .px_3()
                                                    .py_1p5()
                                                    .rounded_full()
                                                    .cursor_pointer()
                                                    .border_1()
                                                    .border_color(if unread > 0 {
                                                        palette.accent
                                                    } else {
                                                        palette.line_strong
                                                    })
                                                    .bg(if unread > 0 {
                                                        palette.accent
                                                    } else {
                                                        palette.card
                                                    })
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if unread > 0 {
                                                        rgb(0xffffff).into()
                                                    } else {
                                                        palette.ink_2
                                                    })
                                                    .hover(|s| {
                                                        s.bg(if unread > 0 {
                                                            palette.accent.opacity(0.9)
                                                        } else {
                                                            palette.hover
                                                        })
                                                    })
                                                    .on_click(move |_, _w, cx| {
                                                        e_bot.update(cx, |this, cx| {
                                                            this.scroll_to_bottom(cx)
                                                        });
                                                    })
                                                    .child(if unread > 0 {
                                                        format!("↓ {unread} 条新动态")
                                                    } else {
                                                        "↓ 最新".to_string()
                                                    }),
                                            )
                                        }),
                                ),
                        )
                        .into_any_element()
                }
                AppView::Summary => {
                    let e_sum = entity.clone();
                    div()
                        .flex_1()
                        .w_full()
                        .min_h_0()
                        .px(px(10.0))
                        .pb(px(10.0))
                        .child(
                            div()
                                .size_full()
                                .rounded(px(10.0))
                                .bg(palette.bg)
                                .border_1()
                                .border_color(palette.line)
                                .shadow_xs()
                                .overflow_hidden()
                                .child(render_summary_view(
                                    SummaryViewProps {
                                        date: &self.summary_date,
                                        selected_user: self.summary_user.as_deref(),
                                        users: &self.users,
                                        avatars: &self.avatars,
                                        done_users: &self.summary_done_users,
                                        current_count: self.summary_current_count,
                                        summary: self.summary_record.as_ref(),
                                        busy: self.summary_busy,
                                        error: self.summary_error.as_deref(),
                                        ledger_filter: self.summary_ledger_filter,
                                        raw_mode: self.summary_raw_mode,
                                        zoom_pct: self.prefs.ui_zoom,
                                        ui_font_size: self.prefs.ui_font_size,
                                        body_font_size: self.prefs.body_font_size,
                                        palette: &palette,
                                    },
                                    move |action, _w, cx| {
                                        e_sum.update(cx, |this, cx| {
                                            this.handle_summary_action(action, cx)
                                        });
                                    },
                                )),
                        )
                        .into_any_element()
                }
                AppView::Mine => {
                    let e_mine = entity.clone();
                    let uid_text = self.mine_uid_input.read(cx).value().to_string();
                    div()
                        .flex_1()
                        .w_full()
                        .min_h_0()
                        .px(px(10.0))
                        .pb(px(10.0))
                        .child(
                            div()
                                .size_full()
                                .rounded(px(10.0))
                                .bg(palette.bg)
                                .border_1()
                                .border_color(palette.line)
                                .shadow_xs()
                                .overflow_hidden()
                                .child(render_mine_view(
                                    MineViewProps {
                                        uid_input: &self.mine_uid_input,
                                        uid_text: &uid_text,
                                        uid_editing: self.mine_uid_editing,
                                        search_input: &self.mine_search_input,
                                        items: &self.mine_items,
                                        selected_key: self.mine_selected_key.as_deref(),
                                        total: self.mine_total,
                                        matched: self.mine_matched,
                                        has_more: self.mine_has_more,
                                        loading_more: self.mine_loading_more,
                                        targets: &self.mine_targets,
                                        selected_target: self.mine_selected_target.as_deref(),
                                        target_picker_open: self.mine_target_picker_open,
                                        meta: self.mine_meta.as_ref(),
                                        sync_state: &self.mine_sync,
                                        zoom_pct: self.prefs.ui_zoom,
                                        ui_font_size: self.prefs.ui_font_size,
                                        body_font_size: self.prefs.body_font_size,
                                        palette: &palette,
                                    },
                                    move |action, _w, cx| {
                                        e_mine.update(cx, |this, cx| {
                                            this.handle_mine_action(action, cx)
                                        });
                                    },
                                )),
                        )
                        .into_any_element()
                }
            });

        // 底部轻提示横幅（避开右下角「↓ 最新」悬浮按钮）
        if let Some(msg) = &self.toast_banner {
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(56.0))
                    .right_5()
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .bg(palette.ink)
                    .text_color(palette.card)
                    .text_xs()
                    .child(msg.clone()),
            );
        }

        // 顶栏「显示与排版」统一收纳浮层（紧凑/展开、字号缩放、三段主题、危险清空）
        if self.font_panel_open {
            let pop_scale = ui_scale(self.prefs.ui_zoom, self.prefs.ui_font_size);
            let top_offset = px((50.0 * pop_scale).clamp(44.0, 62.0) + 2.0);
            let card_w = px((264.0 * pop_scale.clamp(0.95, 1.35)).round());
            let e_close = entity.clone();
            let e_dense = entity.clone();
            let e_exp = entity.clone();
            let e_uf_dec = entity.clone();
            let e_uf_inc = entity.clone();
            let e_bf_dec = entity.clone();
            let e_bf_inc = entity.clone();
            let e_zm_dec = entity.clone();
            let e_zm_inc = entity.clone();
            let e_rst = entity.clone();
            let e_th_sys = entity.clone();
            let e_th_light = entity.clone();
            let e_th_dark = entity.clone();
            let e_clear = entity.clone();
            let cur_ui = self.prefs.ui_font_size;
            let cur_body = self.prefs.body_font_size;
            let cur_zoom = self.prefs.ui_zoom;
            let cur_dense = self.prefs.dense;
            let cur_exp = self.prefs.default_expanded;
            let cur_theme = self.prefs.theme;

            let make_switch_row = |id: &'static str,
                                   icon: IconName,
                                   label: &'static str,
                                   checked: bool,
                                   cb: Box<dyn Fn(&mut Window, &mut App) + 'static>| {
                h_flex()
                    .id(id)
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(palette.hover))
                    .on_click(move |_, w, cx| cb(w, cx))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                svg()
                                    .path(icon.path())
                                    .size(px(14.0))
                                    .text_color(palette.ink_2),
                            )
                            .child(div().text_xs().text_color(palette.ink).child(label)),
                    )
                    .child(
                        div()
                            .w(px(30.0))
                            .h(px(17.0))
                            .p(px(2.0))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .when(checked, |d| d.justify_end().bg(palette.accent))
                            .when(!checked, |d| d.justify_start().bg(palette.line_strong))
                            .child(
                                div()
                                    .w(px(13.0))
                                    .h(px(13.0))
                                    .rounded_full()
                                    .bg(rgb(0xffffff)),
                            ),
                    )
            };

            let make_pop_row = |id_dec: &'static str,
                                id_inc: &'static str,
                                label: &'static str,
                                val: String,
                                on_dec: Box<dyn Fn(&mut Window, &mut App) + 'static>,
                                on_inc: Box<dyn Fn(&mut Window, &mut App) + 'static>| {
                h_flex()
                    .w_full()
                    .px(px(8.0))
                    .py(px(3.0))
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(div().text_xs().text_color(palette.ink).child(label))
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id(id_dec)
                                    .w(px(24.0))
                                    .h(px(24.0))
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(palette.line)
                                    .bg(palette.bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(palette.ink)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(palette.hover).border_color(palette.line_strong))
                                    .on_click(move |_, w, cx| on_dec(w, cx))
                                    .child("−"),
                            )
                            .child(
                                div()
                                    .w(px(46.0))
                                    .text_center()
                                    .font_family("JetBrains Mono")
                                    .text_xs()
                                    .text_color(palette.ink_2)
                                    .child(val),
                            )
                            .child(
                                div()
                                    .id(id_inc)
                                    .w(px(24.0))
                                    .h(px(24.0))
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(palette.line)
                                    .bg(palette.bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(palette.ink)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(palette.hover).border_color(palette.line_strong))
                                    .on_click(move |_, w, cx| on_inc(w, cx))
                                    .child("+"),
                            ),
                    )
            };

            let make_theme_seg = |id: &'static str,
                                  label: &'static str,
                                  active: bool,
                                  cb: Box<dyn Fn(&mut Window, &mut App) + 'static>| {
                div()
                    .id(id)
                    .flex_1()
                    .h(px(26.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .cursor_pointer()
                    .bg(if active {
                        palette.card
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .when(active, |d| d.shadow_xs())
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if active { palette.ink } else { palette.ink_2 })
                    .hover(move |s| {
                        if active {
                            s.bg(palette.card)
                        } else {
                            s.bg(palette.hover).text_color(palette.ink)
                        }
                    })
                    .on_click(move |_, w, cx| cb(w, cx))
                    .child(label)
            };

            root = root.child(
                div()
                    .id("font-panel-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(MouseButton::Left, move |_, _w, cx| {
                        e_close.update(cx, |this, cx| {
                            this.font_panel_open = false;
                            cx.notify();
                        });
                    })
                    .child(
                        v_flex()
                            .id("font-panel-card")
                            .absolute()
                            .top(top_offset)
                            .right(px(116.0))
                            .w(card_w)
                            .p(px(8.0))
                            .gap(px(4.0))
                            .rounded(px(11.0))
                            .bg(palette.card)
                            .border_1()
                            .border_color(palette.line_strong)
                            .shadow_lg()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .child(
                                div()
                                    .px(px(8.0))
                                    .pt(px(2.0))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(palette.ink_3)
                                    .child("阅读排版"),
                            )
                            .child(make_switch_row(
                                "pop-toggle-dense",
                                IconName::LayoutList,
                                "紧凑模式",
                                cur_dense,
                                Box::new(move |w, cx| {
                                    e_dense.update(cx, |this, cx| {
                                        this.handle_top_action(TopBarAction::ToggleDense, w, cx);
                                    });
                                }),
                            ))
                            .child(make_switch_row(
                                "pop-toggle-expanded",
                                IconName::UnfoldVertical,
                                "默认展开全文",
                                cur_exp,
                                Box::new(move |w, cx| {
                                    e_exp.update(cx, |this, cx| {
                                        this.handle_top_action(
                                            TopBarAction::ToggleDefaultExpanded,
                                            w,
                                            cx,
                                        );
                                    });
                                }),
                            ))
                            .child(div().h(px(1.0)).mx(px(4.0)).my(px(4.0)).bg(palette.line))
                            .child(
                                h_flex()
                                    .w_full()
                                    .px(px(8.0))
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(palette.ink_3)
                                            .child("字号与缩放"),
                                    )
                                    .child(
                                        div()
                                            .id("pop-reset-typo")
                                            .text_size(px(11.5))
                                            .text_color(palette.accent)
                                            .cursor_pointer()
                                            .hover(|s| s.opacity(0.8))
                                            .on_click(move |_, w, cx| {
                                                e_rst.update(cx, |this, cx| {
                                                    this.reset_typography(w, cx);
                                                });
                                            })
                                            .child("恢复默认"),
                                    ),
                            )
                            .child(make_pop_row(
                                "pop-ui-dec",
                                "pop-ui-inc",
                                "UI 字体",
                                format!("{cur_ui}px"),
                                Box::new(move |w, cx| {
                                    e_uf_dec.update(cx, |this, cx| {
                                        this.set_ui_font_size(
                                            this.prefs.ui_font_size.saturating_sub(1),
                                            w,
                                            cx,
                                        );
                                    });
                                }),
                                Box::new(move |w, cx| {
                                    e_uf_inc.update(cx, |this, cx| {
                                        this.set_ui_font_size(
                                            this.prefs.ui_font_size.saturating_add(1),
                                            w,
                                            cx,
                                        );
                                    });
                                }),
                            ))
                            .child(make_pop_row(
                                "pop-body-dec",
                                "pop-body-inc",
                                "正文文字",
                                format!("{cur_body}px"),
                                Box::new(move |w, cx| {
                                    e_bf_dec.update(cx, |this, cx| {
                                        this.set_body_font_size(
                                            this.prefs.body_font_size.saturating_sub(1),
                                            w,
                                            cx,
                                        );
                                    });
                                }),
                                Box::new(move |w, cx| {
                                    e_bf_inc.update(cx, |this, cx| {
                                        this.set_body_font_size(
                                            this.prefs.body_font_size.saturating_add(1),
                                            w,
                                            cx,
                                        );
                                    });
                                }),
                            ))
                            .child(make_pop_row(
                                "pop-zoom-dec",
                                "pop-zoom-inc",
                                "整体缩放",
                                format!("{cur_zoom}%"),
                                Box::new(move |w, cx| {
                                    e_zm_dec.update(cx, |this, cx| {
                                        this.set_zoom(
                                            this.prefs.ui_zoom.saturating_sub(UI_ZOOM_STEP),
                                            w,
                                            cx,
                                        );
                                    });
                                }),
                                Box::new(move |w, cx| {
                                    e_zm_inc.update(cx, |this, cx| {
                                        this.set_zoom(
                                            this.prefs.ui_zoom.saturating_add(UI_ZOOM_STEP),
                                            w,
                                            cx,
                                        );
                                    });
                                }),
                            ))
                            .child(div().h(px(1.0)).mx(px(4.0)).my(px(4.0)).bg(palette.line))
                            .child(
                                div()
                                    .px(px(8.0))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(palette.ink_3)
                                    .child("外观主题"),
                            )
                            .child(
                                h_flex()
                                    .mx(px(4.0))
                                    .my(px(2.0))
                                    .p(px(2.0))
                                    .gap(px(2.0))
                                    .rounded(px(8.0))
                                    .bg(palette.bg)
                                    .border_1()
                                    .border_color(palette.line)
                                    .child(make_theme_seg(
                                        "pop-theme-sys",
                                        "跟随系统",
                                        cur_theme == ThemeMode::System,
                                        Box::new(move |w, cx| {
                                            e_th_sys.update(cx, |this, cx| {
                                                this.handle_top_action(
                                                    TopBarAction::SetTheme(ThemeMode::System),
                                                    w,
                                                    cx,
                                                );
                                            });
                                        }),
                                    ))
                                    .child(make_theme_seg(
                                        "pop-theme-light",
                                        "浅色",
                                        cur_theme == ThemeMode::Light,
                                        Box::new(move |w, cx| {
                                            e_th_light.update(cx, |this, cx| {
                                                this.handle_top_action(
                                                    TopBarAction::SetTheme(ThemeMode::Light),
                                                    w,
                                                    cx,
                                                );
                                            });
                                        }),
                                    ))
                                    .child(make_theme_seg(
                                        "pop-theme-dark",
                                        "深色",
                                        cur_theme == ThemeMode::Dark,
                                        Box::new(move |w, cx| {
                                            e_th_dark.update(cx, |this, cx| {
                                                this.handle_top_action(
                                                    TopBarAction::SetTheme(ThemeMode::Dark),
                                                    w,
                                                    cx,
                                                );
                                            });
                                        }),
                                    )),
                            )
                            .child(div().h(px(1.0)).mx(px(4.0)).my(px(4.0)).bg(palette.line))
                            .child(
                                h_flex()
                                    .id("pop-clear-feed")
                                    .w_full()
                                    .px(px(8.0))
                                    .py(px(7.0))
                                    .gap(px(8.0))
                                    .rounded(px(7.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(palette.danger_soft))
                                    .on_click(move |_, w, cx| {
                                        e_clear.update(cx, |this, cx| {
                                            this.font_panel_open = false;
                                            this.handle_top_action(TopBarAction::ClearFeed, w, cx);
                                        });
                                    })
                                    .child(
                                        svg()
                                            .path(IconName::Trash.path())
                                            .size(px(14.0))
                                            .text_color(palette.danger),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(palette.danger)
                                            .child("清空当前列表"),
                                    ),
                            ),
                    ),
            );
        }

        // 历史日期选择弹窗遮罩
        if self.date_picker_open {
            let e_dp = entity.clone();
            root = root.child(render_date_picker_modal(
                DatePickerProps {
                    current: self.date_filter.as_ref(),
                    dates: &self.available_dates,
                    palette: &palette,
                },
                move |action, _w, cx| {
                    e_dp.update(cx, |this, cx| this.handle_date_picker_action(action, cx));
                },
            ));
        }

        // 设置弹窗遮罩
        if self.settings_open {
            let e_set = entity.clone();
            root = root.child(render_settings_modal(
                SettingsProps {
                    tab: self.settings_tab,
                    users: &self.users,
                    groups: &self.groups,
                    config: &self.config,
                    desktop: &self.desktop,
                    ui_zoom: self.prefs.ui_zoom,
                    ui_font_size: self.prefs.ui_font_size,
                    body_font_size: self.prefs.body_font_size,
                    add_uid_input: &self.add_uid_input,
                    add_name_input: &self.add_name_input,
                    add_source: self.add_source,
                    probe_busy: self.probe_busy,
                    avatars: &self.avatars,
                    avatar_refresh_busy: self.avatar_refresh_busy,
                    new_group_input: &self.new_group_input,
                    proxy_input: &self.proxy_input,
                    ai_settings: self.ai_settings.as_ref(),
                    ai_name_input: &self.ai_name_input,
                    ai_url_input: &self.ai_url_input,
                    ai_model_input: &self.ai_model_input,
                    ai_key_input: &self.ai_key_input,
                    ai_prompt_input: &self.ai_prompt_input,
                    ai_thinking: &self.ai_thinking,
                    ai_busy: self.ai_busy,
                    tts_key_input: &self.tts_key_input,
                    tts_voice_input: &self.tts_voice_input,
                    new_voice_label_input: &self.new_voice_label_input,
                    new_voice_id_input: &self.new_voice_id_input,
                    status_hint: self.settings_hint.as_deref(),
                    palette: &palette,
                },
                move |action, window, cx| {
                    e_set.update(cx, |this, cx| this.handle_settings_action(action, window, cx));
                },
            ));
        }

        // 全屏图片灯箱遮罩
        if let Some(lb) = &self.lightbox {
            let weak = entity.downgrade();
            let local_path = lb
                .current_url()
                .and_then(|u| self.resolve_or_schedule_image(u, weak.clone(), cx));
            let e_lb = entity.clone();
            root = root.child(render_lightbox(lb, local_path, move |action, _w, cx| {
                e_lb.update(cx, |this, cx| this.handle_lightbox_action(action, cx));
            }));
        }

        root
    }
}
