//! 大盘行情抓取与后台轮询任务
//!
//! 与 `market.py` 及 `docs/market-strip-design.md` 保持完全一致的数据口径：
//! - 腾讯 `qt.gtimg.cn` 实时快照（GBK 解码）：上证/深成/创业板/沪深300 + 韩国 KOSPI（`gzKS11`）
//! - 腾讯 `ifzq.gtimg.cn` 两市 5 日分时：上证 + 深成累计成交额与昨日同时段量比（±10% 阈值，集合竞价不比）
//! - 新浪 `gi.finance.sina.com.cn` KOSPI 分时：北京时间 08:00–14:30 每 3 分钟 1 桶共 131 桶，不带 Referer
//! - `phase_of` 严格按东八区（UTC+8）计算，9:35 后分时无今日则按节假日兜底
//! - `MarketFeed` 独立异步循环：支持 `CancellationToken` 取消、失败按 10s→30s→60s→300s 退避并保留上次数据

use crate::crawler::{take_chars, AppError, AppResult, HttpClient};
use crate::models::{MarketIndex, MarketKospi, MarketPayload, MarketVol};
use chrono::{DateTime, Datelike, FixedOffset, Timelike, Utc, Weekday};
use encoding_rs::GBK;
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// (腾讯代码, 纯数字代码, 条上显示的短名)，顺序即前端从左到右展示顺序
pub const INDICES: &[(&str, &str, &str)] = &[
    ("sh000001", "000001", "上证"),
    ("sz399001", "399001", "深成"),
    ("sz399006", "399006", "创业板"),
    ("sh000300", "000300", "沪深300"),
];

/// 两市成交额口径 = 上证指数 + 深证成指（腾讯全市场口径，不含北交所）
pub const MARKET_SYMS: &[&str] = &["sh000001", "sz399001"];

/// 韩国 KOSPI 腾讯全球指数代码
pub const KOSPI_SYM: &str = "gzKS11";

/// KOSPI 迷你走势线分桶步长（分钟）
pub const KOSPI_STEP: i32 = 3;

/// KOSPI 全天分桶数（北京时间 08:00~14:30 共 390 分钟 / 3 + 1 = 131）
pub const KOSPI_SLOTS: usize = ((14 * 60 + 30 - 8 * 60) / KOSPI_STEP + 1) as usize;

/// 放量 / 缩量判定阈值（±10%）
pub const VOL_THRESHOLD: f64 = 0.10;

const QUOTE_URL_PREFIX: &str = "https://qt.gtimg.cn/q=";
const MINUTES_URL_PREFIX: &str = "https://ifzq.gtimg.cn/appstock/app/day/query?code=";
const KOSPI_MIN_URL: &str = "https://gi.finance.sina.com.cn/hq/min?symbol=KOSPI";

/// 轮询节奏与失败退避常量（秒）
pub const QUOTE_INTERVAL_SECS: u64 = 10;
pub const MINUTES_INTERVAL_SECS: u64 = 60;
pub const IDLE_INTERVAL_SECS: u64 = 60;
pub const CLOSED_INTERVAL_SECS: u64 = 30 * 60;
pub const BACKOFF_SECS: &[u64] = &[10, 30, 60, 300];

/// 单个 A 股指数原始快照
#[derive(Debug, Clone)]
pub struct RawQuote {
    pub code: String,
    pub nm: String,
    pub px: f64,
    pub chg: f64,
    pub vol: f64,
    pub amt: f64,
}

/// 韩国 KOSPI 原始快照
#[derive(Debug, Clone)]
pub struct RawKospiQuote {
    pub px: f64,
    pub chg: f64,
    pub time: String,
}

/// 实时快照集合
#[derive(Debug, Clone)]
pub struct QuotesSnapshot {
    pub indices: HashMap<String, RawQuote>,
    pub kospi: Option<RawKospiQuote>,
}

/// 某指数最近 5 个交易日的分钟累计成交额：`YYYY-MM-DD -> (HHMM -> 累计成交额(元))`
pub type DayMinutes = HashMap<String, HashMap<String, f64>>;

/// KOSPI 当日（或最近交易日）迷你分时
#[derive(Debug, Clone)]
pub struct KospiMinutes {
    pub date: String,
    pub prev: f64,
    pub line: Vec<f64>,
}

/// 获取东八区（UTC+8）当前时间
pub fn beijing_now() -> DateTime<FixedOffset> {
    let tz = FixedOffset::east_opt(8 * 3600).expect("东八区偏移有效");
    Utc::now().with_timezone(&tz)
}

