//! 语音播报管理器与文本清洗（支持豆包语音合成大模型 3.0 与 Windows 原生 `System.Speech` 兜底）。
//!
//! 特性：
//! - 豆包 3.0 单向流式 HTTP JSONL 接口（`POST https://voice.cn-beijing.volces.com/api/v3/text-to-speech/{voice_id}/streaming`），
//!   使用 `X-Api-Key` 鉴权，解码 MP3 后通过 `rodio` 在后台线程直接播放，锁屏/托盘均不中断；
//! - 支持按监控用户分配专属 `voice_id`，缺省时自动回落至全局默认音色；
//! - 豆包接口网络异常、未配 Key 或音色不可用时，日常监控播报自动无感降级到 Windows `System.Speech`；
//! - 保持单批新动态超过 3 条自动合并为一条摘要、清洗 `$股票(代码)$` / URL / 表情标记等既有播报语义。

use std::collections::VecDeque;
use std::io::Cursor;
#[cfg(windows)]
use std::io::Write;
use std::process::Child;
#[cfg(windows)]
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use base64::Engine as _;
use regex::Regex;
use reqwest::header::{HeaderMap, HeaderValue, CONTENT_TYPE};
use serde_json::Value;

use crate::models::{DesktopSettings, MessageEntry, DEFAULT_DOUBAO_VOICE};

/// 有界播报队列上限（与旧版 `queue.Queue(maxsize=30)` 一致）。
const MAX_TTS_QUEUE: usize = 30;
/// 超过该条数时合并播报，避免刷屏朗读过久。
pub const BATCH_MERGE_THRESHOLD: usize = 3;
/// 默认语音测试文案。
pub const DEFAULT_TEST_SPEECH: &str = "语音播报测试，当前语速正常";
/// 豆包语音合成大模型 3.0 接入域名。
const DOUBAO_TTS_BASE_URL: &str = "https://voice.cn-beijing.volces.com";
/// 豆包语音合成大模型 3.0 模型 ID。
const DOUBAO_TTS_MODEL_ID: &str = "doubao-seed-tts-3.0";
/// 豆包 HTTP 请求超时（秒）。
const DOUBAO_TTS_TIMEOUT_SECS: u64 = 15;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 常驻 PowerShell `System.Speech` 播报脚本（兜底及系统语音模式）。
#[cfg(windows)]
const TTS_PS_SCRIPT: &str = r#"
[Console]::InputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Speech
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer
$v = $s.GetInstalledVoices() | Where-Object { $_.Enabled -and $_.VoiceInfo.Culture.Name -like 'zh-CN*' } | Select-Object -First 1
if (-not $v) { $v = $s.GetInstalledVoices() | Where-Object { $_.Enabled -and $_.VoiceInfo.Culture.Name -like 'zh*' } | Select-Object -First 1 }
if ($v) { $s.SelectVoice($v.VoiceInfo.Name) }
while ($null -ne ($line = [Console]::In.ReadLine())) {
  if ($line -eq '') { continue }
  try {
    $obj = $line | ConvertFrom-Json
    $s.Rate = [Math]::Max(-10, [Math]::Min(10, [int]$obj.rate))
    $s.Volume = [Math]::Max(0, [Math]::Min(100, [int]$obj.vol))
    $s.Speak([string]$obj.text)
  } catch {}
}
"#;

fn re_ctx() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^\[(评论|转发自|转推自)([^\]《]*)(?:《([^》]*)》)?\]\s*")
            .expect("TTS 上下文正则有效")
    })
}

fn re_stock() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\$([^\$\r\n\(\)]+?)\((?:[A-Za-z]{2})?\d{6}\)\$")
            .expect("TTS 股票标签正则有效")
    })
}

fn re_url() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"https?://\S+").expect("TTS URL 正则有效"))
}

fn re_emoji() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\[([^\[\]]{1,6})\]").expect("TTS 表情正则有效"))
}

/// 清洗单段朗读文本：剥除 `$股票(代码)$` 的代码与美元符号、去除 URL、展开 `[表情]`、折叠空白并按字符数截断。
pub fn clean_speech_chunk(text: &str, limit: usize) -> String {
    let s1 = re_stock().replace_all(text, "$1 ");
    let s2 = re_url().replace_all(&s1, "");
    let s3 = re_emoji().replace_all(&s2, "$1 ");
    let normalized = s3.split_whitespace().collect::<Vec<_>>().join(" ");
    if limit > 0 && normalized.chars().count() > limit {
        let prefix: String = normalized.chars().take(limit).collect();
        format!("{prefix}……")
    } else {
        normalized
    }
}

