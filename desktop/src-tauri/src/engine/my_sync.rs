//! 「我的评论」独立异步同步引擎（两阶段翻页 + 断点续翻 + 离线 Mock 支持）。
//!
//! 严格对齐 `core.py` 的 `_my_sync_run` 翻页策略与 `mock_data.py` 的离线假分页：
//! - 阶段一（增量追新）：库中已有该 UID 数据且非全量同步时，从第 1 页往后补，遇到已存记录即认为追上；
//! - 阶段二（历史补全 / 断点续翻）：若 `complete == false` 或 `full == true`，从 `max(page + 1, next_page - 1)` 续翻至空页，每页落盘 `my_sync_meta` 断点；
//! - 支持取消（`CancellationToken`），单页失败自动重试 2 次（等待 5s / 15s）；
//! - 进度实时通过回调推送给 `EngineEvent::MySync`。

use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use chrono::{Duration as ChronoDuration, Local};
use rand::{rngs::StdRng, Rng, SeedableRng};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::crawler::guba::{fetch_my_replies_page, RawMyReply};
use crate::crawler::HttpClient;
use crate::db::Database;
use crate::error::{AppError, AppResult};

pub use crate::db::my_replies::{
    MyRepliesQueryReq, MyRepliesResp, MyReplyEntry, MyReplyRange, MyReplyTarget, MySyncMeta,
    MySyncState,
};

/// 单次同步最多翻页上限（与 `core.py::MY_SYNC_MAX_PAGES` 一致）
pub const MY_SYNC_MAX_PAGES: u32 = 1000;

/// 实网翻页间隔（毫秒）：1.5s–3.0s，降低触发东财风控概率
const LIVE_DELAY_MS: (u64, u64) = (1500, 3000);

/// 离线演示模式翻页间隔（毫秒）：0.25s–0.45s，前端进度条可见且顺滑
const MOCK_DELAY_MS: (u64, u64) = (250, 450);

/// 单页失败重试等待秒数（共 3 次尝试）
const RETRY_WAIT_SECS: [u64; 2] = [5, 15];

/// 「我的评论」同步请求（对应 Tauri Command `sync_my_replies` 与 `POST /api/my/sync`）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MySyncReq {
    pub uid: Option<String>,
    pub full: Option<bool>,
    pub cancel: Option<bool>,
}

/// 「我的评论」同步响应
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MySyncResp {
    pub uid: String,
    pub sync: MySyncState,
}

type SyncCallback = Arc<dyn Fn(MySyncState) + Send + Sync>;
type UidPersistCallback = Arc<dyn Fn(&str) -> AppResult<()> + Send + Sync>;

struct MySyncInner {
    db: Arc<Database>,
    http: HttpClient,
    mock_mode: bool,
    delay_ms: (u64, u64),
    my_uid: RwLock<String>,
    state: Mutex<MySyncState>,
    cancel: Mutex<Option<CancellationToken>>,
    on_sync_event: SyncCallback,
    on_uid_change: UidPersistCallback,
    mock_pages: OnceLock<Vec<Vec<RawMyReply>>>,
}

/// 「我的评论」独立异步同步管理器（线程安全、可廉价克隆）
#[derive(Clone)]
pub struct MySyncManager {
    inner: Arc<MySyncInner>,
}

impl MySyncManager {
    /// 创建同步管理器
    ///
    /// - `initial_uid`: 从 `config.json` 读出的 `my_uid`（`mock_mode` 可传空串）
    /// - `on_sync_event`: 同步进度变化时回调（由 `MonitorEngine` 转发到 `EngineEvent::MySync`）
    /// - `on_uid_change`: 更换 UID 时持久化到 `config.json` 的回调（`mock_mode` 不会调用写盘）
    pub fn new<F, U>(
        db: Arc<Database>,
        http: HttpClient,
        mock_mode: bool,
        initial_uid: String,
        on_sync_event: F,
        on_uid_change: U,
    ) -> Self
    where
        F: Fn(MySyncState) + Send + Sync + 'static,
        U: Fn(&str) -> AppResult<()> + Send + Sync + 'static,
    {
        let delay_ms = if mock_mode {
            MOCK_DELAY_MS
        } else {
            LIVE_DELAY_MS
        };
        Self::with_delay(
            db,
            http,
            mock_mode,
            initial_uid,
            delay_ms,
            on_sync_event,
            on_uid_change,
        )
    }

