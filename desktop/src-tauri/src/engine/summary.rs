//! AI 日报引擎（OpenAI 兼容接口 + 动态预处理 + 脱敏配置管理 + 缓存编排）。
//!
//! 严格对齐 Python 版 `summary.py` 与 `server.py` `/api/ai/*`：
//! - 复用 `config.json` 的 `"ai"` 字段结构（保存时保留所有其他配置项，空 `api_key` 沿用旧明文 Key）；
//! - 对外仅暴露脱敏 `key_hint` 与 `has_key`，明文 `api_key` 绝不离开 Rust 后端；
//! - 预处理丢弃 `"(无正文)"` / `"(图片)"`、去重同正文「转发 + 追加」、清洗 `$名称(代码)$` 标记并拼接引用评论原话；
//! - 支持 DeepSeek `thinking` 模式参数（`""` / `"off"` / `"low"` / `"high"` / `"max"`）；
//! - `--mock` 模式下配置与日报缓存完全驻留内存，绝不污染真实 `config.json` 与 `messages.db`。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

use chrono::{Datelike, Local, NaiveDate};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use crate::config::{load_raw_config, save_raw_config};
use crate::crawler::HttpClient;
use crate::db::summaries::SummaryRecord;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::MessageEntry;

/// 系统提示词（与 `summary.py::SYSTEM_PROMPT` 保持一致）。
pub const SYSTEM_PROMPT: &str = "你是一个股吧动态整理助手。用户会给你某位东方财富股吧博主某一天的全部发帖、转发、追加和评论回复（评论会附上被回复者的原话，格式是「问(某人): … → 答: …」）。\n你的任务是忠实归纳博主本人的观点和操作：不添加你自己的判断，不给投资建议，不评价博主水平。信息不足就写「未提及」，不要推测、不要编造价位。引用博主原话时在前面标注时间，如「(10:39)」。输出用 Markdown，用中文。";

/// 默认总结要求提示词（用户可在「AI 设置」里自定义覆盖，留空则用此默认值）。
pub const DEFAULT_PROMPT: &str = "请按下面的结构输出：\n\n1. **一句话总览**：今天的整体态度（偏多 / 偏空 / 观望）和核心逻辑\n2. **大盘与板块观点**：只写博主明确表达的\n3. **个股操作台账**（Markdown 表格）：股票 | 动作（买入/卖出/减仓/加仓/做T/持有/观察/不建议） | 价位或条件 | 依据（时间 + 原话摘要）。同一只股票一天多次操作合并到一行，按时间顺序写\n4. **回答粉丝的个股判断**：粉丝问的股票 → 博主的结论（一句话），只列有明确结论的\n5. **明日计划 / 关注点**：博主明确说的，没有就写「未提及」\n6. **其它**：一句话带过与操作无关的内容（争吵、闲聊等）";

/// 合法的 DeepSeek 思考模式取值。
pub const THINKING_MODES: &[&str] = &["", "off", "low", "high", "max"];

/// 正式生成日报超时（秒）：兼容思考模型长推理耗时。
pub const SUMMARY_TIMEOUT_SECS: u64 = 900;
/// 测试连接超时（秒）。
pub const PING_TIMEOUT_SECS: u64 = 120;

const WEEKDAYS_CN: [&str; 7] = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];

// ---------- 存储与前后端 DTO ----------

/// 磁盘 `config.json` 中 `ai.profiles[]` 单项结构（含明文 `api_key`，仅后端内部使用）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AiProfileStored {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub thinking: String,
}

/// 磁盘 `config.json` 的 `ai` 顶层字段结构。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfigStored {
    pub active: String,
    pub profiles: Vec<AiProfileStored>,
    pub prompt: String,
}

/// 返回给前端的脱敏接口配置（绝不包含明文 `api_key`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiProfileView {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub thinking: String,
    pub key_hint: String,
    pub has_key: bool,
}

/// 前端提交保存或测试连接的接口配置输入。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AiProfileInput {
    pub id: Option<String>,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub thinking: String,
    pub api_key: Option<String>,
}

/// `get_ai_settings` / `save_ai_settings` 响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiSettingsResp {
    pub active: String,
    pub profiles: Vec<AiProfileView>,
    pub prompt: String,
    pub default_prompt: String,
}

/// `save_ai_settings` 请求。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SaveAiSettingsReq {
    pub active: String,
    pub prompt: String,
    pub profiles: Vec<AiProfileInput>,
}

/// `test_ai_connection` 请求。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TestAiReq {
    pub profile: AiProfileInput,
}

/// `test_ai_connection` 响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestAiResp {
    pub reply: String,
}

