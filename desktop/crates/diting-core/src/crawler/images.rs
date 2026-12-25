//! 图片安全白名单、本地缓存与异步预取队列
//!
//! 与 Python 版 `monitor.py` / `core.py` 保持 100% 互通：
//! - 同一套 6 大图床域名白名单，防 SSRF / 任意代理滥用
//! - 内容寻址命名：`hex(sha1(url)) + ext`，与旧 `images/` 目录完全共享缓存
//! - 下载时优先尝试去掉 `/size500/` 的原图，失败再回退缩略图；限制单张 12MB 且必须为 `image/*`
//! - 缓存总量超过 1.5GB 时按 `mtime` 从旧到新清理至 80%（每小时最多扫一次）
//! - `ImagePrefetcher` 通过 `mpsc::channel(1000)` 后台异步预取，队列满不阻塞轮询，连续失败指数退避

use crate::crawler::{random_delay_ms, take_chars, AppError, AppResult, HttpClient};
use regex::Regex;
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use url::Url;

/// 单张图片最大字节数（12 MB）
pub const IMAGE_MAX_BYTES: usize = 12 * 1024 * 1024;

/// 图片缓存目录最大容量（1.5 GB）
pub const IMAGE_CACHE_MAX_BYTES: u64 = 1536 * 1024 * 1024;

/// 单条动态最多保留的图片数量
pub const IMAGE_LIMIT_PER_ITEM: usize = 9;

/// 允许的图片扩展名（小写）
pub const IMAGE_EXTS: &[&str] = &[".jpg", ".jpeg", ".png", ".gif", ".webp", ".bmp"];

/// 供上层 UI / 协议层读取的图片字节与 MIME。
#[derive(Debug, Clone)]
pub struct ProtocolImageData {
    pub bytes: Vec<u8>,
    pub content_type: String,
}

/// 图片拉取/读取错误分类。
#[derive(Debug, Clone)]
pub enum ProtocolImageError {
    Forbidden(String),
    NotFound(String),
    Upstream(String),
}

/// 允许下载的 6 大图床白名单域名（支持精确匹配或其子域）
pub const IMAGE_HOSTS: &[&str] = &[
    "dfcfw.com",
    "eastmoney.com",
    "thsi.cn",
    "10jqka.com.cn",
    "sinaimg.cn",
    "twimg.com",
];

/// 图片缓存自动清理的最小间隔（秒）：1 小时
const TRIM_INTERVAL_SECS: u64 = 3600;

/// 预取队列容量
const PREFETCH_QUEUE_CAP: usize = 1000;

static LAST_TRIM_EPOCH: AtomicU64 = AtomicU64::new(0);

/// 校验图片 URL 是否属于白名单图床且协议为 `http` / `https`
pub fn image_url_ok(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    IMAGE_HOSTS
        .iter()
        .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")))
}