    fn with_delay<F, U>(
        db: Arc<Database>,
        http: HttpClient,
        mock_mode: bool,
        initial_uid: String,
        delay_ms: (u64, u64),
        on_sync_event: F,
        on_uid_change: U,
    ) -> Self
    where
        F: Fn(MySyncState) + Send + Sync + 'static,
        U: Fn(&str) -> AppResult<()> + Send + Sync + 'static,
    {
        Self {
            inner: Arc::new(MySyncInner {
                db,
                http,
                mock_mode,
                delay_ms,
                my_uid: RwLock::new(initial_uid.trim().to_string()),
                state: Mutex::new(MySyncState::default()),
                cancel: Mutex::new(None),
                on_sync_event: Arc::new(on_sync_event),
                on_uid_change: Arc::new(on_uid_change),
                mock_pages: OnceLock::new(),
            }),
        }
    }

    /// 获取当前配置的 `my_uid`
    pub fn my_uid(&self) -> String {
        self.inner.my_uid.read().expect("my_uid 锁中毒").clone()
    }

    /// 获取当前同步状态快照
    pub fn sync_state(&self) -> MySyncState {
        self.inner.state.lock().expect("my_sync state 锁中毒").clone()
    }

    /// 更新当前 `my_uid`（同步运行期间拒绝切换）
    pub fn set_my_uid(&self, uid: &str) -> AppResult<()> {
        let clean = uid.trim();
        if !clean.is_empty() && !clean.chars().all(|c| c.is_ascii_digit()) {
            return Err(AppError::InvalidInput("UID 必须是纯数字".to_string()));
        }
        if self.sync_state().running {
            return Err(AppError::InvalidInput(
                "正在同步，先停止再换 UID".to_string(),
            ));
        }
        if !self.inner.mock_mode {
            (self.inner.on_uid_change)(clean)?;
        }
        *self.inner.my_uid.write().expect("my_uid 锁中毒") = clean.to_string();
        Ok(())
    }

    /// 查询当前 `my_uid` 对应的本地历史评论（只读 SQLite，不联网）
    pub fn query_replies(&self, req: &MyRepliesQueryReq) -> AppResult<MyRepliesResp> {
        let uid = self.my_uid();
        let sync = self.sync_state();
        if uid.is_empty() {
            return Ok(MyRepliesResp {
                uid,
                sync,
                items: Vec::new(),
                has_more: false,
                total: Some(0),
                matched: Some(0),
                targets: Some(Vec::new()),
                range: Some(MyReplyRange::default()),
                meta: Some(MySyncMeta::empty("")),
            });
        }
        let mut resp = self.inner.db.query_my_replies(&uid, req)?;
        resp.sync = sync;
        Ok(resp)
    }

    /// 统一处理同步请求：支持 `cancel` 取消、更换 `uid`、`full` 全量重翻与增量同步
    pub fn handle_sync(&self, req: &MySyncReq) -> AppResult<MySyncResp> {
        if req.cancel.unwrap_or(false) {
            self.cancel_sync();
            return Ok(MySyncResp {
                uid: self.my_uid(),
                sync: self.sync_state(),
            });
        }

        if let Some(raw_uid) = req.uid.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if !raw_uid.chars().all(|c| c.is_ascii_digit()) {
                return Err(AppError::InvalidInput("UID 必须是纯数字".to_string()));
            }
            if raw_uid != self.my_uid() {
                self.set_my_uid(raw_uid)?;
            }
        }

        let uid = self.my_uid();
        if uid.is_empty() {
            return Err(AppError::InvalidInput("还没设置自己的 UID".to_string()));
        }