/// `get_ai_summary` 响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetSummaryResp {
    pub summary: Option<SummaryRecord>,
    pub current_count: usize,
    pub done: Vec<String>,
}

/// `generate_ai_summary` 请求。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GenerateSummaryReq {
    pub name: String,
    pub date: String,
    pub force: bool,
}

/// `generate_ai_summary` 响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerateSummaryResp {
    pub summary: SummaryRecord,
    pub cached: bool,
}

/// 预处理后的单条有效动态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreprocessedRow {
    pub time: String,
    pub kind: String,
    pub bar: String,
    pub ctx_kind: String,
    pub ctx_text: String,
    pub body: String,
    pub quote_user: String,
    pub quote_text: String,
}

// ---------- 纯函数工具（与 summary.py / server.py 严格等价）----------

/// 脱敏展示 API Key（超过 8 字符保留前 3 后 4，绝不回传明文）。
pub fn mask_api_key(key: &str) -> String {
    let chars: Vec<char> = key.trim().chars().collect();
    if chars.len() > 8 {
        let head: String = chars[..3].iter().collect();
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("{}…{}", head, tail)
    } else if !chars.is_empty() {
        "…".to_string()
    } else {
        String::new()
    }
}

/// 校验日期格式必须为合法的 `YYYY-MM-DD`。
pub fn validate_date(date: &str) -> AppResult<NaiveDate> {
    let trimmed = date.trim();
    if trimmed.len() != 10 {
        return Err(AppError::InvalidInput("日期格式必须为 YYYY-MM-DD".into()));
    }
    NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
        .map_err(|_| AppError::InvalidInput(format!("日期不合法：{}", trimmed)))
}

/// 归一化 OpenAI 兼容接口地址，自动补齐 `https://` 与 `/chat/completions`。
pub fn normalize_endpoint(base_url: &str) -> AppResult<String> {
    let mut b = base_url.trim().trim_end_matches('/').to_string();
    if b.is_empty() {
        return Err(AppError::InvalidInput("接口地址为空".into()));
    }
    if !(b.starts_with("http://") || b.starts_with("https://")) {
        b = format!("https://{}", b);
    }
    if b.ends_with("/chat/completions") {
        Ok(b)
    } else {
        Ok(format!("{}/chat/completions", b))
    }
}

fn re_stock_tag() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\$([^$()]{1,20})\((?:SH|SZ|BJ|HK|US)?(\w+)\)\$").expect("股票标记正则合法")
    })
}

fn re_ctx_prefix() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)^\[(评论|转发自|转推自)\s*(.*?)\]\s*").expect("前缀正则合法"))
}

fn re_spaces() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[ \t\u{3000}]+").expect("空白正则合法"))
}

fn re_blank_lines() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\n\s*\n+").expect("空行正则合法"))
}

/// 清洗单段文本：`$诺德股份(SH600110)$` → `诺德股份(600110)`，压缩多余空白。
pub fn clean_text(text: &str) -> String {
    let s1 = re_stock_tag().replace_all(text, "$1($2)");
    let s2 = re_spaces().replace_all(&s1, " ");
    let s3 = re_blank_lines().replace_all(&s2, "\n");
    s3.trim().to_string()
}

/// 拆分 `content` 中的 `[评论《xx》] ` / `[转发自 xx《xx》] ` 前缀。
pub fn split_ctx(content: &str) -> (String, String, String) {
    if let Some(caps) = re_ctx_prefix().captures(content) {
        let kind = caps.get(1).map(|m| m.as_str()).unwrap_or("").to_string();
        let text = caps
            .get(2)
            .map(|m| m.as_str().trim())
            .unwrap_or("")
            .to_string();
        let rest_start = caps.get(0).map(|m| m.end()).unwrap_or(0);
        (kind, text, content[rest_start..].to_string())
    } else {
        (String::new(), String::new(), content.to_string())
    }
}