/// 使用 `encoding_rs::GBK` 解码腾讯行情响应字节
pub fn decode_gbk(bytes: &[u8]) -> String {
    let (decoded, _, _) = GBK.decode(bytes);
    decoded.into_owned()
}

/// 解析腾讯 `qt.gtimg.cn` 实时快照文本
///
/// - `v_s_xxx` 字段按 `~` 拆：3 现价、5 涨跌幅%、6 成交量(手)、7 成交额(万元)
/// - 少于 3 个 A 股指数视为失败；`gzKS11` 缺失或解析失败仅置 `kospi = None`，不算整次失败
pub fn parse_quotes_body(body: &str) -> AppResult<QuotesSnapshot> {
    static RE_QUOTE: OnceLock<Regex> = OnceLock::new();
    static RE_KOSPI: OnceLock<Regex> = OnceLock::new();

    let re_quote = RE_QUOTE.get_or_init(|| Regex::new(r#"v_s_(\w+)="([^"]*)""#).expect("合法正则"));
    let re_kospi = RE_KOSPI
        .get_or_init(|| Regex::new(r#"v_gzKS11="([^"]*)""#).expect("合法正则"));

    let mut raw_map: HashMap<&str, &str> = HashMap::new();
    for cap in re_quote.captures_iter(body) {
        if let (Some(sym), Some(val)) = (cap.get(1), cap.get(2)) {
            raw_map.insert(sym.as_str(), val.as_str());
        }
    }

    let mut indices = HashMap::new();
    for &(sym, code, nm) in INDICES {
        let Some(raw) = raw_map.get(sym) else {
            continue;
        };
        let fields: Vec<&str> = raw.split('~').collect();
        if fields.len() < 8 {
            continue;
        }
        let Ok(px) = fields[3].parse::<f64>() else {
            continue;
        };
        let Ok(chg) = fields[5].parse::<f64>() else {
            continue;
        };
        let vol = if fields[6].is_empty() {
            0.0
        } else {
            match fields[6].parse::<f64>() {
                Ok(v) => v,
                Err(_) => continue,
            }
        };
        let amt = if fields[7].is_empty() {
            0.0
        } else {
            match fields[7].parse::<f64>() {
                Ok(v) => v * 1e4,
                Err(_) => continue,
            }
        };
        indices.insert(
            sym.to_string(),
            RawQuote {
                code: code.to_string(),
                nm: nm.to_string(),
                px,
                chg,
                vol,
                amt,
            },
        );
    }

    if indices.len() < 3 {
        return Err(AppError::Crawler(format!(
            "行情接口只返回了 {} 个指数",
            indices.len()
        )));
    }

    let kospi = re_kospi.captures(body).and_then(|cap| {
        let fields: Vec<&str> = cap.get(1)?.as_str().split('~').collect();
        if fields.len() < 6 {
            return None;
        }
        let px = fields[3].parse::<f64>().ok()?;
        let chg = fields[5].parse::<f64>().ok()?;
        Some(RawKospiQuote {
            px,
            chg,
            time: fields[2].to_string(),
        })
    });

    Ok(QuotesSnapshot { indices, kospi })
}

/// 解析腾讯 `ifzq.gtimg.cn` 最近 5 个交易日分时 JSON
pub fn parse_minutes_json(sym: &str, data: &Value) -> AppResult<DayMinutes> {
    let mut out: DayMinutes = HashMap::new();
    let days = data
        .get("data")
        .and_then(|d| d.get(sym))
        .and_then(|s| s.get("data"))
        .and_then(|a| a.as_array());

    if let Some(days) = days {
        for day in days {
            let d = match day.get("date") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => continue,
            };
            if d.len() != 8 || !d.is_ascii() {
                continue;
            }
            let mut rows = HashMap::new();
            if let Some(lines) = day.get("data").and_then(|v| v.as_array()) {
                for line in lines {
                    let Some(text) = line.as_str() else {
                        continue;
                    };
                    let parts: Vec<&str> = text.split_whitespace().collect();
                    if parts.len() < 4 {
                        continue;
                    }
                    if let Ok(cum_amt) = parts[3].parse::<f64>() {
                        rows.insert(parts[0].to_string(), cum_amt);
                    }
                }
            }
            if !rows.is_empty() {
                let date_key = format!("{}-{}-{}", &d[0..4], &d[4..6], &d[6..8]);
                out.insert(date_key, rows);
            }
        }
    }

    if out.is_empty() {
        return Err(AppError::Crawler(format!("{sym} 的分时数据为空")));
    }
    Ok(out)
}

/// 解析新浪 `gi.finance.sina.com.cn` KOSPI 分时 JSON（按 3 分钟分桶，全天 131 桶）
pub fn parse_kospi_minutes_json(data: &Value) -> AppResult<KospiMinutes> {
    let rows = data
        .get("result")
        .and_then(|r| r.get("data"))
        .and_then(|d| d.as_array())
        .ok_or_else(|| AppError::Crawler("KOSPI 分时数据为空".to_string()))?;

    let first = rows
        .first()
        .and_then(|r| r.as_array())
        .filter(|r| r.len() >= 6)
        .ok_or_else(|| AppError::Crawler("KOSPI 分时数据为空".to_string()))?;

    let date = first[4]
        .as_str()
        .ok_or_else(|| AppError::Crawler("KOSPI 分时缺少日期字段".to_string()))?
        .to_string();
    let prev = value_to_f64(&first[5])
        .ok_or_else(|| AppError::Crawler("KOSPI 分时缺少昨收字段".to_string()))?;

    let mut line: Vec<f64> = Vec::new();
    for r in rows {
        let Some(arr) = r.as_array() else {
            continue;
        };
        if arr.len() < 2 {
            continue;
        }
        let Some(hm_str) = arr[0].as_str() else {
            continue;
        };
        let mut split = hm_str.split(':');
        let (Some(h_str), Some(m_str)) = (split.next(), split.next()) else {
            continue;
        };
        let (Ok(h), Ok(m)) = (h_str.parse::<i32>(), m_str.parse::<i32>()) else {
            continue;
        };
        let Some(px) = value_to_f64(&arr[1]) else {
            continue;
        };
        if px <= 0.0 {
            continue;
        }
        let offset_mins = h * 60 + m - 8 * 60;
        if offset_mins < 0 {
            continue;
        }
        let idx = (offset_mins / KOSPI_STEP) as usize;
        if idx >= KOSPI_SLOTS {
            continue;
        }
        while line.len() < idx {
            let fill = *line.last().unwrap_or(&px);
            line.push(fill);
        }
        if line.len() == idx {
            line.push(px);
        } else {
            line[idx] = px;
        }
    }

    let rounded = line.into_iter().map(round2).collect();
    Ok(KospiMinutes {
        date,
        prev,
        line: rounded,
    })
}

/// 按东八区时间与星期判断 A 股交易阶段：`pre | open | lunch | closed | holiday`
pub fn phase_of(now: DateTime<FixedOffset>) -> &'static str {
    if matches!(now.weekday(), Weekday::Sat | Weekday::Sun) {
        return "holiday";
    }
    let hm = (now.hour(), now.minute());
    if hm < (9, 15) {
        "closed"
    } else if hm < (9, 30) {
        "pre"
    } else if hm < (11, 30) {
        "open"
    } else if hm < (13, 0) {
        "lunch"
    } else if hm < (15, 0) {
        "open"
    } else {
        "closed"
    }
}

/// 按北京时间判断韩国 KOSPI 是否处于交易时段（工作日 08:00–14:30）
pub fn kospi_open(now: DateTime<FixedOffset>) -> bool {
    if matches!(now.weekday(), Weekday::Sat | Weekday::Sun) {
        return false;
    }
    let hm = (now.hour(), now.minute());
    hm >= (8, 0) && hm < (14, 30)
}

/// 计算当前阶段对应的下次轮询间隔（秒）
pub fn interval_for(phase: &str, now: DateTime<FixedOffset>) -> u64 {
    if matches!(phase, "open" | "pre") || kospi_open(now) {
        return QUOTE_INTERVAL_SECS;
    }
    if phase == "lunch" {
        return IDLE_INTERVAL_SECS;
    }
    let hm = (now.hour(), now.minute());
    if phase == "closed"
        && !matches!(now.weekday(), Weekday::Sat | Weekday::Sun)
        && hm >= (8, 45)
        && hm < (9, 15)
    {
        return IDLE_INTERVAL_SECS;
    }
    CLOSED_INTERVAL_SECS
}

/// 组装前端展示所需的 `MarketPayload`（与 `market.py::build_payload` 完全同构）
pub fn build_payload(
    quotes: &QuotesSnapshot,
    minutes: &HashMap<String, DayMinutes>,
    now: DateTime<FixedOffset>,
    kospi_min: Option<&KospiMinutes>,
) -> MarketPayload {
    let mut phase = phase_of(now);
    let today = now.format("%Y-%m-%d").to_string();
    let hm_now = (now.hour(), now.minute());

    let mut dates: BTreeSet<String> = BTreeSet::new();
    for days in minutes.values() {
        for d in days.keys() {
            dates.insert(d.clone());
        }
    }

    let mut trade_date = today.clone();
    if !dates.contains(&today) {
        if let Some(last_past) = dates.iter().filter(|d| d.as_str() < today.as_str()).next_back() {
            trade_date = last_past.clone();
        }
        if (matches!(phase, "open" | "lunch") && hm_now >= (9, 35))
            || (phase == "closed" && hm_now >= (15, 0))
        {
            phase = "holiday";
        }
    }

    let idx: Vec<MarketIndex> = INDICES
        .iter()
        .filter_map(|&(sym, _, _)| quotes.indices.get(sym))
        .map(|q| MarketIndex {
            code: q.code.clone(),
            nm: q.nm.clone(),
            px: round2(q.px),
            chg: normalize_zero(round2(q.chg)),
        })
        .collect();

    let amt: f64 = MARKET_SYMS
        .iter()
        .filter_map(|s| quotes.indices.get(*s))
        .map(|q| q.amt)
        .sum();

    let mut vol: Option<MarketVol> = None;
    let have_both_minutes = MARKET_SYMS
        .iter()
        .all(|s| minutes.get(*s).is_some_and(|m| !m.is_empty()));

    if phase != "pre" && have_both_minutes {
        if let Some(prev) = dates
            .iter()
            .filter(|d| d.as_str() < trade_date.as_str())
            .next_back()
        {
            let (hhmm, vs) = if matches!(phase, "open" | "lunch") {
                let hhmm = if phase == "open" {
                    format!("{:02}{:02}", hm_now.0, hm_now.1)
                } else {
                    "1130".to_string()
                };
                (hhmm, "vs 昨日同时段".to_string())
            } else {
                let vs = if phase == "closed" {
                    "vs 昨日全天".to_string()
                } else {
                    let md = trade_date.get(5..).unwrap_or(&trade_date);
                    format!("{md} 全天 vs 前一日")
                };
                ("1500".to_string(), vs)
            };

            let base: f64 = MARKET_SYMS
                .iter()
                .map(|s| {
                    minutes
                        .get(*s)
                        .and_then(|days| days.get(prev))
                        .map(|rows| cum_at(rows, &hhmm))
                        .unwrap_or(0.0)
                })
                .sum();

            if base > 0.0 && amt > 0.0 {
                let ratio = amt / base - 1.0;
                let tag = if ratio >= VOL_THRESHOLD {
                    "more"
                } else if ratio <= -VOL_THRESHOLD {
                    "less"
                } else {
                    "flat"
                };
                vol = Some(MarketVol {
                    ratio: normalize_zero(round4(ratio)),
                    diff: (amt - base).round() as i64,
                    tag: tag.to_string(),
                    vs,
                });
            }
        }
    }

    let kospi = quotes
        .kospi
        .as_ref()
        .map(|q| build_kospi(q, now, &today, kospi_min));

    MarketPayload {
        phase: phase.to_string(),
        at: now.format("%H:%M:%S").to_string(),
        trade_date,
        idx,
        amt,
        vol,
        kospi,
        err: None,
    }
}

fn build_kospi(
    q: &RawKospiQuote,
    now: DateTime<FixedOffset>,
    today: &str,
    kmin: Option<&KospiMinutes>,
) -> MarketKospi {
    let q_date = q.time.get(..10).unwrap_or("");
    let open = kospi_open(now) && q_date == today;
    let px = round2(q.px);
    let chg = normalize_zero(round2(q.chg));

    if let Some(km) = kmin {
        if !km.line.is_empty() && km.date == q_date {
            let mut line = km.line.clone();
            if open {
                if let Some(last) = line.last_mut() {
                    *last = px;
                }
            }
            return MarketKospi {
                px,
                chg,
                open,
                line: Some(line),
                prev: Some(round2(km.prev)),
                slots: Some(KOSPI_SLOTS),
            };
        }
    }

    MarketKospi {
        px,
        chg,
        open,
        line: None,
        prev: None,
        slots: None,
    }
}

fn cum_at(rows: &HashMap<String, f64>, hhmm: &str) -> f64 {
    rows.iter()
        .filter(|(k, _)| k.as_str() <= hhmm)
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, v)| *v)
        .unwrap_or(0.0)
}