/// 把展示条目清洗成适合语音播报的自然中文句子：用户名 + 在哪个股吧 + 类型 + 正文。
pub fn format_speech_text(entry: &MessageEntry) -> String {
    let mut raw = entry.content.as_str();
    let mut ctx_title = String::new();
    if let Some(caps) = re_ctx().captures(raw) {
        if let Some(title_m) = caps.get(3) {
            ctx_title = clean_speech_chunk(title_m.as_str(), 30);
        }
        if let Some(full_m) = caps.get(0) {
            raw = &raw[full_m.end()..];
        }
    }

    let body = clean_speech_chunk(raw, 180);
    let is_media_only = body.is_empty() || body == "(无正文)" || body == "(图片)";
    let media_desc = if is_media_only {
        let n = entry.images.len();
        if n > 1 {
            format!("发了{n}张图片")
        } else if n == 1 {
            "发了一张图片".to_string()
        } else {
            "有一条新动态".to_string()
        }
    } else {
        String::new()
    };

    let mut bar = entry.bar.trim();
    if bar == "—" {
        bar = "";
    } else if bar.ends_with("股吧") && bar.chars().count() > 2 {
        bar = bar.strip_suffix("股吧").unwrap_or(bar);
    } else if bar.ends_with('吧') && bar.chars().count() > 1 {
        bar = bar.strip_suffix('吧').unwrap_or(bar);
    }
    let loc = if bar.is_empty() {
        String::new()
    } else {
        format!("在{bar}股吧")
    };

    let name = entry.name.trim();
    let kind = {
        let k = entry.kind.trim();
        if k.is_empty() { "动态" } else { k }
    };
    let quote = clean_speech_chunk(&entry.quote_text, 40);

    if kind == "评论" && !quote.is_empty() {
        let tail = if is_media_only {
            media_desc
        } else {
            format!("说“{body}”")
        };
        return format!("{name}{loc}回复评论“{quote}”，{tail}");
    }
    if kind == "评论" && !ctx_title.is_empty() {
        let tail = if is_media_only {
            media_desc
        } else {
            format!("说“{body}”")
        };
        return format!("{name}{loc}评论帖子“{ctx_title}”，{tail}");
    }
    if (kind == "转发" || kind == "转推") && is_media_only && !ctx_title.is_empty() {
        return format!("{name}{loc}转发了“{ctx_title}”");
    }
    if is_media_only {
        return format!("{name}{loc}{kind}，{media_desc}");
    }
    format!("{name}{loc}{kind}说“{body}”")
}

/// 生成单批新动态的播报文本列表：超过 3 条时合并为一条摘要，否则逐条朗读。
pub fn format_batch_speech(name: &str, entries: &[MessageEntry]) -> Vec<String> {
    if entries.is_empty() {
        return Vec::new();
    }
    if entries.len() > BATCH_MERGE_THRESHOLD {
        let latest = format_speech_text(entries.last().expect("非空切片必有末项"));
        vec![format!(
            "{}收到{}条新消息，最新一条：{}",
            name.trim(),
            entries.len(),
            latest
        )]
    } else {
        entries.iter().map(format_speech_text).collect()
    }
}

/// 将应用语速（`0.8..=1.6`）映射为 Windows SAPI `Rate`（`-10..=10`）。
pub fn to_sapi_rate(rate: f64) -> i32 {
    let clamped = rate.clamp(0.8, 1.6);
    (((clamped - 1.0) * 5.0).round() as i32).clamp(-10, 10)
}

/// 运行时 TTS 引擎配置（由 `DesktopSettings` 与 `AppConfig.proxy` 同步而来）。
#[derive(Debug, Clone)]
pub struct TtsEngineConfig {
    /// `"system"` 或 `"doubao"`
    pub provider: String,
    pub doubao_api_key: String,
    pub doubao_default_voice: String,
    pub proxy: Option<String>,
}

impl Default for TtsEngineConfig {
    fn default() -> Self {
        Self {
            provider: "system".to_string(),
            doubao_api_key: String::new(),
            doubao_default_voice: DEFAULT_DOUBAO_VOICE.to_string(),
            proxy: None,
        }
    }
}

