//! 监控核心引擎与统一事件总线。
//!
//! 职责：
//! - 统一编排 `Database`、`StateStore`、`HttpClient`、`MarketFeed`、`ImagePrefetcher`、`TtsManager` 与轮询调度；
//! - 通过 `tokio::sync::broadcast::Sender<EngineEvent>` 解耦 Tauri 壳层与 M2 局域网服务（不直接持有 `AppHandle`）；
//! - 启停通过 `CancellationToken` + 顺序等待旧任务彻底杜绝重复推送竞态；
//! - 完整支持 `--mock` 全离线模式与真实便携模式。

pub mod mock;
pub mod my_sync;
pub mod scheduler;
pub mod sound;
pub mod summary;
pub mod tts;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use chrono::Local;
use tokio::sync::{broadcast, Semaphore};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::config::{
    app_config, apply_desktop_settings_patch, apply_manage_config, list_groups, list_users,
    load_desktop_settings, load_raw_config, manage_config, save_desktop_settings, save_raw_config,
};
use crate::crawler::avatars::{
    fetch_user_avatar, is_avatar_stale, remove_cached_avatar_by_skey, scan_cached_avatars,
    AVATAR_REFRESH_TTL_SECS,
};
use crate::crawler::guba::probe_guba_user;
use crate::crawler::images::{
    fetch_or_get_image, guess_content_type, image_cache_path, image_url_ok, ImagePrefetcher,
    ProtocolImageData, ProtocolImageError,
};
use crate::crawler::market::MarketFeed;
use crate::crawler::ths::resolve_ths_user;
use crate::crawler::{random_delay_ms, HttpClient};
use crate::db::Database;
use crate::engine::mock::{
    build_initial_mock_items, default_mock_config, ensure_mock_avatars, ensure_mock_images,
    probe_mock_user, run_mock_poll_loop, spawn_mock_market_loop,
};
use crate::engine::my_sync::{
    MyRepliesQueryReq, MyRepliesResp, MySyncManager, MySyncReq, MySyncResp, MySyncState,
};
use crate::engine::scheduler::{process_emit, run_live_loop, EmitDecision, MAX_ROWS};
use crate::engine::summary::{
    AiService, AiSettingsResp, GenerateSummaryReq, GenerateSummaryResp, GetSummaryResp,
    SaveAiSettingsReq, TestAiReq, TestAiResp,
};
use crate::engine::tts::{TtsEngineConfig, TtsManager};
use crate::error::{AppError, AppResult};
use crate::models::{
    AppConfig, AppInfoResp, ConfigEventPayload, DesktopSettings, DesktopSettingsPatch,
    FocusItemPayload, LoadOlderResp, ManageConfigReq, ManageConfigResp, MarketPayload,
    MessageEntry, ProbeUserResp, RawConfigFile, RawItem, SearchReq, SearchResp, SnapshotPayload,
    StatusPayload, UserConfig, UserSource,
};
use crate::paths::DataPaths;
use crate::state_file::StateStore;

const EVENT_CHANNEL_CAP: usize = 256;

/// 引擎对外广播的统一事件枚举（由 `lib.rs` 桥接至 Tauri `emit` / 托盘 / WinRT Toast，或 M2 SSE）。
#[derive(Debug, Clone)]
pub enum EngineEvent {
    History(Vec<MessageEntry>),
    New(Vec<MessageEntry>),
    Status(StatusPayload),
    Market(MarketPayload),
    Config(ConfigEventPayload),
    Cleared,
    DesktopChanged(DesktopSettings),
    MySync(MySyncState),
    AvatarsUpdated(HashMap<String, PathBuf>),
    Toast {
        title: String,
        body: String,
        focus: Option<FocusItemPayload>,
    },
}

struct ItemsState {
    items: Vec<MessageEntry>,
    keys: HashSet<String>,
}

struct StatusState {
    text: String,
    running: bool,
    last_check: String,
    last_success_at: Option<String>,
}

struct WorkerState {
    cancel: Option<CancellationToken>,
    handle: Option<JoinHandle<()>>,
}

/// 引擎内部共享状态（供 `MonitorEngine` 与后台异步任务共同持有）。
pub(crate) struct EngineShared {
    pub paths: DataPaths,
    pub mock_mode: bool,
    pub mock_interval_secs: u64,
    pub db: Arc<Database>,
    pub http: HttpClient,
    pub tts: TtsManager,
    pub ai: AiService,
    pub my_sync: MySyncManager,
    pub prefetcher: Option<ImagePrefetcher>,
    pub bg_cancel: CancellationToken,
    pub tx: broadcast::Sender<EngineEvent>,

    raw_config: Arc<RwLock<RawConfigFile>>,
    desktop: RwLock<DesktopSettings>,
    market_latest: Arc<RwLock<Option<MarketPayload>>>,
    avatars: RwLock<HashMap<String, PathBuf>>,
    _live_market: Option<MarketFeed>,

    items_state: Mutex<ItemsState>,
    status_state: Mutex<StatusState>,
    state_store: Mutex<StateStore>,
    seeded: Mutex<HashSet<String>>,
    worker: Mutex<WorkerState>,
}

/// 在任意线程安全执行需要 Tokio 上下文的短操作。
fn run_in_tokio<F, R>(f: F) -> R
where
    F: FnOnce() -> R + Send,
    R: Send,
{
    crate::runtime::run_in_tokio(f)
}