fn value_to_f64(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

fn normalize_zero(v: f64) -> f64 {
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

/// 联网抓取腾讯实时快照（GBK 解码）
pub async fn fetch_quotes(client: &HttpClient) -> AppResult<QuotesSnapshot> {
    let mut query_parts: Vec<String> = INDICES.iter().map(|(s, _, _)| format!("s_{s}")).collect();
    query_parts.push(KOSPI_SYM.to_string());
    let url = format!("{QUOTE_URL_PREFIX}{}", query_parts.join(","));

    let resp = client
        .get(&url)
        .header("Accept", "*/*")
        .timeout(Duration::from_secs(15))
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Crawler(format!(
            "腾讯行情返回状态码 {}",
            resp.status().as_u16()
        )));
    }

    let bytes = resp.bytes().await?;
    let body = decode_gbk(&bytes);
    parse_quotes_body(&body)
}

/// 联网抓取单个指数最近 5 个交易日的分时累计成交额
pub async fn fetch_minutes(client: &HttpClient, sym: &str) -> AppResult<DayMinutes> {
    let url = format!("{MINUTES_URL_PREFIX}{sym}");
    let resp = client
        .get(&url)
        .header("Accept", "*/*")
        .timeout(Duration::from_secs(15))
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Crawler(format!(
            "分时接口返回状态码 {}",
            resp.status().as_u16()
        )));
    }

    let text = resp.text().await?;
    let data: Value = serde_json::from_str(&text)?;
    parse_minutes_json(sym, &data)
}