impl TtsEngineConfig {
    pub fn from_desktop(desktop: &DesktopSettings, proxy: Option<&str>) -> Self {
        Self {
            provider: desktop.tts_provider.clone(),
            doubao_api_key: desktop.doubao_api_key.trim().to_string(),
            doubao_default_voice: if desktop.doubao_default_voice.trim().is_empty() {
                DEFAULT_DOUBAO_VOICE.to_string()
            } else {
                desktop.doubao_default_voice.trim().to_string()
            },
            proxy: proxy
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        }
    }
}

/// 构造豆包语音合成大模型 3.0 HTTP 单向流式请求体。
pub fn build_doubao_v3_payload(text: &str, rate: f64) -> Value {
    let speed = ((rate.clamp(0.5, 2.0)) * 100.0).round() / 100.0;
    serde_json::json!({
        "text": text,
        "model_id": DOUBAO_TTS_MODEL_ID,
        "language_code": "auto",
        "output_format": {
            "format": "mp3",
            "sample_rate": 24000,
            "bit_rate": 64000,
        },
        "voice_settings": {
            "speed": speed,
            "volume": 1.0,
            "pitch": 0,
        },
        "enable_subtitle": false,
        "enable_inline_tag": false,
    })
}

/// 解析豆包 3.0 单向流式接口返回的 JSONL 文本，提取拼接后的 MP3 音频字节或可读错误。
pub fn parse_doubao_jsonl_audio(body: &str) -> Result<Vec<u8>, String> {
    let mut audio_bytes = Vec::new();
    for raw_line in body.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let val: Value = serde_json::from_str(line)
            .map_err(|e| format!("解析豆包响应 JSONL 失败：{e}"))?;
        let event = val.get("event").and_then(Value::as_str).unwrap_or("");
        match event {
            "audio" => {
                if let Some(b64) = val.get("audio").and_then(Value::as_str) {
                    if !b64.is_empty() {
                        let chunk = base64::engine::general_purpose::STANDARD
                            .decode(b64)
                            .map_err(|e| format!("解码豆包音频 Base64 失败：{e}"))?;
                        audio_bytes.extend_from_slice(&chunk);
                    }
                }
            }
            "error" => {
                return Err(format_doubao_error(&val));
            }
            "ready" | "alignment" | "final" => {}
            _ => {
                if val.get("error").is_some() {
                    return Err(format_doubao_error(&val));
                }
            }
        }
    }

    if audio_bytes.is_empty() {
        return Err("豆包语音未返回音频数据".to_string());
    }
    Ok(audio_bytes)
}

fn format_doubao_error(val: &Value) -> String {
    let err_obj = val.get("error").unwrap_or(val);
    let code = err_obj
        .get("code")
        .and_then(|v| {
            v.as_str()
                .map(str::to_string)
                .or_else(|| v.as_i64().map(|n| n.to_string()))
        })
        .unwrap_or_default();
    let msg = err_obj
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("未知错误");
    if code.is_empty() {
        format!("豆包语音合成失败：{msg}")
    } else {
        format!("豆包语音合成失败（{code}）：{msg}")
    }
}

fn build_tts_http_client(proxy: Option<&str>) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(DOUBAO_TTS_TIMEOUT_SECS))
        .connect_timeout(Duration::from_secs(8));
    if let Some(p) = proxy.map(str::trim).filter(|s| !s.is_empty()) {
        let px = reqwest::Proxy::all(p).map_err(|e| format!("代理配置无效：{e}"))?;
        builder = builder.proxy(px);
    }
    builder
        .build()
        .map_err(|e| format!("初始化语音 HTTP 客户端失败：{e}"))
}

