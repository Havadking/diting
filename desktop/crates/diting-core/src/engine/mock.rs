//! 离线演示引擎（`--mock` 模式）。
//!
//! 对齐 `mock_data.py` 与 `market.py::MockMarketFeed`：
//! - 零外联、不读取真实 `config.json` / `messages.db` / `state.json` / `images/`；
//! - 使用纯 Rust 零依赖编码器现场生成 5 张真实 K 线 PNG 写入临时目录，让 `diting-img://` 协议与灯箱离线可测；
//! - 预置多日分组、引用评论、转发、追加、多图及 180 条历史数据写入临时 SQLite，使翻页与 FTS5 搜索走真实 SQL；
//! - 定时按 `mock_interval_secs` 推送新动态并同步驱动离线 `MockMarketFeed`。

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use chrono::{DateTime, Datelike, Duration as ChronoDuration, FixedOffset, Local, Timelike, Weekday};
use indexmap::IndexMap;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use tokio_util::sync::CancellationToken;

use crate::crawler::avatars::write_avatar_bytes;
use crate::crawler::images::image_cache_path;
use crate::crawler::market::{
    beijing_now, build_payload, kospi_open, phase_of, DayMinutes, KospiMinutes, QuotesSnapshot,
    RawKospiQuote, RawQuote, INDICES, KOSPI_SLOTS, KOSPI_STEP, MARKET_SYMS,
};
use crate::engine::EngineShared;
use crate::error::{AppError, AppResult};
use crate::models::{
    MessageEntry, ProbeUserResp, RawConfigFile, RawUserEntry, UserConfig, UserSource, WatchPriority,
};

/// 5 张离线示例配图的白名单虚拟 URL（映射到本地临时目录里现场生成的真实 PNG）。
pub const MOCK_IMAGES: &[&str] = &[
    "https://gbres.dfcfw.com/mock/chart-1.png",
    "https://gbres.dfcfw.com/mock/chart-2.png",
    "https://gbres.dfcfw.com/mock/chart-3.png",
    "https://gbres.dfcfw.com/mock/phone-shot.png",
    "https://gbres.dfcfw.com/mock/chart-4.png",
];

const MOCK_BARS: &[(&str, &str)] = &[
    ("中际旭创", "300308"),
    ("宁德时代", "300750"),
    ("贵州茅台", "600519"),
    ("长江电力", "600900"),
    ("五粮液", "000858"),
    ("寒武纪", "688256"),
    ("东方财富", "300059"),
    ("上证指数", "000001"),
];