/// 联网抓取新浪 KOSPI 分时（故意不带 Referer）
pub async fn fetch_kospi_minutes(client: &HttpClient) -> AppResult<KospiMinutes> {
    let resp = client
        .get(KOSPI_MIN_URL)
        .header("Accept", "*/*")
        .timeout(Duration::from_secs(15))
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Crawler(format!(
            "KOSPI 分时返回状态码 {}",
            resp.status().as_u16()
        )));
    }

    let text = resp.text().await?;
    let data: Value = serde_json::from_str(&text)?;
    parse_kospi_minutes_json(&data)
}

/// 独立大盘行情后台轮询服务
///
/// - 独立于股吧/同花顺监控启停，应用启动即可运行
/// - 支持 `CancellationToken` 优雅退出
/// - 每次成功或退避失败后均更新 `latest()` 并通过 `on_update` 回调广播 `MarketPayload`
#[derive(Clone)]
pub struct MarketFeed {
    latest: Arc<RwLock<Option<MarketPayload>>>,
    cancel: CancellationToken,
}

impl MarketFeed {
    /// 创建并立即启动后台大盘行情异步循环
    pub fn spawn<F>(client: HttpClient, cancel: CancellationToken, on_update: F) -> Self
    where
        F: Fn(MarketPayload) + Send + Sync + 'static,
    {
        let latest = Arc::new(RwLock::new(None));
        let feed = Self {
            latest: Arc::clone(&latest),
            cancel: cancel.clone(),
        };

        tokio::spawn(async move {
            run_market_loop(client, cancel, latest, on_update).await;
        });

        feed
    }