        self.start_sync(&uid, req.full.unwrap_or(false))?;
        Ok(MySyncResp {
            uid,
            sync: self.sync_state(),
        })
    }

    /// 启动异步翻页同步任务
    pub fn start_sync(&self, uid: &str, full: bool) -> AppResult<()> {
        let uid_clean = uid.trim();
        if uid_clean.is_empty() || !uid_clean.chars().all(|c| c.is_ascii_digit()) {
            return Err(AppError::InvalidInput("UID 必须是纯数字".to_string()));
        }

        let token = {
            let mut st = self.inner.state.lock().expect("my_sync state 锁中毒");
            if st.running {
                return Err(AppError::InvalidInput("已经在同步了".to_string()));
            }
            let cancel = CancellationToken::new();
            *self.inner.cancel.lock().expect("my_sync cancel 锁中毒") = Some(cancel.clone());
            *st = MySyncState {
                running: true,
                uid: uid_clean.to_string(),
                page: 0,
                added: 0,
                text: "准备中…".to_string(),
                error: String::new(),
                done_at: String::new(),
            };
            let snap = st.clone();
            drop(st);
            (self.inner.on_sync_event)(snap);
            cancel
        };

        let inner = Arc::clone(&self.inner);
        let uid_owned = uid_clean.to_string();
        let fut = async move {
            run_sync_task(inner, uid_owned, full, token).await;
        };
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(fut);
        } else {
            tauri::async_runtime::spawn(fut);
        }
        Ok(())
    }

    /// 取消正在进行的同步任务
    pub fn cancel_sync(&self) {
        if let Some(token) = self
            .inner
            .cancel
            .lock()
            .expect("my_sync cancel 锁中毒")
            .clone()
        {
            token.cancel();
        }
    }

    /// 退出时停止后台同步
    pub fn shutdown(&self) {
        self.cancel_sync();
    }
}

fn now_str() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn update_state(inner: &MySyncInner, f: impl FnOnce(&mut MySyncState)) {
    let snap = {
        let mut st = inner.state.lock().expect("my_sync state 锁中毒");
        f(&mut st);
        st.clone()
    };
    (inner.on_sync_event)(snap);
}

fn random_delay(delay_ms: (u64, u64)) -> Duration {
    let (lo, hi) = delay_ms;
    if hi == 0 {
        return Duration::ZERO;
    }
    if lo >= hi {
        return Duration::from_millis(lo);
    }
    let ms = rand::thread_rng().gen_range(lo..=hi);
    Duration::from_millis(ms)
}

async fn fetch_page_with_retry(
    inner: &MySyncInner,
    uid: &str,
    page: u32,
    pages_fetched: &mut u32,
    cancel: &CancellationToken,
) -> AppResult<Option<(Vec<RawMyReply>, String)>> {
    if *pages_fetched > 0 {
        let wait = random_delay(inner.delay_ms);
        if !wait.is_zero() {
            tokio::select! {
                _ = cancel.cancelled() => return Ok(None),
                _ = tokio::time::sleep(wait) => {}
            }
        }
    }
    if cancel.is_cancelled() {
        return Ok(None);
    }

    for attempt in 0..=RETRY_WAIT_SECS.len() {
        let res = if inner.mock_mode {
            Ok(fetch_mock_page(inner, uid, page))
        } else {
            fetch_my_replies_page(&inner.http, uid, page).await
        };

        match res {
            Ok(pair) => {
                *pages_fetched += 1;
                return Ok(Some(pair));
            }
            Err(e) => {
                if attempt == RETRY_WAIT_SECS.len() {
                    return Err(AppError::Crawler(format!("第 {page} 页请求失败：{e}")));
                }
                let wait_secs = RETRY_WAIT_SECS[attempt];
                update_state(inner, |st| {
                    st.text = format!("第 {page} 页请求失败，{wait_secs} 秒后重试（{e}）");
                });
                tokio::select! {
                    _ = cancel.cancelled() => return Ok(None),
                    _ = tokio::time::sleep(Duration::from_secs(wait_secs)) => {}
                }
            }
        }
    }

    unreachable!()
}