impl EngineShared {
    pub(crate) fn broadcast(&self, event: EngineEvent) {
        let _ = self.tx.send(event);
    }

    pub(crate) fn status_payload(&self) -> StatusPayload {
        let st = self.status_state.lock().expect("status_state 锁中毒");
        StatusPayload {
            text: st.text.clone(),
            running: st.running,
            last_check: st.last_check.clone(),
            last_success_at: st.last_success_at.clone(),
            mode: if self.mock_mode { "mock" } else { "live" }.to_string(),
            health: None,
        }
    }

    pub(crate) fn set_status(&self, text: impl Into<String>) {
        let payload = {
            let mut st = self.status_state.lock().expect("status_state 锁中毒");
            st.text = text.into();
            StatusPayload {
                text: st.text.clone(),
                running: st.running,
                last_check: st.last_check.clone(),
                last_success_at: st.last_success_at.clone(),
                mode: if self.mock_mode { "mock" } else { "live" }.to_string(),
                health: None,
            }
        };
        self.broadcast(EngineEvent::Status(payload));
    }

    pub(crate) fn mark_cycle_done(&self, now_hms: String, any_success: bool) {
        let mut st = self.status_state.lock().expect("status_state 锁中毒");
        st.last_check = now_hms.clone();
        if any_success {
            st.last_success_at = Some(now_hms);
        }
    }

    pub(crate) fn current_configs(&self) -> (RawConfigFile, AppConfig) {
        let raw = self.raw_config.read().expect("raw_config 锁中毒").clone();
        let app = app_config(&raw);
        (raw, app)
    }

    pub(crate) fn list_users_snapshot(&self) -> Vec<UserConfig> {
        let raw = self.raw_config.read().expect("raw_config 锁中毒");
        list_users(&raw)
    }

    /// 返回某来源抓取前的 `(backfill, first_ever, seen_set)`。
    pub(crate) fn prepare_source_fetch(&self, skey: &str) -> (bool, bool, HashSet<String>) {
        let state = self.state_store.lock().expect("state_store 锁中毒");
        let seeded = self.seeded.lock().expect("seeded 锁中毒");
        let known = state.contains_source(skey);
        let is_seeded = seeded.contains(skey);
        let backfill = known && !is_seeded;
        let first_ever = !known;
        let seen = state.seen_set(skey);
        (backfill, first_ever, seen)
    }

    fn user_notify_flags(&self, name: &str) -> (bool, bool, Option<String>) {
        let raw = self.raw_config.read().expect("raw_config 锁中毒");
        let users = list_users(&raw);
        if let Some(u) = users.iter().find(|u| u.name == name) {
            let muted = u.mute || u.hidden;
            let tts = u.tts && !muted;
            (muted, tts, u.tts_voice.clone())
        } else {
            (false, false, None)
        }
    }

    /// 执行 `_emit`、入内存、写库、预取配图、广播事件、发送通知与 TTS。
    pub(crate) fn commit_emit(&self, skey: &str, name: &str, raw_items: &[RawItem]) {
        let (muted, tts_enabled, tts_voice) = self.user_notify_flags(name);
        let notify_enabled = self
            .desktop
            .read()
            .expect("desktop 锁中毒")
            .notify_enabled;
        let now_hms = Local::now().format("%H:%M:%S").to_string();

        let decision = {
            let mut state = self.state_store.lock().expect("state_store 锁中毒");
            let mut seeded = self.seeded.lock().expect("seeded 锁中毒");
            let items_guard = self.items_state.lock().expect("items_state 锁中毒");
            process_emit(
                &mut state,
                &mut seeded,
                &items_guard.keys,
                skey,
                name,
                raw_items,
                muted,
                notify_enabled,
                tts_enabled,
                &now_hms,
            )
        };

        match decision {
            EmitDecision::Empty => {}
            EmitDecision::History(entries) => {
                let inserted = self.append_entries_and_persist(entries);
                if !inserted.is_empty() {
                    self.broadcast(EngineEvent::History(inserted));
                }
            }
            EmitDecision::New {
                entries,
                backfill: _,
                toasts,
                should_speak,
                status_text,
            } => {
                let inserted = self.append_entries_and_persist(entries);
                if inserted.is_empty() {
                    return;
                }
                self.broadcast(EngineEvent::New(inserted.clone()));
                if should_speak {
                    self.tts
                        .speak_entries(name, &inserted, tts_voice.as_deref());
                }
                for t in toasts {
                    self.broadcast(EngineEvent::Toast {
                        title: t.title,
                        body: t.body,
                        focus: t.focus,
                    });
                }
                self.set_status(status_text);
            }
        }
    }

    /// 离线 `--mock` 定时注入单条新动态。
    pub(crate) fn ingest_mock_entry(&self, name: &str, entry: MessageEntry) {
        let (muted, tts_enabled, tts_voice) = self.user_notify_flags(name);
        let notify_enabled = self
            .desktop
            .read()
            .expect("desktop 锁中毒")
            .notify_enabled;
        let inserted = self.append_entries_and_persist(vec![entry]);
        if inserted.is_empty() {
            return;
        }
        let e = &inserted[0];
        let now_hms = Local::now().format("%H:%M:%S").to_string();
        self.mark_cycle_done(now_hms.clone(), true);
        self.broadcast(EngineEvent::New(inserted.clone()));

        if muted {
            self.set_status(format!("🔕 {} 新增 1 条（静音·仅入列）· {}", name, now_hms));
            return;
        }
        if tts_enabled {
            self.tts
                .speak_entries(name, &inserted, tts_voice.as_deref());
        }
        if notify_enabled {
            self.broadcast(EngineEvent::Toast {
                title: format!("{} {} · {}", e.icon, e.kind, name),
                body: e.content.chars().take(120).collect(),
                focus: Some(FocusItemPayload {
                    key: e.key.clone(),
                    name: e.name.clone(),
                    time: e.time.clone(),
                }),
            });
        }
        self.set_status(format!("{} 新增 1 条 · {}", name, now_hms));
    }