/// 对一天内的动态做预处理与去噪（与 `summary.py::preprocess` 严格等价）：
/// - 丢弃纯图片/空正文条目（`"(图片)"` / `"(无正文)"`）；
/// - 若存在「转发自己的帖」与正文完全相同的「追加」，仅保留转发那条。
pub fn preprocess(items: &[MessageEntry]) -> Vec<PreprocessedRow> {
    let mut sorted: Vec<&MessageEntry> = items.iter().collect();
    sorted.sort_by(|a, b| a.time.cmp(&b.time).then_with(|| a.key.cmp(&b.key)));

    let mut rows = Vec::with_capacity(sorted.len());
    let mut forward_bodies = HashSet::new();

    for it in sorted {
        let (ctx_kind, ctx_text, raw_body) = split_ctx(&it.content);
        let body = clean_text(&raw_body);
        if body.is_empty() || body == "(无正文)" || body == "(图片)" {
            continue;
        }
        if it.kind == "转发" {
            forward_bodies.insert(body.clone());
        }
        let hhmm = it.time.get(11..16).unwrap_or("").to_string();
        let bar = if it.bar.is_empty() {
            String::new()
        } else {
            it.bar.replacen('吧', "", 1)
        };
        let ctx_short: String = clean_text(&ctx_text).chars().take(24).collect();
        rows.push(PreprocessedRow {
            time: hhmm,
            kind: it.kind.clone(),
            bar,
            ctx_kind,
            ctx_text: ctx_short,
            body,
            quote_user: it.quote_user.clone(),
            quote_text: clean_text(&it.quote_text),
        });
    }

    rows.into_iter()
        .filter(|r| !(r.kind == "追加" && forward_bodies.contains(&r.body)))
        .collect()
}

/// 将预处理后的动态格式化为喂给大模型的逐行文本。
pub fn format_rows(rows: &[PreprocessedRow]) -> String {
    let mut lines = Vec::with_capacity(rows.len());
    for r in rows {
        let where_str = if !r.bar.is_empty() && r.bar != "—" {
            format!("@{}", r.bar)
        } else {
            String::new()
        };
        if r.kind == "评论" {
            let head = format!("[{} 评论 {} 帖{}]", r.time, where_str, r.ctx_text);
            if !r.quote_text.is_empty() {
                let who = if r.quote_user.is_empty() {
                    "网友"
                } else {
                    r.quote_user.as_str()
                };
                lines.push(format!("{} 问({}): {} → 答: {}", head, who, r.quote_text, r.body));
            } else {
                lines.push(format!("{} {}", head, r.body));
            }
        } else if r.kind == "转发" {
            lines.push(format!(
                "[{} 转发 {} 原帖 {}] {}",
                r.time, where_str, r.ctx_text, r.body
            ));
        } else if r.kind == "追加" {
            lines.push(format!("[{} 追加] {}", r.time, r.body));
        } else {
            lines.push(format!("[{} {} {}] {}", r.time, r.kind, where_str, r.body));
        }
    }
    lines.join("\n")
}

/// 组装完整的 `(system_prompt, user_prompt, 有效动态条数)`。
pub fn build_prompt(
    name: &str,
    date: &str,
    items: &[MessageEntry],
    custom_request: Option<&str>,
) -> (String, String, usize) {
    let rows = preprocess(items);
    let wd = NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d")
        .map(|d| WEEKDAYS_CN[d.weekday().num_days_from_monday() as usize])
        .unwrap_or("");
    let req_body = custom_request
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_PROMPT);

    let user = format!(
        "博主：{}\n日期：{} {}\n有效动态：{} 条\n\n{}\n\n--- 以下是当天全部动态（按时间顺序）---\n{}",
        name,
        date,
        wd,
        rows.len(),
        req_body,
        format_rows(&rows)
    );
    (SYSTEM_PROMPT.to_string(), user, rows.len())
}

/// 构造 OpenAI 兼容 `/chat/completions` 请求体（含 DeepSeek `thinking` 模式参数）。
pub fn build_chat_payload(
    profile: &AiProfileStored,
    system: &str,
    user: &str,
) -> AppResult<Value> {
    if profile.api_key.trim().is_empty() {
        return Err(AppError::Config("这个配置还没填 API Key".into()));
    }
    let model = profile.model.trim();
    if model.is_empty() {
        return Err(AppError::Config("这个配置还没填模型名".into()));
    }

    let mut payload = json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user }
        ],
        "temperature": 0.3,
        "stream": false
    });

    let obj = payload.as_object_mut().expect("JSON 对象有效");
    match profile.thinking.trim() {
        "" => {}
        "off" => {
            obj.insert("thinking".to_string(), json!({ "type": "disabled" }));
        }
        mode @ ("low" | "high" | "max") => {
            obj.insert("thinking".to_string(), json!({ "type": "enabled" }));
            obj.insert("reasoning_effort".to_string(), json!(mode));
        }
        other => {
            return Err(AppError::InvalidInput(format!("thinking 取值不对：{}", other)));
        }
    }

    Ok(payload)
}

fn is_loopback_endpoint(endpoint: &str) -> bool {
    Url::parse(endpoint)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .is_some_and(|h| h == "localhost" || h == "127.0.0.1" || h == "::1" || h == "[::1]")
}

fn loopback_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .expect("构造本机直连 HTTP 客户端失败")
    })
}