async fn run_sync_task(
    inner: Arc<MySyncInner>,
    uid: String,
    full: bool,
    cancel: CancellationToken,
) {
    let mut meta = match inner.db.get_my_sync_meta(&uid) {
        Ok(m) => m,
        Err(e) => {
            let done_at = now_str();
            update_state(&inner, |st| {
                st.running = false;
                st.error = format!("读取同步进度失败：{e}");
                st.text = String::new();
                st.done_at = done_at;
            });
            return;
        }
    };

    if full {
        meta.complete = false;
        meta.next_page = 1;
    }

    let existing_count = inner.db.count_my_replies(&uid, "", "").unwrap_or(0);
    let mut pages_fetched: u32 = 0;
    let mut added: u64 = 0;
    let mut reached_end = false;
    let mut err_msg = String::new();

    let run_result: AppResult<()> = async {
        let mut page: u32 = 1;
        let skip_full = if !full && existing_count > 0 {
            // 阶段一：从第 1 页补最新评论，碰到已存记录（n < batch.len()）即追上
            while pages_fetched < MY_SYNC_MAX_PAGES && !cancel.is_cancelled() {
                let Some((records, nick)) =
                    fetch_page_with_retry(&inner, &uid, page, &mut pages_fetched, &cancel).await?
                else {
                    break;
                };
                if !nick.is_empty() {
                    meta.nickname = nick;
                }
                if records.is_empty() {
                    reached_end = true;
                    break;
                }
                let batch_len = records.len();
                let n = inner.db.upsert_my_replies(&uid, &records)?;
                added += n as u64;
                update_state(&inner, |st| {
                    st.page = page;
                    st.added = added;
                    st.text = format!("已翻到第 {page} 页 · 新增 {added} 条");
                });
                if n < batch_len {
                    break;
                }
                page += 1;
            }
            // 断点续翻回退 1 页，容错期间删帖导致的页偏移
            let resume_page = meta.next_page.saturating_sub(1).max(1);
            page = (page + 1).max(resume_page);
            meta.complete || reached_end
        } else {
            false
        };

        // 阶段二：一路翻到底并逐页记录断点
        while !skip_full
            && !reached_end
            && !cancel.is_cancelled()
            && pages_fetched < MY_SYNC_MAX_PAGES
        {
            let Some((records, nick)) =
                fetch_page_with_retry(&inner, &uid, page, &mut pages_fetched, &cancel).await?
            else {
                break;
            };
            if !nick.is_empty() {
                meta.nickname = nick;
            }
            if records.is_empty() {
                reached_end = true;
                break;
            }
            let n = inner.db.upsert_my_replies(&uid, &records)?;
            added += n as u64;
            meta.next_page = page + 1;
            inner.db.save_my_sync_meta(&meta)?;
            update_state(&inner, |st| {
                st.page = page;
                st.added = added;
                st.text = format!("已翻到第 {page} 页 · 新增 {added} 条");
            });
            page += 1;
        }

        if reached_end {
            meta.complete = true;
            meta.next_page = 1;
        }
        Ok(())
    }
    .await;

    if let Err(e) = run_result {
        err_msg = e.to_string();
    }

    let done_at = now_str();
    meta.last_sync = done_at.clone();
    meta.last_error = err_msg.clone();
    let _ = inner.db.save_my_sync_meta(&meta);

    let final_text = if !err_msg.is_empty() {
        format!("同步中断：{err_msg}（已新增 {added} 条，再点一次会接着翻）")
    } else if cancel.is_cancelled() {
        format!("已停止（新增 {added} 条，再点一次会接着翻）")
    } else if pages_fetched >= MY_SYNC_MAX_PAGES && !reached_end && !meta.complete {
        format!("本次翻了 {pages_fetched} 页先停下（新增 {added} 条），再点一次会接着翻")
    } else {
        format!("同步完成，新增 {added} 条")
    };

    *inner.cancel.lock().expect("my_sync cancel 锁中毒") = None;
    update_state(&inner, |st| {
        st.running = false;
        st.added = added;
        st.error = err_msg;
        st.text = final_text;
        st.done_at = done_at;
    });
}

fn fetch_mock_page(inner: &MySyncInner, uid: &str, page: u32) -> (Vec<RawMyReply>, String) {
    let pages = inner.mock_pages.get_or_init(build_mock_my_pages);
    let idx = page.saturating_sub(1) as usize;
    let batch = pages.get(idx).cloned().unwrap_or_default();
    let suffix: String = uid
        .chars()
        .rev()
        .take(4)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    (batch, format!("我自己_{suffix}"))
}