/// 将接口返回的图片字段（可能是数组、单 URL、逗号/空白分隔串、或 JSON 数组字符串）归一为 URL 列表
pub fn extract_pic_urls(value: Option<&Value>) -> Vec<String> {
    static RE_SPLIT: OnceLock<Regex> = OnceLock::new();
    let Some(val) = value else {
        return Vec::new();
    };
    match val {
        Value::Null => Vec::new(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(|v| match v {
                Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect(),
        Value::String(raw) => {
            let s = raw.trim();
            if s.is_empty() {
                return Vec::new();
            }
            if s.starts_with('[') {
                if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(s) {
                    return arr
                        .iter()
                        .filter_map(|v| match v {
                            Value::String(x) if !x.trim().is_empty() => Some(x.trim().to_string()),
                            Value::Number(n) => Some(n.to_string()),
                            _ => None,
                        })
                        .collect();
                }
            }
            let re = RE_SPLIT.get_or_init(|| Regex::new(r"[,;\s]+").expect("合法正则"));
            re.split(s)
                .filter(|x| !x.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        }
        _ => Vec::new(),
    }
}

/// 合并、过滤非白名单、按顺序去重并限制最多 9 张图
pub fn pick_images<I, S>(urls: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in urls {
        let u = raw.as_ref().trim();
        if u.is_empty() || !image_url_ok(u) || !seen.insert(u.to_string()) {
            continue;
        }
        out.push(u.to_string());
        if out.len() >= IMAGE_LIMIT_PER_ITEM {
            break;
        }
    }
    out
}

/// 计算与 Python `monitor.image_name(url)` 字节级一致的本地文件名：`hex(sha1(url)) + ext`
pub fn image_name(url: &str) -> String {
    let path = Url::parse(url)
        .map(|u| u.path().to_string())
        .unwrap_or_else(|_| {
            // 兜底与 Python urlsplit 保持一致：先剥离 ? 和 #
            url.split(['?', '#']).next().unwrap_or(url).to_string()
        });
    let ext = python_splitext_ext(&path).to_ascii_lowercase();
    let final_ext = if IMAGE_EXTS.contains(&ext.as_str()) {
        ext.as_str()
    } else {
        ".jpg"
    };

    let mut hasher = Sha1::new();
    hasher.update(url.as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("{digest}{final_ext}")
}

/// 精确模拟 Python `os.path.splitext(path)[1]` 的扩展名提取规则
fn python_splitext_ext(path: &str) -> String {
    let last_sep = path.rfind(['/', '\\']).map(|i| i + 1).unwrap_or(0);
    let filename = &path[last_sep..];
    if let Some(dot_pos) = filename.rfind('.') {
        // 前导点（如 `.png` 或 `..png`）在 Python 中不视作扩展名
        let non_dot_before = filename[..dot_pos].chars().any(|c| c != '.');
        if non_dot_before {
            return filename[dot_pos..].to_string();
        }
    }
    String::new()
}

/// 计算图片对应的本地缓存完整路径
pub fn image_cache_path(images_dir: &Path, url: &str) -> PathBuf {
    images_dir.join(image_name(url))
}

/// 若本地已缓存且 URL 在白名单内，返回其绝对路径
pub fn cached_image_path(images_dir: &Path, url: &str) -> Option<PathBuf> {
    if !image_url_ok(url) {
        return None;
    }
    let path = image_cache_path(images_dir, url);
    if path.is_file() {
        Some(path)
    } else {
        None
    }
}

/// 根据文件扩展名推断响应 `Content-Type`（供 `diting-img://` 协议复用）
pub fn guess_content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        _ => "image/jpeg",
    }
}

async fn download_image_bytes(client: &HttpClient, url: &str) -> AppResult<Vec<u8>> {
    let mut resp = client
        .get(url)
        .header("Referer", "https://guba.eastmoney.com/")
        .header(
            "Accept",
            "image/avif,image/webp,image/apng,image/*,*/*;q=0.8",
        )
        .timeout(Duration::from_secs(15))
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Crawler(format!(
            "图片服务器返回状态码 {}",
            resp.status().as_u16()
        )));
    }

    if let Some(ct) = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    {
        let ct_lower = ct.trim().to_ascii_lowercase();
        if !ct_lower.is_empty() && !ct_lower.starts_with("image/") {
            return Err(AppError::Crawler(format!(
                "返回的不是图片：{}",
                take_chars(&ct_lower, 40)
            )));
        }
    }

    if let Some(len) = resp.content_length() {
        if len > IMAGE_MAX_BYTES as u64 {
            return Err(AppError::Crawler(format!(
                "图片超过 {} MB",
                IMAGE_MAX_BYTES / 1024 / 1024
            )));
        }
    }

    let mut data = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if data.len().saturating_add(chunk.len()) > IMAGE_MAX_BYTES {
            return Err(AppError::Crawler(format!(
                "图片超过 {} MB",
                IMAGE_MAX_BYTES / 1024 / 1024
            )));
        }
        data.extend_from_slice(&chunk);
    }

    if data.is_empty() {
        return Err(AppError::Crawler("图片是空的".to_string()));
    }
    Ok(data)
}

