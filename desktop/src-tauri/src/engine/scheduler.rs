//! 轮询调度、首轮基线与离线补漏语义、以及 24 小时帖子追加退避。
//!
//! 严格对齐 `core.py` 与 `docs/desktop-design.md` §7.6：
//! - `format_entry` 与 Python `core._add_item` 保持字节级一致；
//! - `process_emit` 完整保留按来源（skey）独立 seed 的三态语义：
//!   1. `first_ever`（`state.json` 中无此 skey）：取最近 10 条发 `History`，不弹通知不播报；
//!   2. 重启离线补漏（`state.json` 有此 skey 但本次运行未 seed）：差集全入列写库发 `New`，合并 1 条离线汇总通知；
//!   3. 稳态运行：差集发 `New`，超 `MERGE_LIMIT(8)` 合并 1 条，否则逐条弹通知；
//! - 股吧受控并发（并发度 2）、同花顺串行（并发度 1）、单来源异常绝不中断整轮；
//! - 24h 追加监视表仅存内存，遇反爬或失败按 `min(base * 2^streak, 7200)` 独立指数退避。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDateTime, TimeZone};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::crawler::guba::{
    collect_guba_items, complete_truncated, fetch_post_appends,
};
use crate::crawler::images::IMAGE_LIMIT_PER_ITEM;
use crate::crawler::ths::{complete_ths_truncated, fetch_ths_posts};
use crate::crawler::{parse_news_link, HttpClient};
use crate::engine::EngineShared;
use crate::models::{FocusItemPayload, MessageEntry, RawItem};
use crate::state_file::StateStore;

/// 内存保留的最大展示条目数（首屏与增量维护上限，更早历史按游标查库）。
pub const MAX_ROWS: usize = 1000;
/// 同一用户单轮新增超过此条数时合并为一条通知，否则逐条弹。
pub const MERGE_LIMIT: usize = 8;
/// 重启离线补漏最多往后翻的页数。
pub const BACKFILL_MAX_PAGES: u32 = 3;
/// 追加检查指数退避上限（2 小时）。
pub const APPEND_BACKOFF_CAP_SECS: u64 = 7200;
/// 股吧并发抓取信号量上限。
pub const GUBA_CONCURRENCY: usize = 2;
/// 同花顺并发抓取信号量上限。
pub const THS_CONCURRENCY: usize = 1;

/// 内存中的 24 小时帖子追加监视项（故意不落盘，重启由常规轮询自动重建）。
#[derive(Debug, Clone)]
pub struct AppendWatchEntry {
    pub uid: String,
    pub code: String,
    pub name: String,
    pub expires_at: i64,
}

/// 待触发的 Windows 原生通知请求。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmitToast {
    pub title: String,
    pub body: String,
    pub focus: Option<FocusItemPayload>,
}

/// 单次 `_emit` 的纯状态决策结果（便于脱离网络/SQLite 做单元测试）。
#[derive(Debug, Clone)]
pub enum EmitDecision {
    /// 无可入列的新条目。
    Empty,
    /// 来源真正首次监控：最近 10 条入历史，不弹通知、不语音播报。
    History(Vec<MessageEntry>),
    /// 离线补漏或稳态新动态。
    New {
        entries: Vec<MessageEntry>,
        backfill: bool,
        toasts: Vec<EmitToast>,
        should_speak: bool,
        status_text: String,
    },
}

fn take_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn raw_preview(raw: &RawItem) -> &str {
    if !raw.content.trim().is_empty() {
        raw.content.trim()
    } else if !raw.title.trim().is_empty() {
        raw.title.trim()
    } else {
        "(无正文)"
    }
}