/// 调用豆包语音合成大模型 3.0 HTTP 单向流式接口，返回完整 MP3 字节流。
pub async fn synthesize_doubao_mp3(
    api_key: &str,
    voice_id: &str,
    text: &str,
    rate: f64,
    proxy: Option<&str>,
) -> Result<Vec<u8>, String> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err("未配置豆包语音 API Key".to_string());
    }
    let vid = voice_id.trim();
    if vid.is_empty() {
        return Err("未指定豆包音色 ID".to_string());
    }

    let client = build_tts_http_client(proxy)?;
    let encoded_voice: String = url::form_urlencoded::byte_serialize(vid.as_bytes()).collect();
    let url = format!("{DOUBAO_TTS_BASE_URL}/api/v3/text-to-speech/{encoded_voice}/streaming");

    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(
        "X-Api-Key",
        HeaderValue::from_str(key).map_err(|_| "API Key 包含非法字符".to_string())?,
    );
    let req_id = format!("{:032x}", rand::random::<u128>());
    if let Ok(hv) = HeaderValue::from_str(&req_id) {
        headers.insert("X-Request-Id", hv);
    }

    let payload = build_doubao_v3_payload(text, rate);
    let resp = client
        .post(&url)
        .headers(headers)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("请求豆包语音接口失败：{e}"))?;

    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| format!("读取豆包语音响应失败：{e}"))?;

    if !status.is_success() {
        if let Ok(val) = serde_json::from_str::<Value>(body.trim()) {
            return Err(format_doubao_error(&val));
        }
        // 兼容多行 JSONL 中带 error 事件的非 200 响应
        for line in body.lines() {
            if let Ok(val) = serde_json::from_str::<Value>(line.trim()) {
                if val.get("event").and_then(Value::as_str) == Some("error")
                    || val.get("error").is_some()
                {
                    return Err(format_doubao_error(&val));
                }
            }
        }
        let snippet: String = body.trim().chars().take(120).collect();
        return Err(format!("豆包语音接口返回 HTTP {}：{}", status.as_u16(), snippet));
    }

    parse_doubao_jsonl_audio(&body)
}

#[derive(Debug, Clone)]
struct SpeechJob {
    text: String,
    voice: Option<String>,
    rate: f64,
    volume: u8,
    generation: u64,
    /// 测试语音时已提前合成好的 MP3 字节，避免二次请求
    prebuilt_mp3: Option<Vec<u8>>,
    /// 强制走 Windows 系统语音（例如测试语音时显式选了系统引擎）
    force_system: bool,
}

struct QueueState {
    queue: VecDeque<SpeechJob>,
    shutdown: bool,
    default_rate: f64,
    default_volume: u8,
    engine_cfg: TtsEngineConfig,
}

/// 语音播报管理器（支持豆包 3.0 与 Windows `System.Speech` 自动兜底）。
#[derive(Clone)]
pub struct TtsManager {
    inner: Arc<TtsInner>,
}

struct TtsInner {
    state: Mutex<QueueState>,
    condvar: Condvar,
    proc: Mutex<Option<Child>>,
    active_sink: Mutex<Option<Arc<rodio::Sink>>>,
    cancel_gen: AtomicU64,
}

impl Drop for TtsInner {
    fn drop(&mut self) {
        self.cancel_gen.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut st) = self.state.lock() {
            st.queue.clear();
            st.shutdown = true;
            self.condvar.notify_all();
        }
        TtsManager::stop_active_playback(self);
    }
}

impl Default for TtsManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TtsManager {
    /// 创建语音播报管理器并启动常驻后台消费线程。
    pub fn new() -> Self {
        let inner = Arc::new(TtsInner {
            state: Mutex::new(QueueState {
                queue: VecDeque::with_capacity(MAX_TTS_QUEUE),
                shutdown: false,
                default_rate: 1.0,
                default_volume: 80,
                engine_cfg: TtsEngineConfig::default(),
            }),
            condvar: Condvar::new(),
            proc: Mutex::new(None),
            active_sink: Mutex::new(None),
            cancel_gen: AtomicU64::new(0),
        });

        let worker_inner = Arc::clone(&inner);
        let _ = thread::Builder::new()
            .name("diting-tts".to_string())
            .spawn(move || Self::worker_loop(worker_inner));

        Self { inner }
    }

    /// 更新默认语速（`0.8..=1.6`）与音量（`0..=100`）。
    pub fn set_defaults(&self, rate: f64, volume: u8) {
        if let Ok(mut st) = self.inner.state.lock() {
            st.default_rate = (rate.clamp(0.8, 1.6) * 10.0).round() / 10.0;
            st.default_volume = volume.min(100);
        }
    }

    /// 同步豆包引擎配置（引擎类型、API Key、全局默认音色、代理）。
    pub fn set_engine_config(&self, cfg: TtsEngineConfig) {
        if let Ok(mut st) = self.inner.state.lock() {
            st.engine_cfg = cfg;
        }
    }

    /// 仅更新 HTTP 代理（配置管理更新代理时调用）。
    pub fn set_proxy(&self, proxy: Option<&str>) {
        if let Ok(mut st) = self.inner.state.lock() {
            st.engine_cfg.proxy = proxy
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
    }

    /// 将单条文案加入播报队列；`interrupt = true` 时先打断当前播报并清空待播队列。
    pub fn speak(
        &self,
        text: &str,
        voice: Option<&str>,
        rate: Option<f64>,
        volume: Option<u8>,
        interrupt: bool,
    ) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return false;
        }
        if interrupt {
            self.stop();
        }