/// 获取本地缓存图片；未命中时按「原图优先（去 `/size500/`）→ 缩略图回退」下载并原子落盘
pub async fn fetch_or_get_image(
    client: &HttpClient,
    images_dir: &Path,
    url: &str,
) -> AppResult<PathBuf> {
    if !image_url_ok(url) {
        return Err(AppError::InvalidInput(format!(
            "图片域名不在白名单里：{}",
            take_chars(url, 80)
        )));
    }

    let local = image_cache_path(images_dir, url);
    if tokio::fs::try_exists(&local).await.unwrap_or(false) && local.is_file() {
        return Ok(local);
    }

    // 东财 /size500/ 为缩略图，去掉该段即为原图；缓存文件名始终按原传入 URL 计算
    let mut candidates = Vec::with_capacity(2);
    let original = url.replace("/size500/", "/");
    if original != url {
        candidates.push(original);
    }
    candidates.push(url.to_string());

    let mut last_err = String::from("没有内容");
    for candidate in candidates {
        let data = match download_image_bytes(client, &candidate).await {
            Ok(bytes) => bytes,
            Err(e) => {
                last_err = e.to_string();
                continue;
            }
        };

        if let Err(e) = tokio::fs::create_dir_all(images_dir).await {
            last_err = format!("创建图片缓存目录失败：{e}");
            continue;
        }

        let suffix: u32 = rand::random();
        let tmp_name = format!(
            "{}.{:08x}.tmp",
            local
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("image"),
            suffix
        );
        let tmp_path = images_dir.join(tmp_name);

        if let Err(e) = tokio::fs::write(&tmp_path, &data).await {
            last_err = format!("写入临时图片失败：{e}");
            let _ = tokio::fs::remove_file(&tmp_path).await;
            continue;
        }

        if let Err(e) = tokio::fs::rename(&tmp_path, &local).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            // Windows 并发下载同一张图时目标文件可能刚被另一任务落盘，此时直接复用
            if local.is_file() {
                return Ok(local);
            }
            last_err = format!("保存图片缓存失败：{e}");
            continue;
        }

        let dir_clone = images_dir.to_path_buf();
        tokio::task::spawn_blocking(move || {
            trim_image_cache(&dir_clone, false);
        });
        return Ok(local);
    }

    Err(AppError::Crawler(format!("取图失败：{last_err}")))
}

/// 缓存容量治理：目录总量超过 1.5GB 时按 `mtime` 从最旧删至 80%（非强制模式每小时最多扫一次）
pub fn trim_image_cache(images_dir: &Path, force: bool) {
    trim_image_cache_with_limit(images_dir, IMAGE_CACHE_MAX_BYTES, force);
}