/// 将抓取层 `RawItem` 加工为展示与落库成品 `MessageEntry`（与 Python `core._add_item` 字节级一致）。
pub fn format_entry(name: &str, raw: &RawItem) -> MessageEntry {
    let body_raw = if !raw.content.trim().is_empty() {
        raw.content.trim()
    } else {
        raw.title.trim()
    };

    let images: Vec<String> = raw
        .images
        .iter()
        .filter(|u| !u.trim().is_empty())
        .take(IMAGE_LIMIT_PER_ITEM)
        .cloned()
        .collect();
    let quote_images: Vec<String> = raw
        .quote_images
        .iter()
        .filter(|u| !u.trim().is_empty())
        .take(IMAGE_LIMIT_PER_ITEM)
        .cloned()
        .collect();

    let blank = if !images.is_empty() {
        "(图片)"
    } else {
        "(无正文)"
    };

    let content = if raw.kind == "评论" && !raw.ctx_text.is_empty() {
        let body = if body_raw.is_empty() { blank } else { body_raw };
        format!("[评论《{}》] {}", take_chars(&raw.ctx_text, 14), body)
    } else if matches!(raw.kind.as_str(), "转发" | "转推")
        && (!raw.ctx_user.is_empty() || !raw.ctx_text.is_empty())
    {
        let ctx_user = if raw.ctx_user.is_empty() {
            "?"
        } else {
            raw.ctx_user.as_str()
        };
        if !raw.ctx_text.is_empty() {
            format!(
                "[转发自 {}《{}》] {}",
                ctx_user,
                take_chars(&raw.ctx_text, 14),
                body_raw
            )
            .trim_end()
            .to_string()
        } else {
            format!("[转推自 {}] {}", ctx_user, body_raw)
                .trim_end()
                .to_string()
        }
    } else if body_raw.is_empty() {
        blank.to_string()
    } else {
        body_raw.to_string()
    };

    let content = content.replace(['\n', '\r'], " ").trim().to_string();
    let bar = if raw.bar.trim().is_empty() {
        "—".to_string()
    } else {
        raw.bar.clone()
    };
    let quote_user = raw.quote_user.trim().to_string();
    let quote_text = raw
        .quote_text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    MessageEntry {
        key: raw.key.clone(),
        name: name.to_string(),
        kind: raw.kind.clone(),
        icon: raw.icon.clone(),
        time: raw.time.clone(),
        bar,
        content,
        link: raw.link.clone(),
        quote_user,
        quote_text,
        images,
        quote_images,
    }
}

/// 追加检查连续失败时的指数退避间隔（封顶 2 小时）。
pub fn append_backoff_interval(base_secs: u64, fail_streak: u32) -> u64 {
    let shift = fail_streak.min(6);
    base_secs
        .saturating_mul(1u64 << shift)
        .min(APPEND_BACKOFF_CAP_SECS)
}