fn take_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// 调用 OpenAI 兼容 `/chat/completions` 接口（非流式，不限 `max_tokens` 以免掐断思考模型）。
pub async fn chat_completion(
    http: &HttpClient,
    profile: &AiProfileStored,
    system: &str,
    user: &str,
    timeout_secs: u64,
) -> AppResult<String> {
    let endpoint = normalize_endpoint(&profile.base_url)?;
    let payload = build_chat_payload(profile, system, user)?;

    // 本机地址（如 Ollama / LM Studio / 单测 stub）直连绕过系统代理，避免被 Clash 等本地代理拦截返回 502
    let req_builder = if is_loopback_endpoint(&endpoint) {
        loopback_client().post(&endpoint)
    } else {
        http.post(&endpoint)
    };

    let resp = req_builder
        .header("Authorization", format!("Bearer {}", profile.api_key.trim()))
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(timeout_secs))
        .json(&payload)
        .send()
        .await
        .map_err(|e| AppError::Crawler(format!("连不上 AI 接口：{}", e)))?;

    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| AppError::Crawler(format!("读取 AI 响应失败：{}", e)))?;

    if !status.is_success() {
        let detail = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|v| {
                v.get("error")
                    .and_then(|e| e.get("message").and_then(Value::as_str))
                    .map(str::to_string)
            })
            .unwrap_or_else(|| body.clone());
        return Err(AppError::Crawler(format!(
            "HTTP {}：{}",
            status.as_u16(),
            take_chars(&detail, 200)
        )));
    }

    let data: Value = serde_json::from_str(&body).map_err(|_| {
        AppError::Crawler(format!("接口返回的不是 JSON：{}", take_chars(&body, 120)))
    })?;

    if let Some(err) = data.get("error").filter(|v| !v.is_null()) {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| err.to_string());
        return Err(AppError::Crawler(take_chars(&msg, 200)));
    }

    let Some(choice) = data
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
    else {
        return Err(AppError::Crawler(format!(
            "接口返回里没有 choices[0]：{}",
            take_chars(&body, 120)
        )));
    };

    let content = choice
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    if content.is_empty() {
        let reason = choice
            .get("finish_reason")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        if reason == "length" {
            return Err(AppError::Crawler(
                "模型输出被截断（finish_reason=length）：思考过程把输出上限花完了，正文是空的。把思考模式调低或关掉再试".into(),
            ));
        }
        return Err(AppError::Crawler(format!(
            "模型返回了空内容（finish_reason={}）",
            reason
        )));
    }

    Ok(content)
}

/// 测试连接探活：发极短请求验证配置连通性。
pub async fn ping_profile(http: &HttpClient, profile: &AiProfileStored) -> AppResult<String> {
    chat_completion(
        http,
        profile,
        "你是测试助手。",
        "只回复两个字：连通",
        PING_TIMEOUT_SECS,
    )
    .await
}

// ---------- AiService 编排服务 ----------

/// AI 日报业务服务（封装配置脱敏读写、缓存查询与模型调用；同时支持真实模式与 `--mock` 内存模式）。
#[derive(Clone)]
pub struct AiService {
    config_path: PathBuf,
    db: Arc<Database>,
    http: HttpClient,
    mock_mode: bool,
    mock_ai: Arc<RwLock<AiConfigStored>>,
    mock_summaries: Arc<RwLock<HashMap<(String, String), SummaryRecord>>>,
}