/// 带自定义上限的内部实现（便于单元测试验证淘汰顺序与 80% 目标水位）
fn trim_image_cache_with_limit(images_dir: &Path, max_bytes: u64, force: bool) {
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    if !force {
        let last = LAST_TRIM_EPOCH.load(Ordering::Relaxed);
        if now_secs.saturating_sub(last) < TRIM_INTERVAL_SECS {
            return;
        }
        if LAST_TRIM_EPOCH
            .compare_exchange(last, now_secs, Ordering::SeqCst, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
    } else {
        LAST_TRIM_EPOCH.store(now_secs, Ordering::Relaxed);
    }

    let Ok(entries) = std::fs::read_dir(images_dir) else {
        return;
    };

    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    let mut total: u64 = 0;

    for entry in entries.flatten() {
        let path = entry.path();
        let is_tmp = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(".tmp"));
        if is_tmp {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
        let size = meta.len();
        total = total.saturating_add(size);
        files.push((mtime, size, path));
    }

    if total <= max_bytes {
        return;
    }

    let target = (max_bytes as f64 * 0.8) as u64;
    files.sort_by_key(|(mtime, _, _)| *mtime);

    for (_, size, path) in files {
        if total <= target {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

/// 图片后台异步预取器
///
/// - 使用容量 1000 的有界通道，队列满时直接丢弃，绝不阻塞动态轮询
/// - 连续失败时按 `min(20.0, 0.4 * 2^streak)` 指数放慢，避免图床异常时持续堆积超时
#[derive(Debug, Clone)]
pub struct ImagePrefetcher {
    tx: mpsc::Sender<String>,
}

impl ImagePrefetcher {
    /// 启动后台预取任务
    pub fn spawn(client: HttpClient, images_dir: PathBuf, cancel: CancellationToken) -> Self {
        let (tx, mut rx) = mpsc::channel::<String>(PREFETCH_QUEUE_CAP);
        tokio::spawn(async move {
            let mut fail_streak: u32 = 0;
            loop {
                let url = tokio::select! {
                    _ = cancel.cancelled() => break,
                    maybe = rx.recv() => match maybe {
                        Some(u) => u,
                        None => break,
                    }
                };

                if !image_url_ok(&url) {
                    continue;
                }
                if cached_image_path(&images_dir, &url).is_some() {
                    continue;
                }

                match fetch_or_get_image(&client, &images_dir, &url).await {
                    Ok(_) => {
                        fail_streak = 0;
                    }
                    Err(e) => {
                        fail_streak = (fail_streak + 1).min(5);
                        tracing::debug!(
                            url = %url,
                            streak = fail_streak,
                            err = %e,
                            "图片后台预取失败，将按退避策略放慢"
                        );
                    }
                }

                let base_secs = if fail_streak > 0 {
                    (0.4_f64 * 2.0_f64.powi(fail_streak as i32)).min(20.0)
                } else {
                    0.4
                };
                let min_ms = (base_secs * 1000.0) as u64;
                let max_ms = (base_secs * 1600.0) as u64;
                let wait = random_delay_ms(min_ms, max_ms);

                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(wait) => {}
                }
            }
        });
        Self { tx }
    }

    /// 投递一批图片 URL 进入预取队列（非阻塞；队列满时静默跳过）
    pub fn enqueue<I, S>(&self, urls: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        for u in urls {
            let url = u.into();
            if url.is_empty() {
                continue;
            }
            if self.tx.try_send(url).is_err() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_image_url_ok_whitelist() {
        // 6 大白名单域名及子域名放行
        assert!(image_url_ok("https://gbres.dfcfw.com/Files/a.jpg"));
        assert!(image_url_ok("http://dfcfw.com/a.png"));
        assert!(image_url_ok("https://img.eastmoney.com/x.webp"));
        assert!(image_url_ok("https://u.thsi.cn/img/1.gif"));
        assert!(image_url_ok("https://c.10jqka.com.cn/pic/1.png"));
        assert!(image_url_ok("https://wx1.sinaimg.cn/large/a.jpg"));
        assert!(image_url_ok("https://pbs.twimg.com/media/a.jpg"));

        // 拒绝伪造后缀、非 http(s) 协议、内网地址
        assert!(!image_url_ok("https://evil-dfcfw.com/a.jpg"));
        assert!(!image_url_ok("https://dfcfw.com.evil.com/a.jpg"));
        assert!(!image_url_ok("file:///C:/Windows/win.ini"));
        assert!(!image_url_ok("javascript:alert(1)"));
        assert!(!image_url_ok("http://127.0.0.1:8080/a.jpg"));
        assert!(!image_url_ok("not-a-url"));
    }

    #[test]
    fn test_image_name_matches_python_sha1_exactly() {
        // 以下 5 组期望值均由 Python monitor.image_name() 实测生成
        let cases = [
            (
                "https://gbres.dfcfw.com/Files/picture/20260101/size500/abc.png?x=1",
                "2e411c537974d39b403b85673f822a5ed70a4142.png",
            ),
            (
                "https://gbres.dfcfw.com/Files/picture/20260101/abc.JPEG",
                "d4bf178f35b3f677a741ac5c41f44e1f3342222d.jpeg",
            ),
            (
                "https://gbres.dfcfw.com/Files/picture/20260101/noext",
                "d9bd1b65ea6e4b3a66f6091e1327f5580d4b5b1f.jpg",
            ),
            (
                "https://gbres.dfcfw.com/Files/picture/20260101/weird.svg",
                "ceb6941d1d28cf77a06734e2325a4e0fe5b61843.jpg",
            ),
            (
                "https://gbres.dfcfw.com/Files/picture/.png",
                "20a113136407ccfc3b82ec5736780953c5bb2aa1.jpg",
            ),
        ];

        for (url, expected) in cases {
            assert_eq!(image_name(url), expected, "URL 命名与 Python 不一致: {url}");
        }
    }

    #[test]
    fn test_pick_images_dedup_whitelist_and_limit() {
        let mut urls = vec![
            "https://evil.example.com/bad.jpg".to_string(),
            "  https://gbres.dfcfw.com/1.jpg  ".to_string(),
            "https://gbres.dfcfw.com/1.jpg".to_string(),
        ];
        for i in 2..=12 {
            urls.push(format!("https://gbres.dfcfw.com/{i}.jpg"));
        }
        let picked = pick_images(urls);
        assert_eq!(picked.len(), 9);
        assert_eq!(picked[0], "https://gbres.dfcfw.com/1.jpg");
        assert_eq!(picked[8], "https://gbres.dfcfw.com/9.jpg");
    }

    #[test]
    fn test_extract_pic_urls_formats() {
        let v_arr = serde_json::json!(["https://gbres.dfcfw.com/1.jpg", "", null]);
        assert_eq!(
            extract_pic_urls(Some(&v_arr)),
            vec!["https://gbres.dfcfw.com/1.jpg"]
        );

        let v_json_str = serde_json::json!(r#"["https://u.thsi.cn/a.png","https://u.thsi.cn/b.png"]"#);
        assert_eq!(
            extract_pic_urls(Some(&v_json_str)),
            vec!["https://u.thsi.cn/a.png", "https://u.thsi.cn/b.png"]
        );

        let v_csv = serde_json::json!("https://u.thsi.cn/a.png, https://u.thsi.cn/b.png;https://u.thsi.cn/c.png");
        assert_eq!(
            extract_pic_urls(Some(&v_csv)),
            vec![
                "https://u.thsi.cn/a.png",
                "https://u.thsi.cn/b.png",
                "https://u.thsi.cn/c.png",
            ]
        );
    }

    #[test]
    fn test_trim_image_cache_removes_oldest_to_80_percent() {
        let tmp = std::env::temp_dir().join(format!("diting-img-trim-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&tmp).unwrap();

        // 依次写入 5 个各 300 字节的文件（总量 1500 > 上限 1000，目标水位 800）
        for i in 0..5 {
            let p = tmp.join(format!("file_{i}.jpg"));
            std::fs::write(&p, vec![b'x'; 300]).unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        // 写入一个 .tmp 文件，不应被清理
        let tmp_file = tmp.join("downloading.tmp");
        std::fs::write(&tmp_file, vec![b'y'; 500]).unwrap();

        trim_image_cache_with_limit(&tmp, 1000, true);

        // 剩余 2 个最新文件（600 <= 800）+ 未动的 .tmp 文件
        assert!(!tmp.join("file_0.jpg").exists());
        assert!(!tmp.join("file_1.jpg").exists());
        assert!(!tmp.join("file_2.jpg").exists());
        assert!(tmp.join("file_3.jpg").exists());
        assert!(tmp.join("file_4.jpg").exists());
        assert!(tmp_file.exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_image_cache_path_and_content_type() {
        let dir = Path::new("images");
        let p = image_cache_path(
            dir,
            "https://gbres.dfcfw.com/Files/picture/20260101/size500/abc.png?x=1",
        );
        assert_eq!(
            p,
            dir.join("2e411c537974d39b403b85673f822a5ed70a4142.png")
        );
        assert_eq!(guess_content_type(&p), "image/png");
        assert_eq!(guess_content_type(Path::new("a.webp")), "image/webp");
        assert_eq!(guess_content_type(Path::new("a.unknown")), "image/jpeg");
    }
}