    fn append_entries_and_persist(&self, entries: Vec<MessageEntry>) -> Vec<MessageEntry> {
        let mut added = Vec::with_capacity(entries.len());
        let mut img_urls = Vec::new();
        {
            let mut st = self.items_state.lock().expect("items_state 锁中毒");
            for e in entries {
                if !st.keys.insert(e.key.clone()) {
                    continue;
                }
                img_urls.extend(e.images.iter().cloned());
                img_urls.extend(e.quote_images.iter().cloned());
                st.items.push(e.clone());
                added.push(e);
            }
            if st.items.len() > MAX_ROWS {
                let ItemsState { items, keys } = &mut *st;
                items.sort_by(|a, b| a.time.cmp(&b.time).then_with(|| a.key.cmp(&b.key)));
                let drop_n = items.len() - MAX_ROWS;
                for dropped in items.drain(0..drop_n) {
                    keys.remove(&dropped.key);
                }
            }
        }

        if !added.is_empty() {
            if let Err(e) = self.db.insert_messages_batch(&added) {
                tracing::warn!("写入 messages.db 失败：{}", e);
            }
            if let Some(ref prefetcher) = self.prefetcher {
                if !img_urls.is_empty() {
                    prefetcher.enqueue(img_urls);
                }
            }
        }
        added
    }

    pub(crate) fn flush_state_if_dirty(&self) {
        if self.mock_mode {
            return;
        }
        let mut store = self.state_store.lock().expect("state_store 锁中毒");
        if let Err(e) = store.save_if_dirty() {
            tracing::warn!("写入 state.json 失败：{}", e);
        }
    }
}

/// 谛听核心监控引擎（线程安全、可克隆，供 `tauri::State` 与 M2 局域网服务共享）。
#[derive(Clone)]
pub struct MonitorEngine {
    shared: Arc<EngineShared>,
}