/// 生成与 `mock_data.py::_my_pages` 等价的 300 条中文离线示例评论（15 页 × 20 条，最新在前）
pub fn build_mock_my_pages() -> Vec<Vec<RawMyReply>> {
    const BARS: &[(&str, &str)] = &[
        ("中际旭创", "300308"),
        ("宁德时代", "300750"),
        ("贵州茅台", "600519"),
        ("长江电力", "600900"),
        ("五粮液", "000858"),
    ];
    const PEOPLE: &[(&str, &str)] = &[
        ("股友511E316c18", "10000001"),
        ("价值老韭菜", "10000002"),
        ("半仓过节", "10000003"),
        ("量化小张", "10000004"),
        ("打板小王子", "10000005"),
        ("茅台信徒", "10000006"),
        ("北向观察员", "10000007"),
    ];
    const ASKS: &[&str] = &[
        "这票还能拿吗？",
        "储能这块的增速能持续吗？看到有券商说明年会放缓",
        "今天为什么跳水？",
        "楼主仓位多少？",
        "光模块是不是见顶了",
        "业绩预告出来了，怎么看",
    ];
    const ANSWERS: &[&str] = &[
        "能拿，逻辑没变，别被日内波动吓到。",
        "短期看量能，站不上 5 日线就先减一点。",
        "我的看法是估值已经 price in 了，追高不划算。\n等回踩再说。",
        "三成仓，不加不减。",
        "别听消息，看订单。$中际旭创(SZ300308)$ 的订单能见度到明年二季度。",
        "同意，这个位置性价比一般。",
    ];
    const TITLES: &[&str] = &["今天怎么看", "三季报点评", "明天会怎么走"];

    let mut rng = StdRng::seed_from_u64(7);
    let now = Local::now();
    let mut rows = Vec::with_capacity(300);

    for i in 0..300usize {
        let offset_min = 37 * i as i64 + rng.gen_range(0..=30);
        let ts = now - ChronoDuration::minutes(offset_min);
        let (bar, code) = BARS[rng.gen_range(0..BARS.len())];
        let post_user_idx = rng.gen_range(0..PEOPLE.len());
        let (post_user, post_user_id) = PEOPLE[post_user_idx];
        let is_sub = rng.gen_bool(0.5);
        let (to_user, to_user_id, to_text) = if is_sub {
            let others: Vec<(&str, &str)> = PEOPLE
                .iter()
                .copied()
                .filter(|&(p, _)| p != post_user)
                .collect();
            let (tu, tid) = others[rng.gen_range(0..others.len())];
            (
                tu.to_string(),
                tid.to_string(),
                ASKS[rng.gen_range(0..ASKS.len())].to_string(),
            )
        } else {
            (String::new(), String::new(), String::new())
        };
        let post_id = format!("{}", 900000 + i);
        rows.push(RawMyReply {
            key: format!("RMY{i:05}"),
            time: ts.format("%Y-%m-%d %H:%M:%S").to_string(),
            content: ANSWERS[rng.gen_range(0..ANSWERS.len())].to_string(),
            bar: bar.to_string(),
            code: code.to_string(),
            post_id: post_id.clone(),
            post_title: format!("{bar} {}", TITLES[rng.gen_range(0..TITLES.len())]),
            post_user: post_user.to_string(),
            post_user_id: post_user_id.to_string(),
            to_user,
            to_user_id,
            to_text,
            link: format!("https://guba.eastmoney.com/news,{code},{post_id}.html"),
        });
    }

    rows.chunks(20).map(|c| c.to_vec()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn wait_until_idle(mgr: &MySyncManager) -> MySyncState {
        for _ in 0..200 {
            let st = mgr.sync_state();
            if !st.running {
                return st;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("等待同步完成超时");
    }

    #[tokio::test]
    async fn test_mock_full_and_incremental_sync_and_query() {
        let db = Arc::new(Database::open_in_memory().unwrap());
        let http = HttpClient::default_client().unwrap();
        let events = Arc::new(Mutex::new(Vec::<MySyncState>::new()));
        let events_cb = Arc::clone(&events);

        let mgr = MySyncManager::with_delay(
            Arc::clone(&db),
            http,
            true,
            String::new(),
            (0, 0),
            move |st| {
                events_cb.lock().unwrap().push(st);
            },
            |_| Ok(()),
        );

        // 未设 UID 时返回空响应引导前端
        let empty = mgr.query_replies(&MyRepliesQueryReq::default()).unwrap();
        assert_eq!(empty.uid, "");
        assert_eq!(empty.total, Some(0));

        // 首次设 UID 并全量跑完 15 页 = 300 条
        let resp = mgr
            .handle_sync(&MySyncReq {
                uid: Some("88881234".to_string()),
                full: None,
                cancel: None,
            })
            .unwrap();
        assert_eq!(resp.uid, "88881234");
        let done = wait_until_idle(&mgr).await;
        assert!(!done.running);
        assert_eq!(done.added, 300);
        assert!(done.error.is_empty());
        assert!(done.text.contains("同步完成"));

        let meta = db.get_my_sync_meta("88881234").unwrap();
        assert!(meta.complete);
        assert_eq!(meta.nickname, "我自己_1234");
        assert_eq!(meta.next_page, 1);

        // 再次增量同步：第 1 页命中已有数据立刻停止，新增 0 条
        mgr.handle_sync(&MySyncReq::default()).unwrap();
        let inc = wait_until_idle(&mgr).await;
        assert_eq!(inc.added, 0);
        assert_eq!(inc.page, 1);

        // 查询第 1 页 + 游标翻页
        let q1 = mgr
            .query_replies(&MyRepliesQueryReq {
                limit: Some(20),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(q1.total, Some(300));
        assert_eq!(q1.items.len(), 20);
        assert!(q1.has_more);
        assert!(!q1.targets.as_ref().unwrap().is_empty());

        // 确认收到多条进度事件
        assert!(events.lock().unwrap().len() >= 3);
    }

    #[tokio::test]
    async fn test_mock_sync_cancel_and_resume_from_checkpoint() {
        let db = Arc::new(Database::open_in_memory().unwrap());
        let http = HttpClient::default_client().unwrap();

        // 每页延时 40ms，足够在中途触发取消并留下断点
        let mgr = MySyncManager::with_delay(
            Arc::clone(&db),
            http,
            true,
            "66669999".to_string(),
            (40, 40),
            |_| {},
            |_| Ok(()),
        );

        mgr.handle_sync(&MySyncReq {
            full: Some(true),
            ..Default::default()
        })
        .unwrap();

        tokio::time::sleep(Duration::from_millis(100)).await;
        mgr.handle_sync(&MySyncReq {
            cancel: Some(true),
            ..Default::default()
        })
        .unwrap();

        let stopped = wait_until_idle(&mgr).await;
        assert!(!stopped.running);
        assert!(stopped.text.contains("已停止"));
        let partial_meta = db.get_my_sync_meta("66669999").unwrap();
        assert!(!partial_meta.complete);
        assert!(partial_meta.next_page > 1);

        // 模拟加速续翻（再次同步应从断点继续补齐全部 300 条）
        let mgr_fast = MySyncManager::with_delay(
            Arc::clone(&db),
            HttpClient::default_client().unwrap(),
            true,
            "66669999".to_string(),
            (0, 0),
            |_| {},
            |_| Ok(()),
        );
        mgr_fast.handle_sync(&MySyncReq::default()).unwrap();
        let resumed = wait_until_idle(&mgr_fast).await;
        assert!(resumed.error.is_empty());
        assert_eq!(db.count_my_replies("66669999", "", "").unwrap(), 300);
        assert!(db.get_my_sync_meta("66669999").unwrap().complete);
    }

    #[test]
    fn test_start_sync_from_non_tokio_thread_does_not_panic() {
        // 回归测试：在无 Tokio 上下文的普通同步线程中触发同步不应 panic 闪退
        let db = Arc::new(Database::open_in_memory().unwrap());
        let http = HttpClient::default_client().unwrap();
        let mgr = MySyncManager::with_delay(
            Arc::clone(&db),
            http,
            true,
            "77778888".to_string(),
            (0, 0),
            |_| {},
            |_| Ok(()),
        );

        let mgr_c = mgr.clone();
        let handle = std::thread::spawn(move || {
            mgr_c
                .handle_sync(&MySyncReq::default())
                .expect("同步线程调用 handle_sync 不应失败")
        });
        let resp = handle.join().expect("同步线程不应发生 panic");
        assert_eq!(resp.uid, "77778888");

        for _ in 0..200 {
            if !mgr.sync_state().running {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!mgr.sync_state().running);
        assert_eq!(db.count_my_replies("77778888", "", "").unwrap(), 300);
    }
}
