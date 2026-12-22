//! Windows 原生 `System.Speech` 语音播报管理器与文本清洗。
//!
//! 保持与旧版 `core.py` 中 `format_speech_text` / `_tts_worker` 完全一致的播报语义：
//! - 使用隐藏控制台的常驻 PowerShell 子进程（`CREATE_NO_WINDOW = 0x08000000`）调用 `System.Speech`；
//! - 单批新动态超过 3 条自动合并为一条摘要播报；
//! - 清洗 `$名称(代码)$` 股票标记、URL 与方括号表情，确保后台/锁屏也能可靠播报。

use std::collections::VecDeque;
#[cfg(windows)]
use std::io::Write;
use std::process::Child;
#[cfg(windows)]
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
#[cfg(windows)]
use std::thread;

use regex::Regex;

use crate::models::MessageEntry;

/// 有界播报队列上限（与旧版 `queue.Queue(maxsize=30)` 一致）。
const MAX_TTS_QUEUE: usize = 30;
/// 超过该条数时合并播报，避免刷屏朗读过久。
pub const BATCH_MERGE_THRESHOLD: usize = 3;
/// 默认语音测试文案。
pub const DEFAULT_TEST_SPEECH: &str = "语音播报测试，当前语速正常";

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 常驻 PowerShell `System.Speech` 播报脚本（与 `core.py` 等价）。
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

#[derive(Debug, Clone)]
struct SpeechJob {
    text: String,
    rate: f64,
    volume: u8,
}

struct QueueState {
    queue: VecDeque<SpeechJob>,
    shutdown: bool,
    default_rate: f64,
    default_volume: u8,
}

/// Windows 原生 `System.Speech` 语音播报管理器。
#[derive(Clone)]
pub struct TtsManager {
    inner: Arc<TtsInner>,
}

struct TtsInner {
    state: Mutex<QueueState>,
    condvar: Condvar,
    proc: Mutex<Option<Child>>,
}

impl Drop for TtsInner {
    fn drop(&mut self) {
        if let Ok(mut st) = self.state.lock() {
            st.queue.clear();
            st.shutdown = true;
            self.condvar.notify_all();
        }
        TtsManager::terminate_proc(self);
    }
}

impl Default for TtsManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TtsManager {
    /// 创建语音播报管理器并在 Windows 平台启动常驻后台消费线程。
    pub fn new() -> Self {
        let inner = Arc::new(TtsInner {
            state: Mutex::new(QueueState {
                queue: VecDeque::with_capacity(MAX_TTS_QUEUE),
                shutdown: false,
                default_rate: 1.0,
                default_volume: 80,
            }),
            condvar: Condvar::new(),
            proc: Mutex::new(None),
        });

        #[cfg(windows)]
        {
            let worker_inner = Arc::clone(&inner);
            let _ = thread::Builder::new()
                .name("diting-tts".to_string())
                .spawn(move || Self::worker_loop(worker_inner));
        }

        Self { inner }
    }

    /// 更新默认语速（`0.8..=1.6`）与音量（`0..=100`）。
    pub fn set_defaults(&self, rate: f64, volume: u8) {
        if let Ok(mut st) = self.inner.state.lock() {
            st.default_rate = (rate.clamp(0.8, 1.6) * 10.0).round() / 10.0;
            st.default_volume = volume.min(100);
        }
    }

    /// 将单条文案加入播报队列；`interrupt = true` 时先打断当前播报并清空待播队列。
    pub fn speak(
        &self,
        text: &str,
        rate: Option<f64>,
        volume: Option<u8>,
        interrupt: bool,
    ) -> bool {
        #[cfg(not(windows))]
        {
            let _ = (text, rate, volume, interrupt);
            return false;
        }

        #[cfg(windows)]
        {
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

            if st.queue.len() >= MAX_TTS_QUEUE {
                st.queue.pop_front();
            }
            st.queue.push_back(SpeechJob {
                text: trimmed.to_string(),
                rate: rt,
                volume: vol,
            });
            self.inner.condvar.notify_one();
            true
        }
    }

    /// 播报某位博主本轮的一批新动态（超过 3 条自动合并为一条摘要）。
    pub fn speak_entries(&self, name: &str, entries: &[MessageEntry]) {
        for sentence in format_batch_speech(name, entries) {
            self.speak(&sentence, None, None, false);
        }
    }

    /// 立即打断当前语音并播报测试文案。
    pub fn test_speak(&self, text: Option<&str>, rate: Option<f64>, volume: Option<u8>) -> bool {
        let content = text
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_TEST_SPEECH);
        self.speak(content, rate, volume, true)
    }

    /// 清空待播队列并立即终止当前朗读子进程。
    pub fn stop(&self) {
        if let Ok(mut st) = self.inner.state.lock() {
            st.queue.clear();
        }
        Self::terminate_proc(&self.inner);
    }

    /// 关闭后台语音线程并清理子进程（应用退出时调用）。
    pub fn shutdown(&self) {
        if let Ok(mut st) = self.inner.state.lock() {
            st.queue.clear();
            st.shutdown = true;
            self.inner.condvar.notify_all();
        }
        Self::terminate_proc(&self.inner);
    }

    fn terminate_proc(inner: &TtsInner) {
        let child = inner.proc.lock().ok().and_then(|mut g| g.take());
        if let Some(mut c) = child {
            let _ = c.kill();
            let _ = c.wait();
        }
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
    fn worker_loop(inner: Arc<TtsInner>) {
        loop {
            let job = {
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
                st.queue.pop_front()
            };

            let Some(job) = job else {
                continue;
            };
            if job.text.is_empty() || job.volume == 0 {
                continue;
            }

            let payload = serde_json::json!({
                "text": job.text,
                "rate": to_sapi_rate(job.rate),
                "vol": job.volume,
            });
            let line = format!("{payload}\n");

            // 与 core.py 一致：若常驻进程异常退出则自动重启重试一次
            for _ in 0..2 {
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
                Self::terminate_proc(&inner);
            }
        }

        Self::terminate_proc(&inner);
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
}