        let Ok(mut st) = self.inner.state.lock() else {
            return false;
        };
        if st.shutdown {
            return false;
        }
        let vol = volume.unwrap_or(st.default_volume).min(100);
        if vol == 0 {
            return false;
        }
        let rt = rate.unwrap_or(st.default_rate).clamp(0.8, 1.6);
        let generation = self.inner.cancel_gen.load(Ordering::SeqCst);

        if st.queue.len() >= MAX_TTS_QUEUE {
            st.queue.pop_front();
        }
        st.queue.push_back(SpeechJob {
            text: trimmed.to_string(),
            voice: voice
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            rate: rt,
            volume: vol,
            generation,
            prebuilt_mp3: None,
            force_system: false,
        });
        self.inner.condvar.notify_one();
        true
    }

    /// 播报某位博主本轮的一批新动态（超过 3 条自动合并为一条摘要），透传该用户专属音色。
    pub fn speak_entries(&self, name: &str, entries: &[MessageEntry], voice: Option<&str>) {
        for sentence in format_batch_speech(name, entries) {
            self.speak(&sentence, voice, None, None, false);
        }
    }

    /// 异步试听语音（支持未保存前实时传入草稿 `provider` / `api_key` / `voice`），
    /// 豆包合成出错时直接返回可读错误给界面提示，不静默吞掉。
    pub async fn test_speak(
        &self,
        text: Option<&str>,
        rate: Option<f64>,
        volume: Option<u8>,
        voice: Option<&str>,
        provider_override: Option<&str>,
        api_key_override: Option<&str>,
    ) -> Result<(), String> {
        let content = text
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_TEST_SPEECH);

        let (eff_rate, eff_vol, cfg) = {
            let st = self
                .inner
                .state
                .lock()
                .map_err(|_| "语音引擎状态不可用".to_string())?;
            let vol = volume.unwrap_or(st.default_volume).min(100);
            let rt = rate.unwrap_or(st.default_rate).clamp(0.8, 1.6);
            (rt, vol, st.engine_cfg.clone())
        };

        if eff_vol == 0 {
            return Err("语音音量为 0，请调大音量后再试听".to_string());
        }

        let eff_provider = provider_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(cfg.provider.as_str());

        if eff_provider == "doubao" {
            let eff_key = api_key_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(cfg.doubao_api_key.as_str());
            let eff_voice = voice
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(cfg.doubao_default_voice.as_str());

            let mp3 = synthesize_doubao_mp3(
                eff_key,
                eff_voice,
                content,
                eff_rate,
                cfg.proxy.as_deref(),
            )
            .await?;

            self.stop();
            let Ok(mut st) = self.inner.state.lock() else {
                return Err("语音队列不可用".to_string());
            };
            if st.shutdown {
                return Err("语音引擎已关闭".to_string());
            }
            let generation = self.inner.cancel_gen.load(Ordering::SeqCst);
            st.queue.push_back(SpeechJob {
                text: content.to_string(),
                voice: Some(eff_voice.to_string()),
                rate: eff_rate,
                volume: eff_vol,
                generation,
                prebuilt_mp3: Some(mp3),
                force_system: false,
            });
            self.inner.condvar.notify_one();
            return Ok(());
        }

        #[cfg(not(windows))]
        {
            return Err("当前系统不支持 Windows 原生语音，请切换为豆包语音大模型".to_string());
        }

        #[cfg(windows)]
        {
            self.stop();
            let Ok(mut st) = self.inner.state.lock() else {
                return Err("语音队列不可用".to_string());
            };
            if st.shutdown {
                return Err("语音引擎已关闭".to_string());
            }
            let generation = self.inner.cancel_gen.load(Ordering::SeqCst);
            st.queue.push_back(SpeechJob {
                text: content.to_string(),
                voice: None,
                rate: eff_rate,
                volume: eff_vol,
                generation,
                prebuilt_mp3: None,
                force_system: true,
            });
            self.inner.condvar.notify_one();
            Ok(())
        }
    }

    /// 清空待播队列并立即终止当前播放（无论是豆包音频还是系统语音）。
    pub fn stop(&self) {
        self.inner.cancel_gen.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut st) = self.inner.state.lock() {
            st.queue.clear();
        }
        Self::stop_active_playback(&self.inner);
    }

    /// 关闭后台语音线程并清理资源（应用退出时调用）。
    pub fn shutdown(&self) {
        self.inner.cancel_gen.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut st) = self.inner.state.lock() {
            st.queue.clear();
            st.shutdown = true;
            self.inner.condvar.notify_all();
        }
        Self::stop_active_playback(&self.inner);
    }

    fn stop_active_playback(inner: &TtsInner) {
        if let Ok(mut sink_guard) = inner.active_sink.lock() {
            if let Some(sink) = sink_guard.take() {
                sink.stop();
            }
        }
        Self::terminate_proc(inner);
    }

    fn terminate_proc(inner: &TtsInner) {
        let child = inner.proc.lock().ok().and_then(|mut g| g.take());
        if let Some(mut c) = child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn play_mp3_bytes(
        inner: &TtsInner,
        mp3_bytes: Vec<u8>,
        volume: u8,
        generation: u64,
    ) -> Result<(), String> {
        if inner.cancel_gen.load(Ordering::SeqCst) != generation {
            return Ok(());
        }

        let (_stream, stream_handle) = rodio::OutputStream::try_default()
            .map_err(|e| format!("打开系统音频输出设备失败：{e}"))?;
        let sink = Arc::new(
            rodio::Sink::try_new(&stream_handle)
                .map_err(|e| format!("创建音频播放器失败：{e}"))?,
        );
        sink.set_volume((volume as f32 / 100.0).clamp(0.0, 1.0));

        let source = rodio::Decoder::new(Cursor::new(mp3_bytes))
            .map_err(|e| format!("解码豆包 MP3 音频失败：{e}"))?;
        sink.append(source);

        {
            let Ok(mut guard) = inner.active_sink.lock() else {
                sink.stop();
                return Ok(());
            };
            if inner.cancel_gen.load(Ordering::SeqCst) != generation {
                sink.stop();
                return Ok(());
            }
            *guard = Some(Arc::clone(&sink));
        }

        sink.sleep_until_end();

        if let Ok(mut guard) = inner.active_sink.lock() {
            if guard.as_ref().is_some_and(|s| Arc::ptr_eq(s, &sink)) {
                *guard = None;
            }
        }
        Ok(())
    }

    #[cfg(windows)]
    fn spawn_tts_proc() -> std::io::Result<Child> {
        use std::os::windows::process::CommandExt;

        Command::new("powershell")
            .args(["-NoProfile", "-Command", TTS_PS_SCRIPT])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
    }

    #[cfg(windows)]
    fn speak_via_sapi(inner: &TtsInner, text: &str, rate: f64, volume: u8, generation: u64) {
        if inner.cancel_gen.load(Ordering::SeqCst) != generation {
            return;
        }
        let payload = serde_json::json!({
            "text": text,
            "rate": to_sapi_rate(rate),
            "vol": volume,
        });
        let line = format!("{payload}\n");

        for _ in 0..2 {
            if inner.cancel_gen.load(Ordering::SeqCst) != generation {
                return;
            }
            let write_res = {
                let Ok(mut guard) = inner.proc.lock() else {
                    break;
                };
                let need_spawn = match guard.as_mut() {
                    Some(child) => child.try_wait().ok().flatten().is_some(),
                    None => true,
                };
                if need_spawn {
                    if let Some(mut old) = guard.take() {
                        let _ = old.kill();
                        let _ = old.wait();
                    }
                    match Self::spawn_tts_proc() {
                        Ok(child) => *guard = Some(child),
                        Err(e) => {
                            tracing::warn!(target: "tts", error = %e, "启动 PowerShell TTS 子进程失败");
                            break;
                        }
                    }
                }

                match guard.as_mut().and_then(|c| c.stdin.as_mut()) {
                    Some(stdin) => stdin
                        .write_all(line.as_bytes())
                        .and_then(|_| stdin.flush()),
                    None => Err(std::io::Error::new(
                        std::io::ErrorKind::BrokenPipe,
                        "TTS 子进程 stdin 不可用",
                    )),
                }
            };

            if write_res.is_ok() {
                break;
            }
            Self::terminate_proc(inner);
        }
    }

    #[cfg(not(windows))]
    fn speak_via_sapi(_inner: &TtsInner, _text: &str, _rate: f64, _volume: u8, _generation: u64) {}

    fn worker_loop(inner: Arc<TtsInner>) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok();

        loop {
            let (job, cfg) = {
                let Ok(mut st) = inner.state.lock() else {
                    break;
                };
                while st.queue.is_empty() && !st.shutdown {
                    st = match inner.condvar.wait(st) {
                        Ok(guard) => guard,
                        Err(_) => return,
                    };
                }
                if st.shutdown {
                    break;
                }
                let Some(job) = st.queue.pop_front() else {
                    continue;
                };
                (job, st.engine_cfg.clone())
            };

            if job.text.is_empty() || job.volume == 0 {
                continue;
            }
            if inner.cancel_gen.load(Ordering::SeqCst) != job.generation {
                continue;
            }

            // 1. 测试语音已提前合成好的 MP3 直接播放
            if let Some(mp3) = job.prebuilt_mp3 {
                if let Err(e) = Self::play_mp3_bytes(&inner, mp3, job.volume, job.generation) {
                    tracing::warn!(target: "tts", error = %e, "播放豆包测试音频失败");
                }
                continue;
            }

            // 2. 豆包语音大模型 3.0 合成 + 播放（失败时自动降级为系统语音）
            let use_doubao = !job.force_system
                && cfg.provider == "doubao"
                && !cfg.doubao_api_key.trim().is_empty();

            if use_doubao {
                let voice_id = job
                    .voice
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(cfg.doubao_default_voice.as_str());

                let synth_res = match rt.as_ref() {
                    Some(runtime) => runtime.block_on(synthesize_doubao_mp3(
                        &cfg.doubao_api_key,
                        voice_id,
                        &job.text,
                        job.rate,
                        cfg.proxy.as_deref(),
                    )),
                    None => Err("异步运行时初始化失败".to_string()),
                };

                match synth_res {
                    Ok(mp3) => {
                        match Self::play_mp3_bytes(&inner, mp3, job.volume, job.generation) {
                            Ok(()) => continue,
                            Err(e) => {
                                tracing::warn!(
                                    target: "tts",
                                    error = %e,
                                    "豆包 MP3 播放失败，降级使用系统语音"
                                );
                            }
                        }
                    }
                    Err(e) => {
                        tracing::warn!(
                            target: "tts",
                            voice = voice_id,
                            error = %e,
                            "豆包语音合成失败，降级使用系统语音"
                        );
                    }
                }
            }

            // 3. Windows 原生 System.Speech 播报（系统模式或豆包异常兜底）
            Self::speak_via_sapi(&inner, &job.text, job.rate, job.volume, job.generation);
        }

        Self::stop_active_playback(&inner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entry() -> MessageEntry {
        MessageEntry {
            key: "P1001".to_string(),
            name: "张三".to_string(),
            kind: "发帖".to_string(),
            icon: "📝".to_string(),
            time: "2026-12-22 10:00:00".to_string(),
            bar: "中际旭创吧".to_string(),
            content: "看好 $中际旭创(SZ300308)$ 业绩 https://example.com/a [赞]".to_string(),
            link: String::new(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: Vec::new(),
            quote_images: Vec::new(),
        }
    }

    #[test]
    fn test_clean_speech_chunk_strips_stock_code_url_and_emoji() {
        let cleaned = clean_speech_chunk(
            "关注 $中际旭创(SZ300308)$ 和 $贵州茅台(600519)$ 详情 https://guba.eastmoney.com/x [大笑]",
            180,
        );
        assert_eq!(cleaned, "关注 中际旭创 和 贵州茅台 详情 大笑");

        let truncated = clean_speech_chunk("一二三四五六七八", 5);
        assert_eq!(truncated, "一二三四五……");
    }

    #[test]
    fn test_format_speech_text_post_comment_quote_forward_media() {
        // 1. 普通发帖
        let post = sample_entry();
        assert_eq!(
            format_speech_text(&post),
            "张三在中际旭创股吧发帖说“看好 中际旭创 业绩 赞”"
        );

        // 2. 评论帖子（带 [评论《标题》] 前缀）
        let mut comment = sample_entry();
        comment.kind = "评论".to_string();
        comment.bar = "新易盛股吧".to_string();
        comment.content = "[评论《算力逻辑复盘》] 赞同这个判断".to_string();
        assert_eq!(
            format_speech_text(&comment),
            "张三在新易盛股吧评论帖子“算力逻辑复盘”，说“赞同这个判断”"
        );

        // 3. 回复他人评论（带 quote_text）
        let mut reply = comment.clone();
        reply.quote_text = "我觉得还有空间".to_string();
        assert_eq!(
            format_speech_text(&reply),
            "张三在新易盛股吧回复评论“我觉得还有空间”，说“赞同这个判断”"
        );

        // 4. 纯图片动态
        let mut media = sample_entry();
        media.bar = "—".to_string();
        media.content = "(图片)".to_string();
        media.images = vec!["https://a.jpg".into(), "https://b.jpg".into()];
        assert_eq!(format_speech_text(&media), "张三发帖，发了2张图片");

        // 5. 无正文转发
        let mut fwd = sample_entry();
        fwd.kind = "转发".to_string();
        fwd.bar = "—".to_string();
        fwd.content = "[转发自 李四《二季报点评》] ".to_string();
        assert_eq!(format_speech_text(&fwd), "张三转发了“二季报点评”");
    }

    #[test]
    fn test_format_batch_speech_merges_over_three() {
        let e1 = sample_entry();
        let mut e2 = sample_entry();
        e2.content = "第二条消息".to_string();
        let mut e3 = sample_entry();
        e3.content = "第三条消息".to_string();
        let mut e4 = sample_entry();
        e4.content = "第四条最新消息".to_string();

        // <= 3 条逐条播报
        let small = format_batch_speech("张三", &[e1.clone(), e2.clone(), e3.clone()]);
        assert_eq!(small.len(), 3);

        // > 3 条合并为 1 条
        let large = format_batch_speech("张三", &[e1, e2, e3, e4]);
        assert_eq!(large.len(), 1);
        assert!(large[0].starts_with("张三收到4条新消息，最新一条："));
        assert!(large[0].contains("第四条最新消息"));
    }

    #[test]
    fn test_to_sapi_rate() {
        assert_eq!(to_sapi_rate(1.0), 0);
        assert_eq!(to_sapi_rate(0.8), -1);
        assert_eq!(to_sapi_rate(1.6), 3);
        assert_eq!(to_sapi_rate(5.0), 3);
    }

    #[test]
    fn test_build_doubao_v3_payload() {
        let p = build_doubao_v3_payload("测试文本", 1.2);
        assert_eq!(p["text"], "测试文本");
        assert_eq!(p["model_id"], "doubao-seed-tts-3.0");
        assert_eq!(p["language_code"], "auto");
        assert_eq!(p["output_format"]["format"], "mp3");
        assert_eq!(p["output_format"]["sample_rate"], 24000);
        assert_eq!(p["output_format"]["bit_rate"], 64000);
        assert_eq!(p["voice_settings"]["speed"], 1.2);
        assert_eq!(p["enable_inline_tag"], false);
        assert_eq!(p["enable_subtitle"], false);
    }

    #[test]
    fn test_parse_doubao_jsonl_audio_concatenates_chunks() {
        let c1 = base64::engine::general_purpose::STANDARD.encode(b"ID3-part1-");
        let c2 = base64::engine::general_purpose::STANDARD.encode(b"part2");
        let body = format!(
            "{{\"event\":\"ready\",\"session_id\":\"s1\"}}\n\
             {{\"event\":\"audio\",\"audio\":\"{c1}\"}}\n\
             {{\"event\":\"audio\",\"audio\":\"{c2}\"}}\n\
             {{\"event\":\"final\",\"is_final\":true,\"reason\":\"TTS_STREAM_FINAL_REASON_CLOSED\"}}\n"
        );
        let bytes = parse_doubao_jsonl_audio(&body).expect("应成功拼接音频");
        assert_eq!(bytes, b"ID3-part1-part2");
    }

    #[test]
    fn test_parse_doubao_jsonl_audio_reports_error_event() {
        let body = r#"{"event":"error","error":{"type":"validation_error","code":"invalid_voice","message":"voice not authorized"}}"#;
        let err = parse_doubao_jsonl_audio(body).unwrap_err();
        assert!(err.contains("invalid_voice"));
        assert!(err.contains("voice not authorized"));
    }

    #[test]
    fn test_parse_doubao_jsonl_audio_rejects_empty() {
        let body = "{\"event\":\"ready\",\"session_id\":\"s1\"}\n{\"event\":\"final\",\"is_final\":true}\n";
        let err = parse_doubao_jsonl_audio(body).unwrap_err();
        assert!(err.contains("未返回音频数据"));
    }
}