impl MonitorEngine {
    /// 初始化核心引擎（加载配置与历史、启动后台 FTS5 回填、图片预取与独立大盘行情）。
    pub fn new(paths: DataPaths, mock_mode: bool, mock_interval_secs: u64) -> AppResult<Self> {
        paths.ensure_dirs()?;

        let (raw_cfg, desktop, db, state_store, initial_items, initial_status) = if mock_mode {
            ensure_mock_images(&paths.images_dir())?;
            let cfg = default_mock_config(mock_interval_secs);
            let db = Arc::new(Database::open(paths.db_path())?);
            let all_mock = build_initial_mock_items();
            let _ = db.insert_messages_batch(&all_mock);
            let _ = db.rebuild_fts_if_needed();
            let recent = db.load_recent(MAX_ROWS)?;
            (
                cfg,
                DesktopSettings::default(),
                db,
                StateStore::empty(paths.state_path()),
                recent,
                format!("离线演示模式（--mock）：每 {} 秒推送一条", mock_interval_secs.max(1)),
            )
        } else {
            let cfg = load_raw_config(&paths.config_path())?;
            let desktop = load_desktop_settings(&paths.desktop_settings_path())
                .unwrap_or_else(|e| {
                    tracing::warn!("读取 desktop-settings.json 失败，使用默认配置: {}", e);
                    DesktopSettings::default()
                });
            let db = Arc::new(Database::open(paths.db_path())?);
            let state_store = StateStore::load(paths.state_path());
            let today = Local::now().format("%Y-%m-%d").to_string();
            let today_count = db
                .load_messages_by_date_range(&today, &today, 5000)
                .map(|v| v.len())
                .unwrap_or(0);
            let recent = db
                .load_recent(MAX_ROWS.max(today_count))
                .unwrap_or_default();
            (cfg, desktop, db, state_store, recent, "未启动".to_string())
        };

        let app_cfg = app_config(&raw_cfg);
        let http = HttpClient::new(app_cfg.proxy.as_deref())?;
        let tts = TtsManager::new();
        tts.set_defaults(app_cfg.tts_rate, app_cfg.tts_volume);
        tts.set_engine_config(TtsEngineConfig::from_desktop(
            &desktop,
            app_cfg.proxy.as_deref(),
        ));

        let bg_cancel = CancellationToken::new();
        let (tx, _) = broadcast::channel::<EngineEvent>(EVENT_CHANNEL_CAP);

        let initial_avatars = if mock_mode {
            let users_now = list_users(&raw_cfg);
            ensure_mock_avatars(&paths.avatars_dir(), &users_now).unwrap_or_default()
        } else {
            scan_cached_avatars(&paths.avatars_dir())
        };

        let initial_my_uid = if mock_mode {
            String::new()
        } else {
            raw_cfg.my_uid.clone().unwrap_or_default()
        };
        let raw_config_lock = Arc::new(RwLock::new(raw_cfg));

        let ai = AiService::new(
            paths.config_path(),
            Arc::clone(&db),
            http.clone(),
            mock_mode,
        );
        let my_sync = {
            let tx_sync = tx.clone();
            let cfg_path = paths.config_path();
            let raw_lock = Arc::clone(&raw_config_lock);
            let is_mock = mock_mode;
            MySyncManager::new(
                Arc::clone(&db),
                http.clone(),
                mock_mode,
                initial_my_uid,
                move |sync_state| {
                    let _ = tx_sync.send(EngineEvent::MySync(sync_state));
                },
                move |new_uid| {
                    if is_mock {
                        return Ok(());
                    }
                    let mut raw = load_raw_config(&cfg_path)?;
                    raw.my_uid = Some(new_uid.to_string());
                    save_raw_config(&cfg_path, &raw)?;
                    *raw_lock.write().expect("raw_config 锁中毒") = raw;
                    Ok(())
                },
            )
        };

        // 后台异步触发老库 FTS5 回填（不阻塞启动首屏）
        if !db.is_fts_ready() {
            let db_bg = Arc::clone(&db);
            run_in_tokio(|| {
                tokio::task::spawn_blocking(move || {
                    if let Err(e) = db_bg.rebuild_fts_if_needed() {
                        tracing::warn!("后台回填 messages_fts 失败：{}", e);
                    }
                });
            });
        }

        let prefetcher = if mock_mode {
            None
        } else {
            let http_c = http.clone();
            let img_dir = paths.images_dir();
            let cancel_c = bg_cancel.clone();
            Some(run_in_tokio(move || {
                ImagePrefetcher::spawn(http_c, img_dir, cancel_c)
            }))
        };

        let market_latest: Arc<RwLock<Option<MarketPayload>>> = Arc::new(RwLock::new(None));
        let live_market = if mock_mode {
            let latest_c = Arc::clone(&market_latest);
            let cancel_c = bg_cancel.clone();
            let tx_c = tx.clone();
            run_in_tokio(move || {
                spawn_mock_market_loop(latest_c, cancel_c, move |payload| {
                    let _ = tx_c.send(EngineEvent::Market(payload));
                });
            });
            None
        } else {
            let http_c = http.clone();
            let cancel_c = bg_cancel.clone();
            let latest_c = Arc::clone(&market_latest);
            let tx_c = tx.clone();
            let feed = run_in_tokio(move || {
                MarketFeed::spawn(http_c, cancel_c, move |payload| {
                    *latest_c.write().expect("market_latest 锁中毒") = Some(payload.clone());
                    let _ = tx_c.send(EngineEvent::Market(payload));
                })
            });
            Some(feed)
        };

        let item_keys: HashSet<String> = initial_items.iter().map(|e| e.key.clone()).collect();

        let shared = Arc::new(EngineShared {
            paths,
            mock_mode,
            mock_interval_secs: mock_interval_secs.max(1),
            db,
            http,
            tts,
            ai,
            my_sync,
            prefetcher,
            bg_cancel,
            tx,
            raw_config: raw_config_lock,
            desktop: RwLock::new(desktop),
            market_latest,
            avatars: RwLock::new(initial_avatars),
            _live_market: live_market,
            items_state: Mutex::new(ItemsState {
                items: initial_items,
                keys: item_keys,
            }),
            status_state: Mutex::new(StatusState {
                text: initial_status,
                running: false,
                last_check: String::new(),
                last_success_at: None,
            }),
            state_store: Mutex::new(state_store),
            seeded: Mutex::new(HashSet::new()),
            worker: Mutex::new(WorkerState {
                cancel: None,
                handle: None,
            }),
        });

        let engine = Self { shared };
        if !mock_mode {
            engine.spawn_refresh_avatars(false);
        }
        Ok(engine)
    }

    /// 返回当前已缓存的用户头像路径映射（键为来源 `skey`：股吧裸 `uid`、同花顺 `ths:<uid>`）。
    pub fn cached_avatars(&self) -> HashMap<String, PathBuf> {
        self.shared
            .avatars
            .read()
            .expect("avatars 锁中毒")
            .clone()
    }

    /// 异步触发一次后台头像抓取（`force = false` 仅补全缺失或超过 24 小时的头像；`force = true` 强制刷新全部用户）。
    pub fn spawn_refresh_avatars(&self, force: bool) {
        let engine = self.clone();
        run_in_tokio(move || {
            tokio::spawn(async move {
                let _ = engine.refresh_avatars_async(force).await;
            });
        });
    }