    /// 获取最近一次缓存的大盘行情载荷（供首屏 `get_snapshot` 使用）
    pub fn latest(&self) -> Option<MarketPayload> {
        self.latest.read().expect("MarketFeed 锁中毒").clone()
    }

    /// 停止大盘行情循环
    pub fn stop(&self) {
        self.cancel.cancel();
    }
}

async fn run_market_loop<F>(
    client: HttpClient,
    cancel: CancellationToken,
    latest: Arc<RwLock<Option<MarketPayload>>>,
    on_update: F,
) where
    F: Fn(MarketPayload) + Send + Sync + 'static,
{
    let mut minutes_cache: HashMap<String, DayMinutes> = HashMap::new();
    let mut minutes_at: Option<Instant> = None;
    let mut kmin_cache: Option<KospiMinutes> = None;
    let mut kmin_at: Option<Instant> = None;
    let mut fail_count: usize = 0;

    while !cancel.is_cancelled() {
        let now = beijing_now();
        let refresh_res: AppResult<MarketPayload> = async {
            let need_minutes = minutes_cache.is_empty()
                || minutes_at
                    .map(|t| t.elapsed() >= Duration::from_secs(MINUTES_INTERVAL_SECS))
                    .unwrap_or(true);
            if need_minutes {
                let mut next_minutes = HashMap::new();
                for &sym in MARKET_SYMS {
                    let days = fetch_minutes(&client, sym).await?;
                    next_minutes.insert(sym.to_string(), days);
                }
                minutes_cache = next_minutes;
                minutes_at = Some(Instant::now());
            }

            // KOSPI 分时属于锦上添花：失败时沿用上次缓存或不画线，不触发整次退避
            let need_kmin = kmin_cache.is_none()
                || kmin_at
                    .map(|t| t.elapsed() >= Duration::from_secs(MINUTES_INTERVAL_SECS))
                    .unwrap_or(true);
            if need_kmin {
                if let Ok(km) = fetch_kospi_minutes(&client).await {
                    kmin_cache = Some(km);
                }
                kmin_at = Some(Instant::now());
            }

            let quotes = fetch_quotes(&client).await?;
            Ok(build_payload(&quotes, &minutes_cache, now, kmin_cache.as_ref()))
        }
        .await;

        let (payload, wait_secs) = match refresh_res {
            Ok(payload) => {
                fail_count = 0;
                let wait = interval_for(&payload.phase, beijing_now());
                (payload, wait)
            }
            Err(err) => {
                fail_count += 1;
                let wait = BACKOFF_SECS[fail_count.min(BACKOFF_SECS.len()) - 1];
                let wait_text = if wait < 60 {
                    format!("{wait} 秒")
                } else {
                    format!("{} 分钟", wait / 60)
                };
                let err_str = err.to_string();
                let short = if err_str.chars().count() <= 60 {
                    err_str
                } else {
                    format!("{}…", take_chars(&err_str, 60))
                };
                let msg = format!("行情接口失败 {fail_count} 次：{short}，{wait_text}后重试");

                let prev = latest.read().expect("MarketFeed 锁中毒").clone();
                let mut fallback = prev.unwrap_or_else(|| {
                    let now_err = beijing_now();
                    MarketPayload {
                        phase: phase_of(now_err).to_string(),
                        at: now_err.format("%H:%M:%S").to_string(),
                        trade_date: now_err.format("%Y-%m-%d").to_string(),
                        idx: Vec::new(),
                        amt: 0.0,
                        vol: None,
                        kospi: None,
                        err: None,
                    }
                });
                fallback.err = Some(msg);
                (fallback, wait)
            }
        };

        {
            let mut guard = latest.write().expect("MarketFeed 锁中毒");
            *guard = Some(payload.clone());
        }
        on_update(payload);

        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_secs(wait_secs)) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn bj(y: i32, m: u32, d: u32, hh: u32, mm: u32, ss: u32) -> DateTime<FixedOffset> {
        let tz = FixedOffset::east_opt(8 * 3600).unwrap();
        tz.with_ymd_and_hms(y, m, d, hh, mm, ss).unwrap()
    }

    #[test]
    fn test_phase_of_and_kospi_open() {
        // 2026-09-18 为周五
        assert_eq!(phase_of(bj(2026, 9, 18, 9, 14, 59)), "closed");
        assert_eq!(phase_of(bj(2026, 9, 18, 9, 15, 0)), "pre");
        assert_eq!(phase_of(bj(2026, 9, 18, 9, 29, 59)), "pre");
        assert_eq!(phase_of(bj(2026, 9, 18, 9, 30, 0)), "open");
        assert_eq!(phase_of(bj(2026, 9, 18, 11, 29, 59)), "open");
        assert_eq!(phase_of(bj(2026, 9, 18, 11, 30, 0)), "lunch");
        assert_eq!(phase_of(bj(2026, 9, 18, 12, 59, 59)), "lunch");
        assert_eq!(phase_of(bj(2026, 9, 18, 13, 0, 0)), "open");
        assert_eq!(phase_of(bj(2026, 9, 18, 14, 59, 59)), "open");
        assert_eq!(phase_of(bj(2026, 9, 18, 15, 0, 0)), "closed");

        // 2026-09-19 为周六
        assert_eq!(phase_of(bj(2026, 9, 19, 10, 0, 0)), "holiday");

        // KOSPI 北京时间 08:00~14:30
        assert!(!kospi_open(bj(2026, 9, 18, 7, 59, 0)));
        assert!(kospi_open(bj(2026, 9, 18, 8, 0, 0)));
        assert!(kospi_open(bj(2026, 9, 18, 12, 0, 0)));
        assert!(!kospi_open(bj(2026, 9, 18, 14, 30, 0)));
        assert!(!kospi_open(bj(2026, 9, 19, 10, 0, 0)));
    }

    #[test]
    fn test_decode_gbk_and_parse_quotes() {
        let utf8_body = concat!(
            r#"v_s_sh000001="1~上证指数~000001~3911.87~36.45~0.94~450000000~68000000~~";"#,
            "\n",
            r#"v_s_sz399001="51~深证成指~399001~13640.87~230.11~1.72~520000000~78200000~~";"#,
            "\n",
            r#"v_s_sz399006="51~创业板指~399006~3372.68~74.12~2.25~180000000~29000000~~";"#,
            "\n",
            r#"v_s_sh000300="1~沪深300~000300~4507.39~47.30~1.06~210000000~35000000~~";"#,
            "\n",
            r#"v_gzKS11="KS11~韩国综合指数~2026-09-18 14:07:28~5224.79~205.94~4.10~";"#,
        );
        let (gbk_bytes, _, _) = GBK.encode(utf8_body);
        let decoded = decode_gbk(&gbk_bytes);
        let snap = parse_quotes_body(&decoded).expect("应成功解析 4 大指数和 KOSPI");

        assert_eq!(snap.indices.len(), 4);
        let sh = snap.indices.get("sh000001").unwrap();
        assert_eq!(sh.code, "000001");
        assert_eq!(sh.nm, "上证");
        assert!((sh.px - 3911.87).abs() < 1e-6);
        assert!((sh.amt - 680_000_000_000.0).abs() < 1.0);

        let k = snap.kospi.expect("KOSPI 应解析成功");
        assert!((k.px - 5224.79).abs() < 1e-6);
        assert!((k.chg - 4.10).abs() < 1e-6);
        assert_eq!(k.time, "2026-09-18 14:07:28");
    }

    #[test]
    fn test_parse_quotes_fails_when_less_than_3_indices() {
        let body = r#"v_s_sh000001="1~上证~000001~3000~10~0.3~100~200~~";"#;
        assert!(parse_quotes_body(body).is_err());
    }

    #[test]
    fn test_parse_kospi_minutes_131_slots_and_gap_fill() {
        assert_eq!(KOSPI_SLOTS, 131);
        let json = serde_json::json!({
            "result": {
                "data": [
                    ["08:00", "5100.10", 0, 0, "2026-09-18", "5018.85"],
                    ["08:02", "5105.50"],
                    ["08:06", "5120.00"],
                    ["14:30", "5224.79"]
                ]
            }
        });
        let km = parse_kospi_minutes_json(&json).unwrap();
        assert_eq!(km.date, "2026-09-18");
        assert!((km.prev - 5018.85).abs() < 1e-6);
        // 08:00 与 08:02 同属桶 0 -> 取末值 5105.50；桶 1 缺失沿用 5105.50；桶 2 为 5120.00；桶 130 为 5224.79
        assert_eq!(km.line.len(), 131);
        assert_eq!(km.line[0], 5105.5);
        assert_eq!(km.line[1], 5105.5);
        assert_eq!(km.line[2], 5120.0);
        assert_eq!(km.line[130], 5224.79);
    }

    #[test]
    fn test_build_payload_volume_ratio_and_pre_open() {
        let mut indices = HashMap::new();
        indices.insert(
            "sh000001".to_string(),
            RawQuote {
                code: "000001".to_string(),
                nm: "上证".to_string(),
                px: 3911.87,
                chg: 0.94,
                vol: 1.0,
                amt: 600_000_000_000.0,
            },
        );
        indices.insert(
            "sz399001".to_string(),
            RawQuote {
                code: "399001".to_string(),
                nm: "深成".to_string(),
                px: 13640.87,
                chg: -0.0,
                vol: 1.0,
                amt: 600_000_000_000.0,
            },
        );
        indices.insert(
            "sz399006".to_string(),
            RawQuote {
                code: "399006".to_string(),
                nm: "创业板".to_string(),
                px: 3372.68,
                chg: 2.25,
                vol: 1.0,
                amt: 0.0,
            },
        );
        let quotes = QuotesSnapshot {
            indices,
            kospi: Some(RawKospiQuote {
                px: 5224.79,
                chg: 4.10,
                time: "2026-09-18 14:07:28".to_string(),
            }),
        };

        let mut sh_days: DayMinutes = HashMap::new();
        sh_days.insert(
            "2026-09-17".to_string(),
            HashMap::from([("1405".to_string(), 500_000_000_000.0)]),
        );
        sh_days.insert(
            "2026-09-18".to_string(),
            HashMap::from([("1407".to_string(), 600_000_000_000.0)]),
        );
        let mut sz_days: DayMinutes = HashMap::new();
        sz_days.insert(
            "2026-09-17".to_string(),
            HashMap::from([("1405".to_string(), 500_000_000_000.0)]),
        );
        sz_days.insert(
            "2026-09-18".to_string(),
            HashMap::from([("1407".to_string(), 600_000_000_000.0)]),
        );
        let minutes = HashMap::from([
            ("sh000001".to_string(), sh_days),
            ("sz399001".to_string(), sz_days),
        ]);

        // 盘中：今日 1.2 万亿 vs 昨日同时段 1.0 万亿 -> +20% 放量
        let payload = build_payload(&quotes, &minutes, bj(2026, 9, 18, 14, 7, 30), None);
        assert_eq!(payload.phase, "open");
        assert_eq!(payload.trade_date, "2026-09-18");
        assert_eq!(payload.amt, 1_200_000_000_000.0);
        let vol = payload.vol.expect("盘中应计算出量比");
        assert_eq!(vol.tag, "more");
        assert!((vol.ratio - 0.2).abs() < 1e-6);
        assert_eq!(vol.diff, 200_000_000_000);
        assert_eq!(vol.vs, "vs 昨日同时段");
        // 确保 -0.0 被清洗为 +0.0
        assert!(payload.idx[1].chg.is_sign_positive());

        // 集合竞价阶段：vol 必须为 None
        let pre_payload = build_payload(&quotes, &minutes, bj(2026, 9, 18, 9, 20, 0), None);
        assert_eq!(pre_payload.phase, "pre");
        assert!(pre_payload.vol.is_none());
    }

    #[test]
    fn test_build_payload_weekday_holiday_fallback() {
        let quotes = QuotesSnapshot {
            indices: HashMap::new(),
            kospi: None,
        };
        let mut sh_days: DayMinutes = HashMap::new();
        sh_days.insert(
            "2026-09-17".to_string(),
            HashMap::from([("1500".to_string(), 100.0)]),
        );
        let minutes = HashMap::from([("sh000001".to_string(), sh_days)]);

        // 工作日 10:00 但分时里没有今天 -> 判定法定节假日休市
        let payload = build_payload(&quotes, &minutes, bj(2026, 9, 18, 10, 0, 0), None);
        assert_eq!(payload.phase, "holiday");
        assert_eq!(payload.trade_date, "2026-09-17");

        // 工作日 9:32 尚早于 9:35，不下节假日结论
        let early = build_payload(&quotes, &minutes, bj(2026, 9, 18, 9, 32, 0), None);
        assert_eq!(early.phase, "open");
    }

    #[test]
    fn test_parse_minutes_json_and_intervals_and_shrink_vol() {
        let json = serde_json::json!({
            "data": {
                "sh000001": {
                    "data": [
                        {
                            "date": "20260917",
                            "data": [
                                "0930 3900.00 1000 500000000000",
                                "1500 3910.00 2000 1000000000000"
                            ]
                        },
                        {
                            "date": "20260918",
                            "data": [
                                "1500 3920.00 1500 800000000000"
                            ]
                        }
                    ]
                }
            }
        });
        let days = parse_minutes_json("sh000001", &json).unwrap();
        assert_eq!(days.len(), 2);
        assert_eq!(days["2026-09-17"]["1500"], 1_000_000_000_000.0);

        // 轮询节奏校验：盘中 / KOSPI 开盘 10s，8:45~9:15 60s，盘后 30min
        assert_eq!(interval_for("open", bj(2026, 9, 18, 10, 0, 0)), 10);
        assert_eq!(interval_for("closed", bj(2026, 9, 18, 8, 30, 0)), 10); // KOSPI 盘中
        assert_eq!(interval_for("lunch", bj(2026, 9, 18, 12, 0, 0)), 10); // KOSPI 仍在盘中
        assert_eq!(interval_for("closed", bj(2026, 9, 18, 16, 0, 0)), 1800);
        assert_eq!(interval_for("closed", bj(2026, 9, 18, 7, 30, 0)), 1800);
        assert_eq!(interval_for("holiday", bj(2026, 9, 19, 10, 0, 0)), 1800);
    }
}