impl AiService {
    /// 创建 AI 日报服务实例。
    pub fn new(config_path: PathBuf, db: Arc<Database>, http: HttpClient, mock_mode: bool) -> Self {
        Self {
            config_path,
            db,
            http,
            mock_mode,
            mock_ai: Arc::new(RwLock::new(AiConfigStored::default())),
            mock_summaries: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    fn load_stored_config(&self) -> AppResult<AiConfigStored> {
        if self.mock_mode {
            return Ok(self.mock_ai.read().expect("mock_ai 锁中毒").clone());
        }
        let raw = load_raw_config(&self.config_path)?;
        match raw.ai {
            Some(val) if !val.is_null() => serde_json::from_value::<AiConfigStored>(val)
                .map_err(|e| AppError::Config(format!("解析 config.json 的 ai 字段失败：{}", e))),
            _ => Ok(AiConfigStored::default()),
        }
    }

    fn save_stored_config(&self, ai: &AiConfigStored) -> AppResult<()> {
        if self.mock_mode {
            *self.mock_ai.write().expect("mock_ai 锁中毒") = ai.clone();
            return Ok(());
        }
        let mut raw = load_raw_config(&self.config_path)?;
        raw.ai = Some(serde_json::to_value(ai)?);
        save_raw_config(&self.config_path, &raw)
    }

    fn to_public_settings(ai: &AiConfigStored) -> AiSettingsResp {
        let profiles = ai
            .profiles
            .iter()
            .map(|p| AiProfileView {
                id: p.id.clone(),
                name: p.name.clone(),
                base_url: p.base_url.clone(),
                model: p.model.clone(),
                thinking: p.thinking.clone(),
                key_hint: mask_api_key(&p.api_key),
                has_key: !p.api_key.trim().is_empty(),
            })
            .collect();
        AiSettingsResp {
            active: ai.active.clone(),
            profiles,
            prompt: ai.prompt.clone(),
            default_prompt: DEFAULT_PROMPT.to_string(),
        }
    }

    fn merge_profiles(
        existing: &[AiProfileStored],
        incoming: &[AiProfileInput],
    ) -> AppResult<Vec<AiProfileStored>> {
        let old_by_id: HashMap<&str, &AiProfileStored> =
            existing.iter().map(|p| (p.id.as_str(), p)).collect();
        let mut out = Vec::with_capacity(incoming.len());

        for p in incoming {
            let id = p
                .id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("{:08x}", rand::random::<u32>()));

            let incoming_key = p
                .api_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let api_key = incoming_key.unwrap_or_else(|| {
                old_by_id
                    .get(id.as_str())
                    .map(|old| old.api_key.clone())
                    .unwrap_or_default()
            });

            let thinking = p.thinking.trim().to_string();
            if !THINKING_MODES.contains(&thinking.as_str()) {
                return Err(AppError::InvalidInput("thinking 取值不对".into()));
            }

            let name = {
                let nm = p.name.trim();
                if nm.is_empty() {
                    "未命名".to_string()
                } else {
                    nm.to_string()
                }
            };

            out.push(AiProfileStored {
                id,
                name,
                base_url: p.base_url.trim().to_string(),
                api_key,
                model: p.model.trim().to_string(),
                thinking,
            });
        }
        Ok(out)
    }

    /// 读取脱敏后的 AI 设置（供 `get_ai_settings` / `GET /api/ai/settings`）。
    pub fn get_settings(&self) -> AppResult<AiSettingsResp> {
        let ai = self.load_stored_config()?;
        Ok(Self::to_public_settings(&ai))
    }

    /// 保存 AI 设置：未提交新 `api_key` 的配置项自动沿用磁盘原有明文 Key。
    pub fn save_settings(&self, req: SaveAiSettingsReq) -> AppResult<AiSettingsResp> {
        let old = self.load_stored_config()?;
        let merged = Self::merge_profiles(&old.profiles, &req.profiles)?;

        let active = if merged.is_empty() {
            String::new()
        } else if merged.iter().any(|p| p.id == req.active.trim()) {
            req.active.trim().to_string()
        } else {
            merged[0].id.clone()
        };

        let next = AiConfigStored {
            active,
            profiles: merged,
            prompt: req.prompt.trim().to_string(),
        };
        self.save_stored_config(&next)?;
        Ok(Self::to_public_settings(&next))
    }

    /// 测试尚未保存或已保存的 AI 接口配置（未传 Key 时按 `id` 复用已保存的 Key）。
    pub async fn test_connection(&self, req: TestAiReq) -> AppResult<TestAiResp> {
        let old = self.load_stored_config()?;
        let merged = Self::merge_profiles(&old.profiles, &[req.profile])?;
        let profile = merged
            .into_iter()
            .next()
            .ok_or_else(|| AppError::InvalidInput("缺少接口配置".into()))?;
        let reply = ping_profile(&self.http, &profile).await?;
        Ok(TestAiResp { reply })
    }

    fn load_cached_summary(&self, name: &str, date: &str) -> AppResult<Option<SummaryRecord>> {
        if self.mock_mode {
            let guard = self.mock_summaries.read().expect("mock_summaries 锁中毒");
            return Ok(guard
                .get(&(name.to_string(), date.to_string()))
                .filter(|r| !r.text.trim().is_empty())
                .cloned());
        }
        self.db.get_summary(name, date)
    }

    fn save_cached_summary(&self, rec: &SummaryRecord) -> AppResult<()> {
        if self.mock_mode {
            let mut guard = self.mock_summaries.write().expect("mock_summaries 锁中毒");
            guard.insert((rec.name.clone(), rec.date.clone()), rec.clone());
            return Ok(());
        }
        self.db.save_summary(rec)
    }

    fn list_done_names(&self, date: &str) -> AppResult<Vec<String>> {
        if self.mock_mode {
            let guard = self.mock_summaries.read().expect("mock_summaries 锁中毒");
            let mut names: Vec<String> = guard
                .values()
                .filter(|r| r.date == date && !r.text.trim().is_empty())
                .map(|r| r.name.clone())
                .collect();
            names.sort();
            return Ok(names);
        }
        self.db.list_summary_names(date)
    }

    /// 列出某博主已生成过有效日报的全部日期（按日期倒序）。
    pub fn list_summary_dates(&self, name: &str) -> AppResult<Vec<String>> {
        if self.mock_mode {
            let guard = self.mock_summaries.read().expect("mock_summaries 锁中毒");
            let mut dates: Vec<String> = guard
                .values()
                .filter(|r| r.name == name && !r.text.trim().is_empty())
                .map(|r| r.date.clone())
                .collect();
            dates.sort_by(|a, b| b.cmp(a));
            return Ok(dates);
        }
        self.db.list_summary_dates(name)
    }

    /// 查询某博主某日的缓存日报、当天有效条数以及当日已生成日报的博主列表。
    pub fn get_summary(&self, name: &str, date: &str) -> AppResult<GetSummaryResp> {
        let name = name.trim();
        let date = date.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput("缺少博主名称".into()));
        }
        validate_date(date)?;