    /// 执行用户头像抓取并返回 `(成功数, 本次计划抓取数)`；每完成一位用户即增量广播 `AvatarsUpdated`。
    pub async fn refresh_avatars_async(&self, force: bool) -> (usize, usize) {
        let users = self.shared.list_users_snapshot();
        if users.is_empty() {
            return (0, 0);
        }
        if self.shared.mock_mode {
            let dir = self.shared.paths.avatars_dir();
            if let Ok(map) = ensure_mock_avatars(&dir, &users) {
                let total = map.len();
                *self.shared.avatars.write().expect("avatars 锁中毒") = map.clone();
                self.shared.broadcast(EngineEvent::AvatarsUpdated(map));
                return (total, total);
            }
            return (0, users.len());
        }

        let current_map = self.cached_avatars();
        let targets: Vec<(UserSource, String, String)> = users
            .into_iter()
            .filter_map(|u| {
                let uid = u.uid.trim().to_string();
                if uid.is_empty() || !uid.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let skey = u.source.skey(&uid);
                let need = if force {
                    true
                } else {
                    match current_map.get(&skey) {
                        Some(p) if p.is_file() => is_avatar_stale(p, AVATAR_REFRESH_TTL_SECS),
                        _ => true,
                    }
                };
                need.then_some((u.source, uid, skey))
            })
            .collect();

        let attempted = targets.len();
        if attempted == 0 {
            return (0, 0);
        }

        let sem = Arc::new(Semaphore::new(2));
        let mut join_set = tokio::task::JoinSet::new();
        let http = self.shared.http.clone();
        let avatars_dir = self.shared.paths.avatars_dir();
        let cancel = self.shared.bg_cancel.clone();

        for (source, uid, skey) in targets {
            let sem = Arc::clone(&sem);
            let http = http.clone();
            let dir = avatars_dir.clone();
            let cancel = cancel.clone();
            let shared = Arc::clone(&self.shared);

            join_set.spawn(async move {
                let permit_res = tokio::select! {
                    _ = cancel.cancelled() => return false,
                    p = sem.acquire_owned() => p,
                };
                let Ok(_permit) = permit_res else {
                    return false;
                };
                if cancel.is_cancelled() {
                    return false;
                }

                let ok = match fetch_user_avatar(&http, &dir, source, &uid).await {
                    Ok(path) => {
                        let snapshot = {
                            let mut guard = shared.avatars.write().expect("avatars 锁中毒");
                            guard.insert(skey, path);
                            guard.clone()
                        };
                        shared.broadcast(EngineEvent::AvatarsUpdated(snapshot));
                        true
                    }
                    Err(e) => {
                        tracing::debug!(source = source.as_str(), uid = %uid, err = %e, "抓取用户头像失败");
                        false
                    }
                };

                tokio::select! {
                    _ = cancel.cancelled() => {}
                    _ = tokio::time::sleep(random_delay_ms(120, 260)) => {}
                }
                ok
            });
        }

        let mut succeeded = 0usize;
        while let Some(res) = join_set.join_next().await {
            if matches!(res, Ok(true)) {
                succeeded += 1;
            }
        }
        (succeeded, attempted)
    }

    /// 订阅引擎广播事件流。
    pub fn subscribe(&self) -> broadcast::Receiver<EngineEvent> {
        self.shared.tx.subscribe()
    }

    /// 启动后台监控轮询（先取消并等待旧任务，再分配全新 `CancellationToken`，杜绝重复推送）。
    pub fn start(&self) -> AppResult<()> {
        if !self.shared.mock_mode {
            let cfg = load_raw_config(&self.shared.paths.config_path())?;
            if cfg.users.is_empty() && cfg.ths_users.is_empty() {
                let msg = "尚未配置监控用户，请在设置中添加。";
                self.shared.set_status(msg);
                return Err(AppError::Config(msg.to_string()));
            }
            *self.shared.raw_config.write().expect("raw_config 锁中毒") = cfg;
        }

        let (old_handle, new_cancel) = {
            let mut w = self.shared.worker.lock().expect("worker 锁中毒");
            if let Some(old_c) = w.cancel.take() {
                old_c.cancel();
            }
            let old_h = w.handle.take();
            let new_c = CancellationToken::new();
            w.cancel = Some(new_c.clone());
            (old_h, new_c)
        };

        self.shared.seeded.lock().expect("seeded 锁中毒").clear();
        {
            let mut st = self.shared.status_state.lock().expect("status_state 锁中毒");
            st.running = true;
            st.text = if self.shared.mock_mode {
                "演示模式运行中".to_string()
            } else {
                "正在启动…".to_string()
            };
        }
        self.shared
            .broadcast(EngineEvent::Status(self.shared.status_payload()));

        let shared_c = Arc::clone(&self.shared);
        let mock_mode = self.shared.mock_mode;
        let mock_interval = self.shared.mock_interval_secs;
        let handle = run_in_tokio(move || {
            tokio::spawn(async move {
                if let Some(h) = old_handle {
                    let _ = tokio::time::timeout(Duration::from_secs(3), h).await;
                }
                if new_cancel.is_cancelled() {
                    return;
                }
                if mock_mode {
                    run_mock_poll_loop(shared_c, mock_interval, new_cancel).await;
                } else {
                    run_live_loop(shared_c, new_cancel).await;
                }
            })
        });

        let mut w = self.shared.worker.lock().expect("worker 锁中毒");
        w.handle = Some(handle);
        Ok(())
    }

    /// 停止后台监控轮询（大盘条不受影响继续运行）。
    pub fn stop(&self) {
        {
            let mut w = self.shared.worker.lock().expect("worker 锁中毒");
            if let Some(c) = w.cancel.take() {
                c.cancel();
            }
        }
        {
            let mut st = self.shared.status_state.lock().expect("status_state 锁中毒");
            st.running = false;
            st.text = "已停止".to_string();
        }
        self.shared
            .broadcast(EngineEvent::Status(self.shared.status_payload()));
    }

    /// 清空当前内存展示列表（不删除 `messages.db` 中的持久化历史）。
    pub fn clear(&self) {
        {
            let mut st = self.shared.items_state.lock().expect("items_state 锁中毒");
            st.items.clear();
            st.keys.clear();
        }
        self.shared.broadcast(EngineEvent::Cleared);
    }

    /// 当前轮询是否处于运行状态。
    pub fn is_running(&self) -> bool {
        self.shared
            .status_state
            .lock()
            .expect("status_state 锁中毒")
            .running
    }