/// 纯函数 `_emit` 决策器：更新 `StateStore` 与 `seeded`，产出基线/补漏/稳态决策。
#[allow(clippy::too_many_arguments)]
pub fn process_emit(
    state: &mut StateStore,
    seeded: &mut HashSet<String>,
    existing_keys: &HashSet<String>,
    skey: &str,
    name: &str,
    raw_items: &[RawItem],
    muted: bool,
    notify_enabled: bool,
    tts_enabled: bool,
    now_hms: &str,
) -> EmitDecision {
    if raw_items.is_empty() {
        return EmitDecision::Empty;
    }

    let seen = state.seen_set(skey);
    let first_ever = !state.contains_source(skey);
    let mut new_raws: Vec<&RawItem> = raw_items
        .iter()
        .filter(|it| !seen.contains(&it.key))
        .collect();
    let incoming_keys: Vec<String> = raw_items.iter().map(|it| it.key.clone()).collect();
    state.record_keys(skey, &incoming_keys);

    if !seeded.contains(skey) {
        seeded.insert(skey.to_string());
        if first_ever {
            // 真正首次监控：按时间升序取最近 10 条作为基线，不弹通知不播报
            let mut sorted: Vec<&RawItem> = raw_items.iter().collect();
            sorted.sort_by(|a, b| a.time.cmp(&b.time).then_with(|| a.key.cmp(&b.key)));
            let start = sorted.len().saturating_sub(10);
            let mut local_seen = HashSet::new();
            let entries: Vec<MessageEntry> = sorted[start..]
                .iter()
                .filter(|it| !existing_keys.contains(&it.key) && local_seen.insert(it.key.as_str()))
                .map(|it| format_entry(name, it))
                .collect();
            return if entries.is_empty() {
                EmitDecision::Empty
            } else {
                EmitDecision::History(entries)
            };
        }
        // 重启离线补漏
        return build_new_decision(
            name,
            &mut new_raws,
            existing_keys,
            true,
            muted,
            notify_enabled,
            tts_enabled,
            now_hms,
        );
    }

    // 稳态新动态
    build_new_decision(
        name,
        &mut new_raws,
        existing_keys,
        false,
        muted,
        notify_enabled,
        tts_enabled,
        now_hms,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_new_decision(
    name: &str,
    new_raws: &mut [&RawItem],
    existing_keys: &HashSet<String>,
    backfill: bool,
    muted: bool,
    notify_enabled: bool,
    tts_enabled: bool,
    now_hms: &str,
) -> EmitDecision {
    if new_raws.is_empty() {
        return EmitDecision::Empty;
    }
    new_raws.sort_by(|a, b| a.time.cmp(&b.time).then_with(|| a.key.cmp(&b.key)));

    let mut local_seen = HashSet::new();
    let mut fresh_pairs: Vec<(&RawItem, MessageEntry)> = Vec::new();
    for raw in new_raws.iter().copied() {
        if existing_keys.contains(&raw.key) || !local_seen.insert(raw.key.as_str()) {
            continue;
        }
        fresh_pairs.push((raw, format_entry(name, raw)));
    }
    if fresh_pairs.is_empty() {
        return EmitDecision::Empty;
    }

    let count = fresh_pairs.len();
    let entries: Vec<MessageEntry> = fresh_pairs.iter().map(|(_, e)| e.clone()).collect();

    if muted {
        return EmitDecision::New {
            entries,
            backfill,
            toasts: Vec::new(),
            should_speak: false,
            status_text: format!("🔕 {} 新增 {} 条（静音·仅入列）· {}", name, count, now_hms),
        };
    }

    let mut toasts = Vec::new();
    if notify_enabled {
        if backfill {
            let (last_raw, last_entry) = fresh_pairs.last().expect("非空");
            toasts.push(EmitToast {
                title: format!("【{}】离线期间 {} 条新动态", name, count),
                body: take_chars(&format!("最新：{}", raw_preview(last_raw)), 80),
                focus: Some(FocusItemPayload {
                    key: last_entry.key.clone(),
                    name: last_entry.name.clone(),
                    time: last_entry.time.clone(),
                }),
            });
        } else if count > MERGE_LIMIT {
            let (last_raw, last_entry) = fresh_pairs.last().expect("非空");
            toasts.push(EmitToast {
                title: format!("【{}】{} 条新动态", name, count),
                body: take_chars(&format!("最新：{}", raw_preview(last_raw)), 80),
                focus: Some(FocusItemPayload {
                    key: last_entry.key.clone(),
                    name: last_entry.name.clone(),
                    time: last_entry.time.clone(),
                }),
            });
        } else {
            for (raw, entry) in &fresh_pairs {
                let title = format!("{} {} · {}", raw.icon, raw.kind, name);
                let body = if raw.kind == "评论" && !raw.ctx_text.is_empty() {
                    format!("评论《{}》：{}", take_chars(&raw.ctx_text, 18), raw_preview(raw))
                } else {
                    raw_preview(raw).to_string()
                };
                toasts.push(EmitToast {
                    title,
                    body: take_chars(&body, 120),
                    focus: Some(FocusItemPayload {
                        key: entry.key.clone(),
                        name: entry.name.clone(),
                        time: entry.time.clone(),
                    }),
                });
            }
        }
    }

    let status_text = if backfill {
        format!("{} 补回离线期间 {} 条 · {}", name, count, now_hms)
    } else {
        format!("{} 新增 {} 条 · {}", name, count, now_hms)
    };

    EmitDecision::New {
        entries,
        backfill,
        toasts,
        should_speak: tts_enabled,
        status_text,
    }
}

fn parse_local_timestamp(time_str: &str) -> Option<i64> {
    let naive = NaiveDateTime::parse_from_str(time_str.trim(), "%Y-%m-%d %H:%M:%S").ok()?;
    Local
        .from_local_datetime(&naive)
        .single()
        .or_else(|| Local.from_local_datetime(&naive).earliest())
        .map(|dt| dt.timestamp())
}

fn register_append_watch(
    watch: &mut HashMap<String, AppendWatchEntry>,
    uid: &str,
    name: &str,
    items: &[RawItem],
    window_secs: i64,
) {
    let now_ts = Local::now().timestamp();
    for it in items {
        if !matches!(it.kind.as_str(), "发帖" | "转发") {
            continue;
        }
        let Some((code, post_id)) = parse_news_link(&it.link) else {
            continue;
        };
        if post_id.is_empty() || watch.contains_key(&post_id) {
            continue;
        }
        let Some(published) = parse_local_timestamp(&it.time) else {
            continue;
        };
        if now_ts - published > window_secs {
            continue;
        }
        watch.insert(
            post_id,
            AppendWatchEntry {
                uid: uid.to_string(),
                code,
                name: name.to_string(),
                expires_at: published + window_secs,
            },
        );
    }
}

fn jitter_duration(min_ms: u64, max_ms: u64) -> Duration {
    use rand::Rng;
    let ms = if min_ms >= max_ms {
        min_ms
    } else {
        rand::thread_rng().gen_range(min_ms..=max_ms)
    };
    Duration::from_millis(ms)
}

async fn sleep_cancellable(cancel: &CancellationToken, dur: Duration) -> bool {
    tokio::select! {
        _ = cancel.cancelled() => true,
        _ = tokio::time::sleep(dur) => false,
    }
}

/// 启动实时轮询主循环（运行在独立的 Tokio 异步任务中）。
pub(crate) async fn run_live_loop(shared: Arc<EngineShared>, cancel: CancellationToken) {
    let guba_sem = Arc::new(Semaphore::new(GUBA_CONCURRENCY));
    let ths_sem = Arc::new(Semaphore::new(THS_CONCURRENCY));

    let mut first_cycle = true;
    let mut last_ths = Instant::now();
    let mut last_append_check = Instant::now();
    let mut append_fail_streak: u32 = 0;
    let mut append_watch: HashMap<String, AppendWatchEntry> = HashMap::new();

    while !cancel.is_cancelled() {
        let (raw_cfg, app_cfg) = shared.current_configs();
        let mut any_success = false;

        // 1) 股吧用户：受控并发度 2，单用户异常绝不中断整轮
        let guba_users: Vec<(String, String, bool)> = raw_cfg
            .users
            .iter()
            .filter_map(|u| {
                let uid = u.uid.trim();
                if uid.is_empty() {
                    return None;
                }
                let name = u
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(uid)
                    .to_string();
                Some((uid.to_string(), name, u.check_appends.unwrap_or(false)))
            })
            .collect();

        if !guba_users.is_empty() {
            let mut join_set = tokio::task::JoinSet::new();
            let http: HttpClient = shared.http.clone();
            let monitor_posts = app_cfg.monitor_posts;
            let monitor_replies = app_cfg.monitor_replies;

            for (uid, name, check_appends) in guba_users {
                let sem = Arc::clone(&guba_sem);
                let http = http.clone();
                let shared_c = Arc::clone(&shared);
                let cancel_c = cancel.clone();

                join_set.spawn(async move {
                    let permit_res = tokio::select! {
                        _ = cancel_c.cancelled() => return None,
                        p = sem.acquire_owned() => p,
                    };
                    let Ok(_permit) = permit_res else {
                        return None;
                    };

                    if cancel_c.is_cancelled() {
                        return None;
                    }

                    let (backfill, first_ever, seen) = shared_c.prepare_source_fetch(&uid);
                    let seen_for_pages = if backfill {
                        seen.clone()
                    } else {
                        HashSet::new()
                    };
                    let max_pages = if backfill { BACKFILL_MAX_PAGES } else { 1 };

                    let res = collect_guba_items(
                        &http,
                        &uid,
                        monitor_posts,
                        monitor_replies,
                        &seen_for_pages,
                        max_pages,
                    )
                    .await;

                    let out = match res {
                        Ok(mut items) => {
                            if !items.is_empty() {
                                let max_count = if first_ever { Some(10) } else { None };
                                let errs =
                                    complete_truncated(&http, &mut items, &seen, max_count).await;
                                if let Some((_, err_msg)) = errs.first() {
                                    shared_c.set_status(format!(
                                        "取 {} 全文失败：{}",
                                        name,
                                        take_chars(err_msg, 80)
                                    ));
                                }
                            }
                            Some(Ok((uid, name, check_appends, items)))
                        }
                        Err(e) => {
                            shared_c.set_status(format!("抓取 {} 失败：{}", name, e));
                            Some(Err(()))
                        }
                    };

                    let _ = sleep_cancellable(&cancel_c, jitter_duration(800, 1800)).await;
                    out
                });
            }

            let window_secs = (app_cfg.append_window_hours as i64) * 3600;
            while let Some(joined) = join_set.join_next().await {
                if let Ok(Some(Ok((uid, name, check_appends, items)))) = joined {
                    any_success = true;
                    if !items.is_empty() {
                        shared.commit_emit(&uid, &name, &items);
                        if check_appends {
                            register_append_watch(
                                &mut append_watch,
                                &uid,
                                &name,
                                &items,
                                window_secs,
                            );
                        }
                    }
                }
            }
        }

        if cancel.is_cancelled() {
            break;
        }

        // 2) 同花顺社区：独立慢节奏，并发度 1
        let ths_interval = Duration::from_secs(app_cfg.ths_poll_interval_seconds);
        if !raw_cfg.ths_users.is_empty() && (first_cycle || last_ths.elapsed() >= ths_interval) {
            last_ths = Instant::now();
            for hu in &raw_cfg.ths_users {
                if cancel.is_cancelled() {
                    break;
                }
                let uid = hu.uid.trim();
                if uid.is_empty() || !uid.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                let name = hu
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        let tail: String = uid
                            .chars()
                            .rev()
                            .take(4)
                            .collect::<String>()
                            .chars()
                            .rev()
                            .collect();
                        format!("同花顺{}", tail)
                    });
                let skey = format!("ths:{}", uid);

                let permit_res = tokio::select! {
                    _ = cancel.cancelled() => break,
                    p = ths_sem.acquire() => p,
                };
                let Ok(_permit) = permit_res else {
                    break;
                };

                let (_, _, seen) = shared.prepare_source_fetch(&skey);
                match fetch_ths_posts(&shared.http, uid).await {
                    Ok(mut items) => {
                        any_success = true;
                        if !items.is_empty() {
                            let errs =
                                complete_ths_truncated(&shared.http, &mut items, &seen).await;
                            if let Some((_, err_msg)) = errs.first() {
                                shared.set_status(format!(
                                    "取 {} 同花顺全文失败：{}",
                                    name,
                                    take_chars(err_msg, 80)
                                ));
                            }
                            shared.commit_emit(&skey, &name, &items);
                        }
                    }
                    Err(e) => {
                        shared.set_status(format!(
                            "抓同花顺 {} 失败：{}",
                            name,
                            take_chars(&e.to_string(), 80)
                        ));
                    }
                }
                if sleep_cancellable(&cancel, jitter_duration(800, 1800)).await {
                    break;
                }
            }
        }

        if cancel.is_cancelled() {
            break;
        }

        // 3) 24 小时帖子追加检查：独立节奏与指数退避
        let append_interval = Duration::from_secs(append_backoff_interval(
            app_cfg.append_check_interval_seconds,
            append_fail_streak,
        ));
        if !append_watch.is_empty()
            && (first_cycle || last_append_check.elapsed() >= append_interval)
        {
            last_append_check = Instant::now();
            let now_ts = Local::now().timestamp();
            append_watch.retain(|_, w| w.expires_at > now_ts);

            let watch_keys: Vec<String> = append_watch.keys().cloned().collect();
            let window_secs = (app_cfg.append_window_hours as i64) * 3600;
            let mut had_failure = false;

            for post_id in watch_keys {
                if cancel.is_cancelled() {
                    break;
                }
                let Some(w) = append_watch.get(&post_id).cloned() else {
                    continue;
                };
                match fetch_post_appends(&shared.http, &w.code, &post_id).await {
                    Ok(items) => {
                        any_success = true;
                        if !items.is_empty() {
                            let ap_skey = format!("ap:{}", post_id);
                            shared.commit_emit(&ap_skey, &w.name, &items);
                            if let Some(entry) = append_watch.get_mut(&post_id) {
                                entry.expires_at = Local::now().timestamp() + window_secs;
                            }
                        }
                    }
                    Err(e) => {
                        had_failure = true;
                        shared.set_status(format!(
                            "查追加 {} 失败：{}",
                            w.name,
                            take_chars(&e.to_string(), 80)
                        ));
                    }
                }
                if sleep_cancellable(&cancel, jitter_duration(2000, 4000)).await {
                    break;
                }
            }

            if had_failure {
                append_fail_streak = (append_fail_streak + 1).min(6);
                shared.set_status(format!(
                    "查追加连续失败，已自动放慢检查频率（退避第 {} 级）",
                    append_fail_streak
                ));
            } else if append_fail_streak > 0 {
                append_fail_streak = 0;
            }
        }

        // 4) 按需落盘脏 state.json 并刷新状态
        shared.flush_state_if_dirty();
        first_cycle = false;
        let now_hms = Local::now().format("%H:%M:%S").to_string();
        shared.mark_cycle_done(now_hms.clone(), any_success);
        shared.set_status(format!("上次检查 {} · 运行中", now_hms));

        if sleep_cancellable(&cancel, Duration::from_secs(app_cfg.poll_interval_seconds)).await {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn make_raw(key: &str, kind: &str, time: &str, content: &str) -> RawItem {
        RawItem {
            key: key.to_string(),
            kind: kind.to_string(),
            icon: match kind {
                "评论" => "💬",
                "转发" => "🔁",
                "追加" => "📌",
                _ => "📝",
            }
            .to_string(),
            time: time.to_string(),
            title: String::new(),
            content: content.to_string(),
            bar: "中际旭创".to_string(),
            ctx_user: String::new(),
            ctx_text: String::new(),
            link: format!("https://guba.eastmoney.com/news,300308,{}.html", key),
            quote_user: String::new(),
            quote_text: String::new(),
            images: Vec::new(),
            quote_images: Vec::new(),
            ths_content_id: None,
        }
    }

    #[test]
    fn test_format_entry_matches_python_rules() {
        // 1. 评论拼接 14 字前缀 + 换行转空格
        let mut r = make_raw("R1", "评论", "2026-09-10 10:00:00", "第一行\n第二行");
        r.ctx_text = "一二三四五六七八九十甲乙丙丁戊己".into();
        r.quote_user = " 股友A ".into();
        r.quote_text = "原话\n多  空格".into();
        let e = format_entry("老船长", &r);
        assert_eq!(e.content, "[评论《一二三四五六七八九十甲乙丙丁》] 第一行 第二行");
        assert_eq!(e.quote_user, "股友A");
        assert_eq!(e.quote_text, "原话 多 空格");

        // 2. 纯图发帖正文为 "(图片)"，空 bar 为 "—"
        let mut img_only = make_raw("P2", "发帖", "2026-09-10 10:01:00", "");
        img_only.bar = String::new();
        img_only.images = vec!["https://gbres.dfcfw.com/1.jpg".into()];
        let e2 = format_entry("老船长", &img_only);
        assert_eq!(e2.content, "(图片)");
        assert_eq!(e2.bar, "—");

        // 3. 转发拼接来源人与标题
        let mut fwd = make_raw("P3", "转发", "2026-09-10 10:02:00", "不错");
        fwd.ctx_user = "宏观小酒馆".into();
        fwd.ctx_text = "九月降准复盘".into();
        let e3 = format_entry("半仓过节", &fwd);
        assert_eq!(e3.content, "[转发自 宏观小酒馆《九月降准复盘》] 不错");
    }

    #[test]
    fn test_process_emit_three_states_and_merge_limit() {
        let mut state = StateStore::empty(PathBuf::from("unused.json"));
        let mut seeded = HashSet::new();
        let existing = HashSet::new();

        // 1) first_ever：15 条只取最新 10 条发 History，不弹通知
        let batch1: Vec<RawItem> = (1..=15)
            .map(|i| {
                make_raw(
                    &format!("P{:02}", i),
                    "发帖",
                    &format!("2026-09-10 10:{:02}:00", i),
                    &format!("内容{}", i),
                )
            })
            .collect();
        let d1 = process_emit(
            &mut state,
            &mut seeded,
            &existing,
            "1001",
            "甲",
            &batch1,
            false,
            true,
            true,
            "10:15:00",
        );
        match d1 {
            EmitDecision::History(list) => {
                assert_eq!(list.len(), 10);
                assert_eq!(list[0].key, "P06");
                assert_eq!(list[9].key, "P15");
            }
            other => panic!("期望 History，实际为 {:?}", other),
        }

        // 2) 重启后 seeded 清空但 state 仍在 → 离线补漏，2 条新动态合并 1 条离线通知
        seeded.clear();
        let mut batch2 = batch1.clone();
        batch2.push(make_raw("P16", "发帖", "2026-09-10 10:16:00", "离线1"));
        batch2.push(make_raw("P17", "发帖", "2026-09-10 10:17:00", "离线2"));
        let d2 = process_emit(
            &mut state,
            &mut seeded,
            &existing,
            "1001",
            "甲",
            &batch2,
            false,
            true,
            true,
            "10:20:00",
        );
        match d2 {
            EmitDecision::New {
                entries,
                backfill,
                toasts,
                should_speak,
                ..
            } => {
                assert!(backfill);
                assert_eq!(entries.len(), 2);
                assert_eq!(toasts.len(), 1);
                assert!(toasts[0].title.contains("离线期间 2 条"));
                assert_eq!(toasts[0].focus.as_ref().unwrap().key, "P17");
                assert!(should_speak);
            }
            other => panic!("期望 backfill New，实际为 {:?}", other),
        }

        // 3) 稳态运行：3 条逐条弹通知
        let batch3 = vec![
            make_raw("P18", "发帖", "2026-09-10 10:18:00", "稳态1"),
            make_raw("P19", "发帖", "2026-09-10 10:19:00", "稳态2"),
            make_raw("P20", "发帖", "2026-09-10 10:20:00", "稳态3"),
        ];
        let d3 = process_emit(
            &mut state,
            &mut seeded,
            &existing,
            "1001",
            "甲",
            &batch3,
            false,
            true,
            false,
            "10:21:00",
        );
        match d3 {
            EmitDecision::New {
                entries,
                backfill,
                toasts,
                should_speak,
                ..
            } => {
                assert!(!backfill);
                assert_eq!(entries.len(), 3);
                assert_eq!(toasts.len(), 3);
                assert!(!should_speak);
            }
            other => panic!("期望稳态 New，实际为 {:?}", other),
        }

        // 4) 稳态运行超过 MERGE_LIMIT(8)：9 条合并为 1 条通知
        let batch4: Vec<RawItem> = (21..=29)
            .map(|i| {
                make_raw(
                    &format!("P{}", i),
                    "发帖",
                    &format!("2026-09-10 10:{:02}:00", i),
                    &format!("突发{}", i),
                )
            })
            .collect();
        let d4 = process_emit(
            &mut state,
            &mut seeded,
            &existing,
            "1001",
            "甲",
            &batch4,
            false,
            true,
            true,
            "10:30:00",
        );
        match d4 {
            EmitDecision::New {
                entries, toasts, ..
            } => {
                assert_eq!(entries.len(), 9);
                assert_eq!(toasts.len(), 1);
                assert!(toasts[0].title.contains("9 条新动态"));
            }
            other => panic!("期望合并通知，实际为 {:?}", other),
        }
    }

    #[test]
    fn test_append_backoff_interval_curve() {
        assert_eq!(append_backoff_interval(300, 0), 300);
        assert_eq!(append_backoff_interval(300, 1), 600);
        assert_eq!(append_backoff_interval(300, 2), 1200);
        assert_eq!(append_backoff_interval(300, 3), 2400);
        assert_eq!(append_backoff_interval(300, 4), 4800);
        assert_eq!(append_backoff_interval(300, 5), 7200);
        assert_eq!(append_backoff_interval(300, 10), 7200);
    }
}