/// 构造离线演示模式的内置 `RawConfigFile`。
pub fn default_mock_config(interval_secs: u64) -> RawConfigFile {
    let mut groups = IndexMap::new();
    groups.insert("游资".to_string(), "#F97D1C".to_string());
    groups.insert("价值派".to_string(), String::new());

    RawConfigFile {
        poll_interval_seconds: Some(interval_secs.max(1)),
        monitor_posts: Some(true),
        monitor_replies: Some(true),
        append_check_interval_seconds: Some(300),
        ths_poll_interval_seconds: Some(180),
        append_window_hours: Some(24),
        tts_rate: Some(1.0),
        tts_volume: Some(80),
        groups,
        users: vec![
            RawUserEntry {
                uid: "6112353845000000".into(),
                name: Some("股海老船长".into()),
                color: Some("#1772B4".into()),
                group: Some("游资".into()),
                check_appends: Some(true),
                priority: Some(WatchPriority::High),
                ..Default::default()
            },
            RawUserEntry {
                uid: "7423000112000000".into(),
                name: Some("半仓过节".into()),
                color: Some("#ED5126".into()),
                group: Some("游资".into()),
                ..Default::default()
            },
            RawUserEntry {
                uid: "5091223300000000".into(),
                name: Some("茅台信徒".into()),
                color: Some("#1BA784".into()),
                group: Some("价值派".into()),
                mute: Some(true),
                priority: Some(WatchPriority::Low),
                ..Default::default()
            },
            RawUserEntry {
                uid: "8830011290000000".into(),
                name: Some("量化小张".into()),
                ..Default::default()
            },
        ],
        ths_users: vec![RawUserEntry {
            uid: "639660000".into(),
            name: Some("同花顺野人".into()),
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// 离线演示用用户探测（不联网）。
pub fn probe_mock_user(uid: &str, source: UserSource) -> AppResult<ProbeUserResp> {
    let raw = uid.trim();
    if raw.is_empty() {
        return Err(AppError::InvalidInput("UID 不能为空".into()));
    }
    let resolved_uid = if source == UserSource::Ths && !raw.bytes().all(|b| b.is_ascii_digit()) {
        let mut h: u32 = 2166136261;
        for b in raw.as_bytes() {
            h ^= *b as u32;
            h = h.wrapping_mul(16777619);
        }
        format!("6396{:05}", h % 100_000)
    } else {
        if !raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err(AppError::InvalidInput("UID 必须是纯数字".into()));
        }
        raw.to_string()
    };
    let tail: String = resolved_uid
        .chars()
        .rev()
        .take(4)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let prefix = match source {
        UserSource::Guba => "模拟用户_",
        UserSource::Ths => "同花顺用户_",
    };
    Ok(ProbeUserResp {
        uid: resolved_uid,
        name: format!("{}{}", prefix, tail),
    })
}

/// 将 5 张现场绘制的离线 K 线 PNG 写入指定临时图片目录。
pub fn ensure_mock_images(images_dir: &Path) -> AppResult<()> {
    std::fs::create_dir_all(images_dir)?;
    for (idx, url) in MOCK_IMAGES.iter().enumerate() {
        let target = image_cache_path(images_dir, url);
        if !target.is_file() {
            let png = generate_mock_chart_png(idx as u64);
            std::fs::write(&target, png)?;
        }
    }
    Ok(())
}

/// 为离线演示模式的监控用户生成本地 PNG 头像（零外联，按用户色绘制柔和几何徽标）。
pub fn ensure_mock_avatars(
    avatars_dir: &Path,
    users: &[UserConfig],
) -> AppResult<HashMap<String, std::path::PathBuf>> {
    std::fs::create_dir_all(avatars_dir)?;
    let mut map = HashMap::with_capacity(users.len());
    for (idx, u) in users.iter().enumerate() {
        let rgb = u
            .color
            .as_deref()
            .and_then(parse_hex_rgb)
            .unwrap_or_else(|| match idx % 5 {
                0 => [23, 114, 180],
                1 => [237, 81, 38],
                2 => [27, 167, 132],
                3 => [139, 38, 113],
                _ => [249, 125, 28],
            });
        let png = generate_mock_avatar_png(rgb, idx as u64);
        let path = write_avatar_bytes(avatars_dir, u.source, &u.uid, &png)?;
        map.insert(u.source.skey(&u.uid), path);
    }
    Ok(map)
}

fn parse_hex_rgb(hex: &str) -> Option<[u8; 3]> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some([r, g, b])
}

fn generate_mock_avatar_png(accent: [u8; 3], seed: u64) -> Vec<u8> {
    let w = 96usize;
    let h = 96usize;
    let mut pixels = vec![[245u8, 245, 245]; w * h];
    let light = [
        ((accent[0] as u16 * 3 + 255 * 7) / 10) as u8,
        ((accent[1] as u16 * 3 + 255 * 7) / 10) as u8,
        ((accent[2] as u16 * 3 + 255 * 7) / 10) as u8,
    ];
    let mid = [
        ((accent[0] as u16 * 7 + 255 * 3) / 10) as u8,
        ((accent[1] as u16 * 7 + 255 * 3) / 10) as u8,
        ((accent[2] as u16 * 7 + 255 * 3) / 10) as u8,
    ];
    let shift = ((seed % 3) as i32 - 1) * 6;

    for y in 0..h {
        for x in 0..w {
            let t = (x + y) as f32 / (w + h) as f32;
            let bg = [
                (light[0] as f32 * (1.0 - t) + mid[0] as f32 * t) as u8,
                (light[1] as f32 * (1.0 - t) + mid[1] as f32 * t) as u8,
                (light[2] as f32 * (1.0 - t) + mid[2] as f32 * t) as u8,
            ];
            let dx_head = x as i32 - (48 + shift / 2);
            let dy_head = y as i32 - 36;
            let in_head = dx_head * dx_head + dy_head * dy_head <= 15 * 15;

            let dx_body = x as i32 - (48 + shift / 2);
            let dy_body = y as i32 - 86;
            let in_body = dx_body * dx_body + dy_body * dy_body <= 32 * 32;

            pixels[y * w + x] = if in_head || in_body { accent } else { bg };
        }
    }
    encode_rgb_png(w as u32, h as u32, &pixels)
}

/// 生成初始离线历史数据集（包含 180 条历史 + 12 条精选近期样本，按 `(time, key)` 升序）。
pub fn build_initial_mock_items() -> Vec<MessageEntry> {
    let now = Local::now();
    let mut rows = Vec::with_capacity(200);

    // 1) 过去 3..=32 天的 ~330 条历史（超过首屏默认 300 条，让「加载更早」与 FTS5 检索开箱可测）
    let mut rng = StdRng::seed_from_u64(42);
    let user_names = ["股海老船长", "半仓过节", "茅台信徒", "量化小张", "同花顺野人"];
    let mut seq = 0u32;
    for day in 3..=32 {
        let date = (now - ChronoDuration::days(day)).format("%Y-%m-%d").to_string();
        let count = rng.gen_range(10..=12);
        for _ in 0..count {
            seq += 1;
            let (bar, code) = MOCK_BARS[rng.gen_range(0..MOCK_BARS.len())];
            let name = user_names[rng.gen_range(0..user_names.len())];
            let h = rng.gen_range(9..=15);
            let m = rng.gen_range(0..=59);
            let s = rng.gen_range(0..=59);
            let (kind, icon, content) = match rng.gen_range(0..5) {
                0 => (
                    "发帖",
                    "📝",
                    format!("盘中快报：${}({})$ 放量拉升，成交额已经超过昨天全天，注意节奏。", bar, code),
                ),
                1 => (
                    "发帖",
                    "📝",
                    format!("刚看了 {} 的龙虎榜，机构席位净买入，游资在分歧换手。", bar),
                ),
                2 => (
                    "评论",
                    "💬",
                    format!("[评论《{}今天怎么看》] 缩量阴跌比放量下跌难受，但也说明没人恐慌。", bar),
                ),
                3 => (
                    "转发",
                    "🔁",
                    format!("[转发自 财经早知道《{} 深度》] 写得比券商研报实在，推荐一读。", bar),
                ),
                _ => (
                    "追加",
                    "📌",
                    format!("作者更新：{} 尾盘那笔大单是我说的机构，明天继续观察。", bar),
                ),
            };
            let images = if rng.gen_bool(0.15) {
                vec![MOCK_IMAGES[rng.gen_range(0..3)].to_string()]
            } else {
                Vec::new()
            };
            let link = if name == "同花顺野人" {
                "https://t.10jqka.com.cn/pc/newgroup/discussdetail/contentId_mock".to_string()
            } else {
                format!("https://guba.eastmoney.com/news,{},12345{:04}.html", code, seq)
            };
            rows.push(MessageEntry {
                key: format!("MOLD{:04}", seq),
                name: name.to_string(),
                kind: kind.to_string(),
                icon: icon.to_string(),
                time: format!("{} {:02}:{:02}:{:02}", date, h, m, s),
                bar: bar.to_string(),
                content,
                link,
                quote_user: String::new(),
                quote_text: String::new(),
                images,
                quote_images: Vec::new(),
            });
        }
    }

    // 2) 12 条精选近期样本（今天/昨天/前天，首条带 5 张图验证「4 张 +1」与灯箱）
    let mins_ago = |m: i64| (now - ChronoDuration::minutes(m)).format("%Y-%m-%d %H:%M:%S").to_string();
    let day_at = |d: i64, hms: &str| {
        format!(
            "{} {}",
            (now - ChronoDuration::days(d)).format("%Y-%m-%d"),
            hms
        )
    };

    let curated = vec![
        MessageEntry {
            key: "MCUR01".into(),
            name: "股海老船长".into(),
            kind: "发帖".into(),
            icon: "📝".into(),
            time: mins_ago(6),
            bar: "中际旭创".into(),
            content: "光模块这波不是炒概念，是真有订单。刚看了英伟达最新的供应链数据，1.6T 的放量节奏比上季度预期提前了一个季度，国内这几家的份额没丢反涨。回调就是上车机会，我加了三成。".into(),
            link: "https://guba.eastmoney.com/news,300308,900001.html".into(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: MOCK_IMAGES.iter().map(|s| s.to_string()).collect(),
            quote_images: Vec::new(),
        },
        MessageEntry {
            key: "MCUR02".into(),
            name: "股海老船长".into(),
            kind: "追加".into(),
            icon: "📌".into(),
            time: mins_ago(25),
            bar: "中际旭创".into(),
            content: "作者更新：补充一下，仓位控制在 5 成以内，别梭哈。今天尾盘量能不太够，明天看能不能站稳 5 日线。".into(),
            link: "https://guba.eastmoney.com/news,300308,900001.html".into(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: Vec::new(),
            quote_images: Vec::new(),
        },
        MessageEntry {
            key: "MCUR03".into(),
            name: "半仓过节".into(),
            kind: "评论".into(),
            icon: "💬".into(),
            time: mins_ago(39),
            bar: "宁德时代".into(),
            content: "[评论《宁德三季度出货量超预期，储能业》] 储能确实是亮点，但动力电池那块的毛利还在往下走，别只看营收。".into(),
            link: "https://guba.eastmoney.com/news,300750,900002.html".into(),
            quote_user: "股友511E316c18".into(),
            quote_text: "储能这块的增速能持续吗？看到有券商说明年会放缓".into(),
            images: vec![MOCK_IMAGES[1].to_string()],
            quote_images: Vec::new(),
        },
        MessageEntry {
            key: "MCUR04".into(),
            name: "同花顺野人".into(),
            kind: "发帖".into(),
            icon: "📝".into(),
            time: mins_ago(52),
            bar: "九阳股份".into(),
            content: "$九阳股份(002242)$ 我反正卖了好久了。后面涨跌与我无关了。".into(),
            link: "https://t.10jqka.com.cn/pc/newgroup/discussdetail/contentId_mock".into(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: vec![MOCK_IMAGES[3].to_string()],
            quote_images: Vec::new(),
        },
        MessageEntry {
            key: "MCUR05".into(),
            name: "茅台信徒".into(),
            kind: "发帖".into(),
            icon: "📝".into(),
            time: mins_ago(140),
            bar: "贵州茅台".into(),
            content: "1500 以下每跌 50 加一档，这个策略我执行第三年了，年化比大部分基金经理强。批发价企稳了，动销比去年好，慌什么。".into(),
            link: "https://guba.eastmoney.com/news,600519,900003.html".into(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: Vec::new(),
            quote_images: Vec::new(),
        },
        MessageEntry {
            key: "MCUR06".into(),
            name: "半仓过节".into(),
            kind: "转发".into(),
            icon: "🔁".into(),
            time: mins_ago(210),
            bar: "沪深300".into(),
            content: "[转发自 宏观小酒馆《9 月降准概率复盘》] 转给大家看看，这个复盘做得挺细。我的看法：流动性宽松已经 price in 了，别把降准当利好追。".into(),
            link: "https://guba.eastmoney.com/news,000300,900004.html".into(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: vec![MOCK_IMAGES[2].to_string(), MOCK_IMAGES[3].to_string()],
            quote_images: Vec::new(),
        },
        MessageEntry {
            key: "MCUR07".into(),
            name: "量化小张".into(),
            kind: "发帖".into(),
            icon: "📝".into(),
            time: mins_ago(245),
            bar: "中证1000".into(),
            content: "开盘 1 分钟小市值因子 IC 又转负了，模型今天减了 20% 敞口。今天大概率是权重日。".into(),
            link: "https://guba.eastmoney.com/".into(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: Vec::new(),
            quote_images: Vec::new(),
        },
        MessageEntry {
            key: "MCUR08".into(),
            name: "同花顺野人".into(),
            kind: "发帖".into(),
            icon: "📝".into(),
            time: day_at(1, "21:30:05"),
            bar: "同花顺".into(),
            content: "股吧没啥好看的，也没啥好争执的。明天咱们还是关心一下自己的账户吧！".into(),
            link: "https://t.10jqka.com.cn/pc/newgroup/discussdetail/contentId_mock".into(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: Vec::new(),
            quote_images: Vec::new(),
        },
        MessageEntry {
            key: "MCUR09".into(),
            name: "股海老船长".into(),
            kind: "发帖".into(),
            icon: "📝".into(),
            time: day_at(1, "20:14:18"),
            bar: "长江电力".into(),
            content: "周末复盘：高股息这边又新高了，现在市场就两条腿，一条 AI 硬件一条红利，中间的都没人要。持仓不动。".into(),
            link: "https://guba.eastmoney.com/news,600900,900005.html".into(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: Vec::new(),
            quote_images: Vec::new(),
        },
        MessageEntry {
            key: "MCUR10".into(),
            name: "茅台信徒".into(),
            kind: "评论".into(),
            icon: "💬".into(),
            time: day_at(1, "16:40:00"),
            bar: "五粮液".into(),
            content: "[评论《五粮液批价跌破 900 了》] 老窖和五粮液的渠道库存问题比茅台严重得多，这个位置我不会碰。".into(),
            link: "https://guba.eastmoney.com/news,000858,900006.html".into(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: Vec::new(),
            quote_images: Vec::new(),
        },
        MessageEntry {
            key: "MCUR11".into(),
            name: "量化小张".into(),
            kind: "发帖".into(),
            icon: "📝".into(),
            time: day_at(1, "15:05:12"),
            bar: "北证50".into(),
            content: "北交所今天成交额创月内新高，微盘风格有回归迹象，但季节性不太支持，先观察两天。".into(),
            link: "https://guba.eastmoney.com/".into(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: Vec::new(),
            quote_images: Vec::new(),
        },
        MessageEntry {
            key: "MCUR12".into(),
            name: "半仓过节".into(),
            kind: "发帖".into(),
            icon: "📝".into(),
            time: day_at(2, "15:02:44"),
            bar: "上证指数".into(),
            content: "收盘了。这周就一句话：不追高，不割肉，持币过节。".into(),
            link: "https://guba.eastmoney.com/news,000001,900007.html".into(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: Vec::new(),
            quote_images: Vec::new(),
        },
    ];
    rows.extend(curated);
    rows.sort_by(|a, b| a.time.cmp(&b.time).then_with(|| a.key.cmp(&b.key)));
    rows
}

/// 启动离线 `--mock` 定时动态推送循环。
pub(crate) async fn run_mock_poll_loop(
    shared: Arc<EngineShared>,
    interval_secs: u64,
    cancel: CancellationToken,
) {
    let mut seq: u64 = 0;
    let step = Duration::from_secs(interval_secs.max(1));

    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = tokio::time::sleep(step) => {}
        }

        seq += 1;
        let users = shared.list_users_snapshot();
        if users.is_empty() {
            continue;
        }
        let (user_name, entry) = {
            let mut rng = rand::thread_rng();
            let u = &users[rng.gen_range(0..users.len())];
            let (bar, code) = MOCK_BARS[rng.gen_range(0..MOCK_BARS.len())];
            let (kind, icon, content) = match rng.gen_range(0..5) {
                0 => (
                    "发帖",
                    "📝",
                    format!("盘中快报：${}({})$ 放量拉升，成交额已经超过昨天全天，注意节奏。", bar, code),
                ),
                1 => (
                    "发帖",
                    "📝",
                    format!("刚看了 {} 的龙虎榜，机构席位净买入，游资在出。", bar),
                ),
                2 => (
                    "评论",
                    "💬",
                    format!("[评论《{}今天怎么看》] 缩量阴跌比放量下跌难受，但也说明没人恐慌。", bar),
                ),
                3 => (
                    "转发",
                    "🔁",
                    format!("[转发自 财经早知道《{} 深度》] 写得比券商研报实在，推荐一读。", bar),
                ),
                _ => (
                    "追加",
                    "📌",
                    format!("作者更新：{} 尾盘那笔大单是我说的机构，明天继续观察。", bar),
                ),
            };
            let images = if seq % 3 == 0 {
                let n = if rng.gen_bool(0.5) { 1 } else { 2 };
                let start = rng.gen_range(0..MOCK_IMAGES.len());
                (0..n)
                    .map(|i| MOCK_IMAGES[(start + i) % MOCK_IMAGES.len()].to_string())
                    .collect()
            } else {
                Vec::new()
            };
            let now = Local::now();
            let link = if u.source == UserSource::Ths {
                "https://t.10jqka.com.cn/pc/newgroup/discussdetail/contentId_mock".to_string()
            } else {
                format!("https://guba.eastmoney.com/news,{},123456789.html", code)
            };
            let e = MessageEntry {
                key: format!("MOCK{}_{}", seq, now.timestamp_millis()),
                name: u.name.clone(),
                kind: kind.to_string(),
                icon: icon.to_string(),
                time: now.format("%Y-%m-%d %H:%M:%S").to_string(),
                bar: bar.to_string(),
                content,
                link,
                quote_user: String::new(),
                quote_text: String::new(),
                images,
                quote_images: Vec::new(),
            };
            (u.name.clone(), e)
        };
        shared.ingest_mock_entry(&user_name, entry);
    }
}

/// 离线大盘行情模拟器（与 `market.py::MockMarketFeed` 同构，零外联）。
pub fn spawn_mock_market_loop<F>(
    latest: Arc<RwLock<Option<crate::models::MarketPayload>>>,
    cancel: CancellationToken,
    on_update: F,
) where
    F: Fn(crate::models::MarketPayload) + Send + Sync + 'static,
{
    tokio::spawn(async move {
        let base_px: HashMap<&str, f64> = HashMap::from([
            ("sh000001", 3891.96),
            ("sz399001", 13563.74),
            ("sz399006", 3351.56),
            ("sh000300", 4492.32),
        ]);
        let mut cur_px = base_px.clone();
        let kospi_prev = 5018.85_f64;
        let mut kospi_px = 5018.85_f64;
        let prev_amt = 1.82e12_f64;
        let day_amt = prev_amt * (0.8 + 0.45 * rand::random::<f64>());

        loop {
            let payload = {
                let now = beijing_now();
                let mut rng = rand::thread_rng();
                let frac = day_fraction(now);

                let mut indices = HashMap::new();
                for &(sym, code, nm) in INDICES {
                    let p = cur_px.get_mut(sym).expect("基准指数必存在");
                    *p *= 1.0 + rng.gen_range(-0.0008..=0.0008);
                    let share = match sym {
                        "sh000001" => 0.48,
                        "sz399001" => 0.52,
                        _ => 0.0,
                    };
                    let amt = day_amt * share * frac;
                    let base = base_px[sym];
                    indices.insert(
                        sym.to_string(),
                        RawQuote {
                            code: code.to_string(),
                            nm: nm.to_string(),
                            px: *p,
                            chg: (*p / base - 1.0) * 100.0,
                            vol: amt / 1500.0,
                            amt,
                        },
                    );
                }

                kospi_px *= 1.0 + rng.gen_range(-0.001..=0.0012);
                let quotes = QuotesSnapshot {
                    indices,
                    kospi: Some(RawKospiQuote {
                        px: kospi_px,
                        chg: (kospi_px / kospi_prev - 1.0) * 100.0,
                        time: now.format("%Y-%m-%d %H:%M:%S").to_string(),
                    }),
                };

                let minutes = mock_minutes(now, prev_amt, day_amt);
                let kmin = mock_kospi_minutes(now, kospi_prev, kospi_px);
                build_payload(&quotes, &minutes, now, Some(&kmin))
            };

            *latest.write().expect("MockMarketFeed 锁中毒") = Some(payload.clone());
            on_update(payload);

            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(5)) => {}
            }
        }
    });
}

fn day_fraction(now: DateTime<FixedOffset>) -> f64 {
    if matches!(phase_of(now), "closed" | "holiday") {
        return 1.0;
    }
    let hm = (now.hour() * 60 + now.minute()) as i32;
    let am = (hm - (9 * 60 + 30)).clamp(0, 120);
    let pm = (hm - 13 * 60).clamp(0, 120);
    (am + pm) as f64 / 240.0
}

fn prev_weekday(now: DateTime<FixedOffset>) -> DateTime<FixedOffset> {
    let mut d = now - ChronoDuration::days(1);
    while matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
        d -= ChronoDuration::days(1);
    }
    d
}

fn mock_minutes(
    now: DateTime<FixedOffset>,
    prev_amt: f64,
    day_amt: f64,
) -> HashMap<String, DayMinutes> {
    let prev = prev_weekday(now);
    let slots = minute_slots();
    let now_hhmm = now.format("%H%M").to_string();
    let is_closed = matches!(phase_of(now), "closed" | "holiday");
    let mut out = HashMap::new();

    for &sym in MARKET_SYMS {
        let share = if sym == "sh000001" { 0.48 } else { 0.52 };
        let mut days: DayMinutes = HashMap::new();
        for (dt, total, is_today) in [(prev, prev_amt * share, false), (now, day_amt * share, true)]
        {
            let mut rows = HashMap::new();
            let mut cum = 0.0;
            for (i, hhmm) in slots.iter().enumerate() {
                if is_today && !is_closed && hhmm.as_str() > now_hhmm.as_str() {
                    break;
                }
                let w = if i < 30 {
                    1.8
                } else if i < 200 {
                    0.85
                } else {
                    1.4
                };
                cum += total / 240.0 * w;
                rows.insert(hhmm.clone(), cum);
            }
            if !rows.is_empty() {
                days.insert(dt.format("%Y-%m-%d").to_string(), rows);
            }
        }
        out.insert(sym.to_string(), days);
    }
    out
}

fn minute_slots() -> Vec<String> {
    let mut out = Vec::with_capacity(240);
    for (h0, m0, h1, m1) in [(9u32, 31u32, 11u32, 30u32), (13, 1, 15, 0)] {
        let (mut h, mut m) = (h0, m0);
        while (h, m) <= (h1, m1) {
            out.push(format!("{:02}{:02}", h, m));
            m += 1;
            if m == 60 {
                h += 1;
                m = 0;
            }
        }
    }
    out
}

fn mock_kospi_minutes(now: DateTime<FixedOffset>, prev: f64, current: f64) -> KospiMinutes {
    let idx = ((now.hour() as i32 * 60 + now.minute() as i32) - 8 * 60) / KOSPI_STEP;
    let n = if !kospi_open(now) {
        KOSPI_SLOTS
    } else {
        (idx + 1).clamp(1, KOSPI_SLOTS as i32) as usize
    };
    let seed = now.format("%Y%m%d").to_string().parse::<u64>().unwrap_or(1);
    let mut rng = StdRng::seed_from_u64(seed);
    let mut line = Vec::with_capacity(n);
    let mut px = prev;
    for _ in 0..n {
        px *= 1.0 + rng.gen_range(-0.0025..=0.0028);
        line.push(px);
    }
    let last = *line.last().unwrap_or(&prev);
    let shift = current - last;
    let aligned: Vec<f64> = line
        .into_iter()
        .enumerate()
        .map(|(i, x)| {
            let v = x + shift * (i + 1) as f64 / n as f64;
            (v * 100.0).round() / 100.0
        })
        .collect();

    KospiMinutes {
        date: now.format("%Y-%m-%d").to_string(),
        prev,
        line: aligned,
    }
}

// ---------- 纯 Rust 零依赖有效 PNG 编码器（RFC 1950 + 未压缩 deflate 块）----------

/// 现场绘制一张模拟行情 K 线图（seed == 3 为竖屏手机截图，用于测试灯箱与缩放）。
pub fn generate_mock_chart_png(seed: u64) -> Vec<u8> {
    let portrait = seed == 3;
    let (w, h): (usize, usize) = if portrait { (150, 280) } else { (260, 160) };
    let mut pixels = vec![[247u8, 248, 250]; w * h];
    let grid = [231u8, 234, 239];
    let up = [217u8, 56, 58];
    let dn = [27u8, 167, 132];
    let ma = [23u8, 114, 180];

    let (top, bottom) = if portrait {
        for y in 0..28 {
            for x in 0..w {
                pixels[y * w + x] = [28, 32, 40];
            }
        }
        let mut rng_hdr = StdRng::seed_from_u64(seed * 7919 + 11);
        for i in 0..5 {
            let y0 = 38 + i * 16;
            let lw = rng_hdr.gen_range(50..120).min(w - 12);
            let col = if i == 0 {
                [220, 224, 232]
            } else {
                [230, 234, 240]
            };
            for y in y0..(y0 + 6).min(h) {
                for x in 12..(12 + lw).min(w) {
                    pixels[y * w + x] = col;
                }
            }
        }
        (132usize, h - 14)
    } else {
        (14usize, h - 14)
    };

    for x in (0..w).step_by(24) {
        for y in top..bottom {
            pixels[y * w + x] = grid;
        }
    }
    for y in (top..bottom).step_by(24) {
        for x in 0..w {
            pixels[y * w + x] = grid;
        }
    }

    let mut rng = StdRng::seed_from_u64(seed * 7919 + 97);
    let mut price = ((top + bottom) / 2) as f64;
    let span = (bottom - top) as f64;
    let mut pts = Vec::new();
    let mut x = 10usize;
    while x + 8 < w {
        let open = price;
        price = (price + rng.gen_range(-span * 0.09..=span * 0.09))
            .clamp((top + 6) as f64, (bottom - 6) as f64);
        let col = if price < open { up } else { dn };
        let hi = open.min(price) - rng.gen_range(2.0..7.0);
        let lo = open.max(price) + rng.gen_range(2.0..7.0);
        let y_hi = (hi.max(top as f64)) as usize;
        let y_lo = (lo.min((bottom - 1) as f64)) as usize;
        for y in y_hi..=y_lo {
            pixels[y * w + (x + 2)] = col;
        }
        let body_top = open.min(price) as usize;
        let body_bot = (open.max(price) as usize).max(body_top);
        for y in body_top..=body_bot.min(bottom - 1) {
            for dx in 0..5 {
                if x + dx < w {
                    pixels[y * w + (x + dx)] = col;
                }
            }
        }
        pts.push((x + 2, ((open + price) / 2.0) as usize));
        x += 9;
    }

    // 均线
    for i in 1..pts.len() {
        let (x0, y0) = pts[i - 1];
        let (x1, y1) = pts[i];
        let steps = (x1 - x0).max(1);
        for s in 0..=steps {
            let xx = x0 + s;
            let yy = (y0 as f64 + (y1 as f64 - y0 as f64) * (s as f64 / steps as f64)) as usize;
            if xx < w && yy < h {
                pixels[yy * w + xx] = ma;
            }
        }
    }

    encode_rgb_png(w as u32, h as u32, &pixels)
}

fn encode_rgb_png(width: u32, height: u32, pixels: &[[u8; 3]]) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let mut raw = Vec::with_capacity(h * (1 + w * 3));
    for y in 0..h {
        raw.push(0u8); // Filter type 0 (None)
        for x in 0..w {
            raw.extend_from_slice(&pixels[y * w + x]);
        }
    }

    let zlib = zlib_stored(&raw);
    let mut out = Vec::with_capacity(zlib.len() + 64);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
    push_png_chunk(&mut out, b"IHDR", &ihdr);
    push_png_chunk(&mut out, b"IDAT", &zlib);
    push_png_chunk(&mut out, b"IEND", &[]);
    out
}

fn push_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let crc = crc32_two(tag, data);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn zlib_stored(data: &[u8]) -> Vec<u8> {
    // Zlib header: CMF=0x78 (deflate, 32K), FLG=0x01 (check bits valid)
    let mut out = Vec::with_capacity(data.len() + (data.len() / 65535 + 1) * 5 + 6);
    out.push(0x78);
    out.push(0x01);

    let mut offset = 0usize;
    while offset < data.len() || (data.is_empty() && offset == 0) {
        let remain = data.len() - offset;
        let len = remain.min(65535);
        let is_final = offset + len >= data.len();
        out.push(if is_final { 0x01 } else { 0x00 });
        let len16 = len as u16;
        let nlen16 = !len16;
        out.extend_from_slice(&len16.to_le_bytes());
        out.extend_from_slice(&nlen16.to_le_bytes());
        out.extend_from_slice(&data[offset..offset + len]);
        offset += len;
        if data.is_empty() {
            break;
        }
    }

    let adler = adler32(data);
    out.extend_from_slice(&adler.to_be_bytes());
    out
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + byte as u32) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

fn crc32_two(a: &[u8], b: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in a.iter().chain(b.iter()) {
        crc ^= byte as u32;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mock_png_header_and_chunks_valid() {
        let png = generate_mock_chart_png(0);
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.len() > 1000);
        assert_eq!(&png[12..16], b"IHDR");
        // IEND 固定尾部 12 字节
        assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
    }

    #[test]
    fn test_build_initial_mock_items_sorted_and_has_five_images_item() {
        let items = build_initial_mock_items();
        assert!(items.len() > 120);
        for w in items.windows(2) {
            assert!((&w[0].time, &w[0].key) <= (&w[1].time, &w[1].key));
        }
        let five_pic = items.iter().find(|i| i.key == "MCUR01").unwrap();
        assert_eq!(five_pic.images.len(), 5);
    }
}