    /// 构建首屏快照（返回最近 `limit` 条与「当天全部动态」的并集，确保启动即可直接拖滑条看到当天最早内容）。
    pub fn snapshot(&self, limit: usize) -> SnapshotPayload {
        let lim = limit.clamp(1, 5000);
        let today_prefix = Local::now().format("%Y-%m-%d").to_string();
        let (items, mem_total) = {
            let st = self.shared.items_state.lock().expect("items_state 锁中毒");
            let mut sorted = st.items.clone();
            sorted.sort_by(|a, b| a.time.cmp(&b.time).then_with(|| a.key.cmp(&b.key)));
            let total = sorted.len();
            let default_start = total.saturating_sub(lim);
            let today_start = sorted
                .iter()
                .position(|it| it.time.as_str() >= today_prefix.as_str())
                .unwrap_or(total);
            let start = default_start.min(today_start);
            if start > 0 {
                (sorted.split_off(start), total)
            } else {
                (sorted, total)
            }
        };

        let db_total = self.shared.db.count_messages().unwrap_or(mem_total as u64);
        let has_more = mem_total > items.len() || db_total > items.len() as u64;
        let raw_cfg = self.shared.raw_config.read().expect("raw_config 锁中毒");
        let desktop = self.shared.desktop.read().expect("desktop 锁中毒").clone();
        let market = self
            .shared
            .market_latest
            .read()
            .expect("market_latest 锁中毒")
            .clone();

        SnapshotPayload {
            items,
            has_more,
            total_count: db_total,
            status: self.shared.status_payload(),
            users: list_users(&raw_cfg),
            groups: list_groups(&raw_cfg),
            config: app_config(&raw_cfg),
            desktop,
            market,
        }
    }

    /// 按 `(before, before_key)` 二元游标加载更早历史。
    pub fn load_older(
        &self,
        before: &str,
        before_key: Option<&str>,
        limit: usize,
    ) -> AppResult<LoadOlderResp> {
        let lim = limit.clamp(1, 1000);
        let items = self
            .shared
            .db
            .load_older(before, before_key.unwrap_or(""), lim)?;
        let has_more = items.len() >= lim;
        Ok(LoadOlderResp { items, has_more })
    }

    /// 按用户名集合加载最近或更早动态（供单用户 / 单分组独立分页，不污染全局实时流）。
    pub fn load_older_for_names(
        &self,
        names: &[String],
        before: Option<&str>,
        before_key: Option<&str>,
        limit: usize,
    ) -> AppResult<LoadOlderResp> {
        let lim = limit.clamp(1, 1000);
        let (items, has_more) = self
            .shared
            .db
            .load_messages_for_names(names, before, before_key, lim)?;
        Ok(LoadOlderResp { items, has_more })
    }

    /// 全库全文检索（自动按关键词长度与 FTS5 就绪态走 `trigram` 或 `LIKE`）。
    pub fn search_messages(&self, req: SearchReq) -> AppResult<SearchResp> {
        self.shared.db.search_messages(&req)
    }

    /// 按主键精确读取单条动态（供点击通知时补载定位）。
    pub fn get_item_by_key(&self, key: &str) -> AppResult<Option<MessageEntry>> {
        self.shared.db.get_item_by_key(key)
    }

    /// 列出库中有动态记录的历史日期及当日总条数（按日期降序）。
    pub fn list_message_dates(&self) -> AppResult<Vec<(String, u64)>> {
        self.shared.db.list_message_dates()
    }

    /// 按日期区间 `[date_from, date_to]`（含首尾）直查历史动态（时间正序）。
    pub fn load_messages_by_date_range(
        &self,
        date_from: &str,
        date_to: &str,
        limit: usize,
    ) -> AppResult<Vec<MessageEntry>> {
        self.shared
            .db
            .load_messages_by_date_range(date_from, date_to, limit)
    }

    /// 探测用户 UID/链接并返回昵称（mock 模式下离线返回）。
    pub async fn probe_user(&self, uid: &str, source: UserSource) -> AppResult<ProbeUserResp> {
        if self.shared.mock_mode {
            return probe_mock_user(uid, source);
        }
        match source {
            UserSource::Guba => probe_guba_user(&self.shared.http, uid).await,
            UserSource::Ths => resolve_ths_user(&self.shared.http, uid).await,
        }
    }