        let summary = self.load_cached_summary(name, date)?;
        let day_items = self.db.load_day_messages(name, date)?;
        let current_count = preprocess(&day_items).len();
        let done = self.list_done_names(date)?;
        Ok(GetSummaryResp {
            summary,
            current_count,
            done,
        })
    }

    /// 生成（或按 `force` 强制重新生成）某博主某日的 AI 日报并写入缓存。
    pub async fn generate_summary(
        &self,
        req: GenerateSummaryReq,
    ) -> AppResult<GenerateSummaryResp> {
        let name = req.name.trim().to_string();
        let date = req.date.trim().to_string();
        if name.is_empty() {
            return Err(AppError::InvalidInput("缺少博主名称".into()));
        }
        validate_date(&date)?;

        let ai = self.load_stored_config()?;
        let profile = ai
            .profiles
            .iter()
            .find(|p| p.id == ai.active)
            .or_else(|| ai.profiles.first())
            .cloned()
            .ok_or_else(|| {
                AppError::Config("还没配置 AI 接口，先在「AI 设置」里添加一个".into())
            })?;

        if !req.force {
            if let Some(cached) = self.load_cached_summary(&name, &date)? {
                return Ok(GenerateSummaryResp {
                    summary: cached,
                    cached: true,
                });
            }
        }

        let day_items = self.db.load_day_messages(&name, &date)?;
        let (system, user, valid_count) =
            build_prompt(&name, &date, &day_items, Some(ai.prompt.as_str()));
        if valid_count == 0 {
            return Err(AppError::InvalidInput("这一天没有可总结的动态".into()));
        }

        let text = chat_completion(&self.http, &profile, &system, &user, SUMMARY_TIMEOUT_SECS)
            .await?;
        let record = SummaryRecord {
            name: name.clone(),
            date: date.clone(),
            model: profile.model.clone(),
            created_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            item_count: valid_count,
            text,
        };
        if let Err(e) = self.save_cached_summary(&record) {
            tracing::warn!("日报缓存写入失败：{}", e);
        }

        Ok(GenerateSummaryResp {
            summary: record,
            cached: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn sample_msg(
        key: &str,
        name: &str,
        kind: &str,
        time: &str,
        bar: &str,
        content: &str,
    ) -> MessageEntry {
        MessageEntry {
            key: key.to_string(),
            name: name.to_string(),
            kind: kind.to_string(),
            icon: String::new(),
            time: time.to_string(),
            bar: bar.to_string(),
            content: content.to_string(),
            link: String::new(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: Vec::new(),
            quote_images: Vec::new(),
        }
    }

    #[test]
    fn test_mask_key_and_endpoint_normalization() {
        assert_eq!(mask_api_key(""), "");
        assert_eq!(mask_api_key("short"), "…");
        assert_eq!(mask_api_key("sk-1234567890abcd"), "sk-…abcd");

        assert_eq!(
            normalize_endpoint("https://api.deepseek.com/").unwrap(),
            "https://api.deepseek.com/chat/completions"
        );
        assert_eq!(
            normalize_endpoint("api.openai.com/v1").unwrap(),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            normalize_endpoint("http://127.0.0.1:8080/v1/chat/completions").unwrap(),
            "http://127.0.0.1:8080/v1/chat/completions"
        );
    }

    #[test]
    fn test_preprocess_dedup_append_and_thinking_payload() {
        let mut reply = sample_msg(
            "R1",
            "老船长",
            "评论",
            "2026-09-18 10:15:00",
            "诺德股份吧",
            "[评论《算力逻辑》] 看好 $诺德股份(SH600110)$ 放量",
        );
        reply.quote_user = "粉丝A".into();
        reply.quote_text = "还能拿吗".into();

        let items = vec![
            sample_msg("P1", "老船长", "发帖", "2026-09-18 09:35:00", "中际旭创", "(图片)"),
            sample_msg("P2", "老船长", "发帖", "2026-09-18 09:36:00", "中际旭创", "(无正文)"),
            sample_msg(
                "P3",
                "老船长",
                "转发",
                "2026-09-18 10:00:00",
                "中际旭创",
                "[转发自 老船长《原帖》] 仓位控制在五成",
            ),
            sample_msg(
                "A1",
                "老船长",
                "追加",
                "2026-09-18 10:00:30",
                "—",
                "仓位控制在五成",
            ),
            reply,
        ];

        let rows = preprocess(&items);
        // 丢掉 (图片)、(无正文) 以及与转发重复的追加，仅剩 2 条
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, "转发");
        assert_eq!(rows[1].kind, "评论");

        let (_sys, user_prompt, cnt) = build_prompt("老船长", "2026-09-18", &items, None);
        assert_eq!(cnt, 2);
        assert!(user_prompt.contains("诺德股份(600110)"));
        assert!(user_prompt.contains("问(粉丝A): 还能拿吗 → 答: 看好 诺德股份(600110) 放量"));
        assert!(user_prompt.contains("周五"));

        let prof = AiProfileStored {
            id: "p1".into(),
            name: "DeepSeek".into(),
            base_url: "https://api.deepseek.com".into(),
            api_key: "sk-test-secret-key".into(),
            model: "deepseek-chat".into(),
            thinking: "low".into(),
        };
        let payload = build_chat_payload(&prof, "sys", "usr").unwrap();
        assert_eq!(payload["thinking"]["type"], "enabled");
        assert_eq!(payload["reasoning_effort"], "low");
        assert!(payload.get("max_tokens").is_none());
    }

    #[test]
    fn test_save_settings_preserves_api_key_and_config_extra_fields() {
        let dir = std::env::temp_dir().join(format!(
            "diting-ai-cfg-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.json");
        std::fs::write(
            &cfg_path,
            r#"{"poll_interval_seconds":60,"weibo_cookie":"SUB=keep_me","users":[]}"#,
        )
        .unwrap();

        let db = Arc::new(Database::open_in_memory().unwrap());
        let http = HttpClient::default_client().unwrap();
        let svc = AiService::new(cfg_path.clone(), db, http, false);

        // 首次保存带明文 key
        let s1 = svc
            .save_settings(SaveAiSettingsReq {
                active: "p1".into(),
                prompt: "精简输出".into(),
                profiles: vec![AiProfileInput {
                    id: Some("p1".into()),
                    name: "DeepSeek".into(),
                    base_url: "https://api.deepseek.com".into(),
                    model: "deepseek-chat".into(),
                    thinking: "off".into(),
                    api_key: Some("sk-secret-998877".into()),
                }],
            })
            .unwrap();
        assert_eq!(s1.profiles[0].key_hint, "sk-…8877");
        assert!(s1.profiles[0].has_key);

        // 再次保存未传 api_key，应保留原明文 key 且不破坏 config.json 其它字段
        let s2 = svc
            .save_settings(SaveAiSettingsReq {
                active: "p1".into(),
                prompt: "精简输出2".into(),
                profiles: vec![AiProfileInput {
                    id: Some("p1".into()),
                    name: "DeepSeek 新名".into(),
                    base_url: "https://api.deepseek.com".into(),
                    model: "deepseek-reasoner".into(),
                    thinking: "low".into(),
                    api_key: None,
                }],
            })
            .unwrap();
        assert_eq!(s2.profiles[0].key_hint, "sk-…8877");
        assert!(s2.profiles[0].has_key);

        let disk_json: Value =
            serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
        assert_eq!(disk_json["weibo_cookie"], "SUB=keep_me");
        assert_eq!(disk_json["ai"]["profiles"][0]["api_key"], "sk-secret-998877");

        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn spawn_openai_stub(calls: Arc<AtomicUsize>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let calls = Arc::clone(&calls);
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let mut expected_total: Option<usize> = None;
                    loop {
                        let Ok(n) = socket.read(&mut tmp).await else {
                            break;
                        };
                        if n == 0 {
                            break;
                        }
                        raw.extend_from_slice(&tmp[..n]);
                        if expected_total.is_none() {
                            if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                                let hdr_end = pos + 4;
                                let hdrs = String::from_utf8_lossy(&raw[..pos]);
                                let content_len = hdrs
                                    .lines()
                                    .find_map(|line| {
                                        let (k, v) = line.split_once(':')?;
                                        if k.trim().eq_ignore_ascii_case("content-length") {
                                            v.trim().parse::<usize>().ok()
                                        } else {
                                            None
                                        }
                                    })
                                    .unwrap_or(0);
                                expected_total = Some(hdr_end + content_len);
                            }
                        }
                        if let Some(total) = expected_total {
                            if raw.len() >= total {
                                break;
                            }
                        }
                    }
                    let req_str = String::from_utf8_lossy(&raw);
                    let seq = calls.fetch_add(1, Ordering::SeqCst) + 1;

                    let reply_text = if req_str.contains("只回复两个字：连通") {
                        "连通".to_string()
                    } else {
                        format!("## 日报第 {} 次生成\n- 核心逻辑：算力放量", seq)
                    };
                    let body = json!({
                        "id": format!("chatcmpl-{}", seq),
                        "choices": [{
                            "index": 0,
                            "message": { "role": "assistant", "content": reply_text },
                            "finish_reason": "stop"
                        }],
                        "usage": { "total_tokens": 42 }
                    })
                    .to_string();

                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });

        format!("http://{}", addr)
    }

    #[tokio::test]
    async fn test_openai_stub_generate_cache_and_force_regenerate() {
        let calls = Arc::new(AtomicUsize::new(0));
        let base_url = spawn_openai_stub(Arc::clone(&calls)).await;

        let dir = std::env::temp_dir().join(format!(
            "diting-ai-stub-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.json");

        let db = Arc::new(Database::open_in_memory().unwrap());
        db.insert_message(&sample_msg(
            "P901",
            "老船长",
            "发帖",
            "2026-09-18 10:30:00",
            "中际旭创",
            "光模块 1.6T 订单继续超预期",
        ))
        .unwrap();

        let http = HttpClient::default_client().unwrap();
        let svc = AiService::new(cfg_path, Arc::clone(&db), http, false);

        svc.save_settings(SaveAiSettingsReq {
            active: "stub".into(),
            prompt: String::new(),
            profiles: vec![AiProfileInput {
                id: Some("stub".into()),
                name: "本地测试模型".into(),
                base_url: base_url.clone(),
                model: "mock-llm".into(),
                thinking: String::new(),
                api_key: Some("sk-local-stub-123456".into()),
            }],
        })
        .unwrap();

        // 1) 测试连接（未传 key 自动复用已保存 key）
        let ping = svc
            .test_connection(TestAiReq {
                profile: AiProfileInput {
                    id: Some("stub".into()),
                    name: "本地测试模型".into(),
                    base_url,
                    model: "mock-llm".into(),
                    thinking: String::new(),
                    api_key: None,
                },
            })
            .await
            .unwrap();
        assert_eq!(ping.reply, "连通");
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 2) 首次生成（走网络并落盘 summaries 表）
        let g1 = svc
            .generate_summary(GenerateSummaryReq {
                name: "老船长".into(),
                date: "2026-09-18".into(),
                force: false,
            })
            .await
            .unwrap();
        assert!(!g1.cached);
        assert!(g1.summary.text.contains("第 2 次生成"));
        assert_eq!(g1.summary.item_count, 1);
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // 3) 再次请求不带 force → 直接命中缓存，不调模型
        let g2 = svc
            .generate_summary(GenerateSummaryReq {
                name: "老船长".into(),
                date: "2026-09-18".into(),
                force: false,
            })
            .await
            .unwrap();
        assert!(g2.cached);
        assert_eq!(g2.summary.text, g1.summary.text);
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // 4) force=true → 强制重新生成并覆盖缓存
        let g3 = svc
            .generate_summary(GenerateSummaryReq {
                name: "老船长".into(),
                date: "2026-09-18".into(),
                force: true,
            })
            .await
            .unwrap();
        assert!(!g3.cached);
        assert!(g3.summary.text.contains("第 3 次生成"));
        assert_eq!(calls.load(Ordering::SeqCst), 3);

        // 5) get_summary 读到最新缓存 + done 列表含老船长
        let queried = svc.get_summary("老船长", "2026-09-18").unwrap();
        assert_eq!(queried.current_count, 1);
        assert_eq!(queried.done, vec!["老船长".to_string()]);
        assert_eq!(queried.summary.unwrap().text, g3.summary.text);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