    /// 统一配置管理（增删改用户、分组、运行参数），同步清理被删用户的 `state.json`、`HttpClient` 代理与 `TtsManager`。
    pub fn manage_config(&self, req: ManageConfigReq) -> AppResult<ManageConfigResp> {
        let (resp, deleted_skey) = if self.shared.mock_mode {
            let mut raw = self.shared.raw_config.write().expect("raw_config 锁中毒");
            let deleted = apply_manage_config(&mut raw, &req)?;
            let resp = ManageConfigResp {
                users: list_users(&raw),
                groups: list_groups(&raw),
                config: app_config(&raw),
            };
            (resp, deleted)
        } else {
            let (resp, deleted) = manage_config(&self.shared.paths.config_path(), &req)?;
            let fresh_raw = load_raw_config(&self.shared.paths.config_path())?;
            *self.shared.raw_config.write().expect("raw_config 锁中毒") = fresh_raw;
            (resp, deleted)
        };

        if let Some(skey) = deleted_skey {
            let mut store = self.shared.state_store.lock().expect("state_store 锁中毒");
            if store.remove_source(&skey) && !self.shared.mock_mode {
                let _ = store.save_if_dirty();
            }
            self.shared.seeded.lock().expect("seeded 锁中毒").remove(&skey);
            if !self.shared.mock_mode {
                remove_cached_avatar_by_skey(&self.shared.paths.avatars_dir(), &skey);
            }
            let updated_avatars = {
                let mut guard = self.shared.avatars.write().expect("avatars 锁中毒");
                guard.remove(&skey).map(|_| guard.clone())
            };
            if let Some(map) = updated_avatars {
                self.shared.broadcast(EngineEvent::AvatarsUpdated(map));
            }
        }

        if req.action == "add" {
            self.spawn_refresh_avatars(false);
        }

        if let Err(e) = self
            .shared
            .http
            .rebuild_with_proxy(resp.config.proxy.as_deref())
        {
            tracing::warn!("重建代理客户端失败：{}", e);
        }
        self.shared
            .tts
            .set_defaults(resp.config.tts_rate, resp.config.tts_volume);
        self.shared.tts.set_proxy(resp.config.proxy.as_deref());

        self.shared.broadcast(EngineEvent::Config(resp.clone().into()));
        Ok(resp)
    }

    /// 读取当前桌面端专属配置。
    pub fn desktop_settings(&self) -> DesktopSettings {
        self.shared.desktop.read().expect("desktop 锁中毒").clone()
    }

    /// 局部更新桌面端专属配置，落盘并广播 `DesktopChanged`。
    pub fn update_desktop_settings(
        &self,
        patch: DesktopSettingsPatch,
    ) -> AppResult<DesktopSettings> {
        let next = {
            let mut guard = self.shared.desktop.write().expect("desktop 锁中毒");
            apply_desktop_settings_patch(&mut guard, patch);
            guard.clone()
        };
        if !self.shared.mock_mode {
            save_desktop_settings(&self.shared.paths.desktop_settings_path(), &next)?;
        }
        let proxy = {
            let raw = self.shared.raw_config.read().expect("raw_config 锁中毒");
            app_config(&raw).proxy
        };
        self.shared
            .tts
            .set_engine_config(TtsEngineConfig::from_desktop(&next, proxy.as_deref()));
        self.shared
            .broadcast(EngineEvent::DesktopChanged(next.clone()));
        Ok(next)
    }

    /// 便捷更新窗口置顶配置并广播。
    pub fn set_always_on_top_setting(&self, enabled: bool) -> AppResult<bool> {
        let updated = self.update_desktop_settings(DesktopSettingsPatch {
            always_on_top: Some(enabled),
            ..Default::default()
        })?;
        Ok(updated.always_on_top)
    }

    /// 发送测试通知（携带最新动态的定位载荷，验证点击唤起窗口并定位高亮闭环）。
    pub fn test_toast(&self) {
        let focus = {
            let st = self.shared.items_state.lock().expect("items_state 锁中毒");
            st.items.last().map(|e| FocusItemPayload {
                key: e.key.clone(),
                name: e.name.clone(),
                time: e.time.clone(),
            })
        };
        self.shared.broadcast(EngineEvent::Toast {
            title: "🔔 谛听测试通知".to_string(),
            body: "点击此通知可唤起窗口并定位高亮最新动态。".to_string(),
            focus,
        });
        self.shared.set_status("已发送测试通知");
    }

    /// 试听语音播报（支持豆包 3.0 草稿参数即时试听与错误透传）。
    pub async fn test_tts(
        &self,
        text: Option<String>,
        rate: Option<f64>,
        volume: Option<u8>,
        voice: Option<String>,
        provider: Option<String>,
        api_key: Option<String>,
    ) -> Result<(), String> {
        self.shared
            .tts
            .test_speak(
                text.as_deref(),
                rate,
                volume,
                voice.as_deref(),
                provider.as_deref(),
                api_key.as_deref(),
            )
            .await
    }

    /// 立即停止语音播报。
    pub fn stop_tts(&self) {
        self.shared.tts.stop();
    }

    /// 供 `diting-img://` 异步协议调用的图片读取/回源接口。
    pub async fn fetch_protocol_image(
        &self,
        url: &str,
    ) -> Result<ProtocolImageData, ProtocolImageError> {
        if !image_url_ok(url) {
            return Err(ProtocolImageError::Forbidden("图片域名不在白名单内".into()));
        }

        let images_dir = self.shared.paths.images_dir();
        let path = if self.shared.mock_mode {
            let local = image_cache_path(&images_dir, url);
            if !local.is_file() {
                return Err(ProtocolImageError::NotFound("离线演示图片不存在".into()));
            }
            local
        } else {
            fetch_or_get_image(&self.shared.http, &images_dir, url)
                .await
                .map_err(|e| match e {
                    AppError::InvalidInput(m) => ProtocolImageError::Forbidden(m),
                    AppError::NotFound(m) => ProtocolImageError::NotFound(m),
                    other => ProtocolImageError::Upstream(other.to_string()),
                })?
        };

        let bytes = tokio::fs::read(&path)
            .await
            .map_err(|e| ProtocolImageError::NotFound(format!("读取缓存图片失败：{}", e)))?;
        let content_type = guess_content_type(&path).to_string();
        Ok(ProtocolImageData {
            bytes,
            content_type,
        })
    }

    /// 返回当前运行元信息。
    pub fn app_info(&self, version: &str) -> AppInfoResp {
        AppInfoResp {
            version: version.to_string(),
            data_dir: self.shared.paths.root.to_string_lossy().to_string(),
            mock: self.shared.mock_mode,
            lan_urls: Vec::new(),
        }
    }

    /// 读取脱敏后的 AI 接口配置与提示词设置。
    pub fn get_ai_settings(&self) -> AppResult<AiSettingsResp> {
        self.shared.ai.get_settings()
    }

    /// 保存 AI 接口配置与提示词（未传新 Key 的配置项保留原有明文 Key）。
    pub fn save_ai_settings(&self, req: SaveAiSettingsReq) -> AppResult<AiSettingsResp> {
        let resp = self.shared.ai.save_settings(req)?;
        if !self.shared.mock_mode {
            if let Ok(fresh) = load_raw_config(&self.shared.paths.config_path()) {
                *self.shared.raw_config.write().expect("raw_config 锁中毒") = fresh;
            }
        }
        Ok(resp)
    }

    /// 测试指定 AI 接口配置连通性。
    pub async fn test_ai_connection(&self, req: TestAiReq) -> AppResult<TestAiResp> {
        self.shared.ai.test_connection(req).await
    }

    /// 查询某博主某日缓存日报、当天有效动态条数与当日已完成列表。
    pub fn get_ai_summary(&self, name: &str, date: &str) -> AppResult<GetSummaryResp> {
        self.shared.ai.get_summary(name, date)
    }

    /// 生成（或强制重新生成）某博主某日 AI 日报。
    pub async fn generate_ai_summary(
        &self,
        req: GenerateSummaryReq,
    ) -> AppResult<GenerateSummaryResp> {
        self.shared.ai.generate_summary(req).await
    }

    /// 查询本地「我的评论」历史与筛选统计。
    pub fn query_my_replies(&self, req: MyRepliesQueryReq) -> AppResult<MyRepliesResp> {
        self.shared.my_sync.query_replies(&req)
    }

    /// 启动/续翻/全量重翻/取消「我的评论」同步任务。
    pub fn sync_my_replies(&self, req: MySyncReq) -> AppResult<MySyncResp> {
        self.shared.my_sync.handle_sync(&req)
    }

    /// 优雅关闭：停止轮询、停止大盘/预取、终止 TTS 与我的评论同步、刷盘 `state.json` 并清理 mock 临时目录。
    pub fn shutdown(&self) {
        self.stop();
        self.shared.bg_cancel.cancel();
        self.shared.my_sync.shutdown();
        self.shared.tts.shutdown();
        self.shared.flush_state_if_dirty();
        self.shared.paths.cleanup_if_mock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::mock::MOCK_IMAGES;

    #[tokio::test]
    async fn test_mock_engine_end_to_end_offline() {
        let dir = std::env::temp_dir().join(format!(
            "diting-engine-mock-test-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let paths = DataPaths::from_root(dir, true);
        let engine = MonitorEngine::new(paths, true, 60).unwrap();

        let snap = engine.snapshot(300);
        assert_eq!(snap.status.mode, "mock");
        assert_eq!(snap.items.len(), 300);
        assert!(snap.has_more);
        assert!(snap.total_count > 300);

        let first = &snap.items[0];
        let older = engine
            .load_older(&first.time, Some(&first.key), 50)
            .unwrap();
        assert!(!older.items.is_empty());

        // 单用户独立分页：只返回目标用户且不影响全局 snapshot
        let target_user = snap.users[0].name.clone();
        let scoped1 = engine
            .load_older_for_names(std::slice::from_ref(&target_user), None, None, 20)
            .unwrap();
        assert!(!scoped1.items.is_empty());
        assert!(scoped1.items.iter().all(|e| e.name == target_user));
        if scoped1.has_more {
            let cur = &scoped1.items[0];
            let scoped2 = engine
                .load_older_for_names(
                    std::slice::from_ref(&target_user),
                    Some(&cur.time),
                    Some(&cur.key),
                    20,
                )
                .unwrap();
            assert!(!scoped2.items.is_empty());
            assert!(scoped2.items.iter().all(|e| e.name == target_user));
            assert!(scoped2.items.last().unwrap().time <= cur.time);
        }
        let snap_after = engine.snapshot(300);
        assert_eq!(snap_after.items.len(), snap.items.len());

        let search = engine
            .search_messages(SearchReq {
                query: "光模块".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(search.engine, "fts5");
        assert!(search.count >= 1);

        let img = engine.fetch_protocol_image(MOCK_IMAGES[0]).await.unwrap();
        assert_eq!(img.content_type, "image/png");
        assert!(img.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

        let mock_avatars = engine.cached_avatars();
        assert_eq!(mock_avatars.len(), snap.users.len());
        for u in &snap.users {
            let p = mock_avatars
                .get(&u.source.skey(&u.uid))
                .expect("每个模拟用户应有本地 PNG 头像");
            assert!(p.is_file());
            assert_eq!(p.extension().and_then(|e| e.to_str()), Some("png"));
        }

        let bad_img = engine
            .fetch_protocol_image("https://evil.example.com/a.png")
            .await;
        assert!(matches!(bad_img, Err(ProtocolImageError::Forbidden(_))));

        let updated = engine
            .update_desktop_settings(DesktopSettingsPatch {
                always_on_top: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert!(updated.always_on_top);

        engine.shutdown();
    }
}
