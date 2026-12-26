//! 抓取与行情缓存模块入口
//!
//! 职责：
//! - 封装共享 `HttpClient`（支持默认系统代理与显式代理热重建、20 秒超时、Chrome UA）
//! - 导出归一化抓取条目 `RawItem` 及公共结果类型 `CrawlResult`
//! - 提供与 Python 版 `monitor.py` 严格等价的 HTML 转纯文本、图片提取、链接解析、截断判定等纯函数

pub mod avatars;
pub mod guba;
pub mod images;
pub mod market;
pub mod ths;

use regex::Regex;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

pub use crate::error::{AppError, AppResult};
pub use crate::models::RawItem;

/// 默认浏览器 User-Agent（与 `docs/desktop-design.md` §7.1 一致）
pub const DEFAULT_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

/// 默认 HTTP 请求超时（秒）
pub const DEFAULT_TIMEOUT_SECS: u64 = 20;

#[derive(Debug, Clone)]
struct ClientState {
    client: reqwest::Client,
    proxy: Option<String>,
}

/// 共享异步 HTTP 客户端
///
/// - 默认启用系统代理与环境变量代理（依赖 `reqwest` 的 `system-proxy` 特性）
/// - 若显式指定 `proxy` URL，则切换为仅走该代理；支持运行期通过 `rebuild_with_proxy` 热更新
/// - 内部通过 `Arc<RwLock<...>>` 共享，克隆成本极低，所有克隆体共享代理热更新
#[derive(Debug, Clone)]
pub struct HttpClient {
    inner: Arc<RwLock<ClientState>>,
}

impl HttpClient {
    /// 创建共享客户端；`proxy` 为 `None` 或空白字符串时沿用系统代理
    pub fn new(proxy: Option<&str>) -> AppResult<Self> {
        let normalized = normalize_proxy(proxy);
        let client = build_reqwest_client(normalized.as_deref())?;
        Ok(Self {
            inner: Arc::new(RwLock::new(ClientState {
                client,
                proxy: normalized,
            })),
        })
    }

    /// 创建使用默认系统代理的客户端
    pub fn default_client() -> AppResult<Self> {
        Self::new(None)
    }

    /// 获取当前内部 `reqwest::Client` 句柄（内部已用 `Arc` 包装，克隆开销极小）
    pub fn client(&self) -> reqwest::Client {
        self.inner
            .read()
            .expect("HttpClient 读写锁中毒")
            .client
            .clone()
    }

    /// 查询当前生效的显式代理配置
    pub fn proxy(&self) -> Option<String> {
        self.inner
            .read()
            .expect("HttpClient 读写锁中毒")
            .proxy
            .clone()
    }

    /// 按新的代理配置重建底层 `reqwest::Client`；若配置未变化则跳过重建
    pub fn rebuild_with_proxy(&self, proxy: Option<&str>) -> AppResult<bool> {
        let normalized = normalize_proxy(proxy);
        {
            let guard = self.inner.read().expect("HttpClient 读写锁中毒");
            if guard.proxy == normalized {
                return Ok(false);
            }
        }
        let client = build_reqwest_client(normalized.as_deref())?;
        let mut guard = self.inner.write().expect("HttpClient 读写锁中毒");
        guard.client = client;
        guard.proxy = normalized;
        Ok(true)
    }

    /// 便捷构造 GET 请求
    pub fn get(&self, url: &str) -> reqwest::RequestBuilder {
        self.client().get(url)
    }

    /// 便捷构造 POST 请求
    pub fn post(&self, url: &str) -> reqwest::RequestBuilder {
        self.client().post(url)
    }
}

fn normalize_proxy(proxy: Option<&str>) -> Option<String> {
    proxy
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn build_reqwest_client(proxy: Option<&str>) -> AppResult<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .user_agent(DEFAULT_UA)
        .timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
        .connect_timeout(Duration::from_secs(10));

    if let Some(proxy_url) = proxy {
        let p = reqwest::Proxy::all(proxy_url)
            .map_err(|e| AppError::InvalidInput(format!("代理地址无效（{proxy_url}）：{e}")))?;
        // 显式指定代理时关闭自动系统代理，避免被环境代理覆盖
        builder = builder.no_proxy().proxy(p);
    }

    builder.build().map_err(AppError::Http)
}

/// 将富文本 HTML 转为干净纯文本（与 Python `monitor.html_to_text` 严格等价）
///
/// 处理步骤：
/// 1. `<br>` / `<br/>` 与常见块级闭合标签 `</p></div></li></h1..6>` 替换为 `\n`
/// 2. 剥除其余 `<...>` HTML 标签
/// 3. 解码 HTML 实体并将不换行空格 `\u{00a0}` 替换为普通空格
/// 4. 清除行尾空白 `[ \t]+\n` -> `\n`
/// 5. 连续 3 个及以上换行折叠为 `\n\n`
/// 6. 去除首尾空白
pub fn html_to_text(s: &str) -> String {
    static RE_BR: OnceLock<Regex> = OnceLock::new();
    static RE_BLOCK_CLOSE: OnceLock<Regex> = OnceLock::new();
    static RE_TAG: OnceLock<Regex> = OnceLock::new();
    static RE_TRAIL_WS: OnceLock<Regex> = OnceLock::new();
    static RE_MULTI_NL: OnceLock<Regex> = OnceLock::new();

    if s.is_empty() {
        return String::new();
    }

    let re_br = RE_BR.get_or_init(|| Regex::new(r"(?i)<br\s*/?>").expect("合法正则"));
    let re_block = RE_BLOCK_CLOSE
        .get_or_init(|| Regex::new(r"(?i)</(?:p|div|li|h[1-6])>").expect("合法正则"));
    let re_tag = RE_TAG.get_or_init(|| Regex::new(r"<[^>]+>").expect("合法正则"));
    let re_trail = RE_TRAIL_WS.get_or_init(|| Regex::new(r"[ \t]+\n").expect("合法正则"));
    let re_nl = RE_MULTI_NL.get_or_init(|| Regex::new(r"\n{3,}").expect("合法正则"));

    let step1 = re_br.replace_all(s, "\n");
    let step2 = re_block.replace_all(&step1, "\n");
    let step3 = re_tag.replace_all(&step2, "");
    let unescaped = html_escape::decode_html_entities(&step3).replace('\u{00a0}', " ");
    let step4 = re_trail.replace_all(&unescaped, "\n");
    let step5 = re_nl.replace_all(&step4, "\n\n");
    step5.trim().to_string()
}

/// 从富文本 HTML 中提取 `<img src>` / `<img data-src>` 图片地址（与 Python `monitor.html_images` 等价）
pub fn html_images(s: &str) -> Vec<String> {
    static RE_IMG_SRC: OnceLock<Regex> = OnceLock::new();
    if s.is_empty() {
        return Vec::new();
    }
    let re = RE_IMG_SRC.get_or_init(|| {
        Regex::new(r#"(?i)<img[^>]+(?:data-)?src=["']([^"']+)["']"#).expect("合法正则")
    });
    re.captures_iter(s)
        .filter_map(|cap| cap.get(1))
        .map(|m| {
            html_escape::decode_html_entities(m.as_str())
                .trim()
                .to_string()
        })
        .collect()
}

/// 从东财股吧帖子链接反解 `(股吧代码, post_id)`
///
/// 示例：`https://guba.eastmoney.com/news,600519,123456789.html` -> `Some(("600519", "123456789"))`
pub fn parse_news_link(link: &str) -> Option<(String, String)> {
    static RE_NEWS_LINK: OnceLock<Regex> = OnceLock::new();
    let re = RE_NEWS_LINK
        .get_or_init(|| Regex::new(r"eastmoney\.com/news,([^,]+),(\d+)\.html").expect("合法正则"));
    let cap = re.captures(link)?;
    Some((cap.get(1)?.as_str().to_string(), cap.get(2)?.as_str().to_string()))
}

/// 判断股吧列表接口返回的正文是否被截断为摘要
///
/// 严格按 Unicode 字符数判断：`trim_end().chars().count() >= 195` 且以 `"..."` 或 `"…"` 结尾
pub fn is_truncated(content: &str) -> bool {
    let trimmed = content.trim_end();
    trimmed.chars().count() >= 195 && (trimmed.ends_with("...") || trimmed.ends_with('…'))
}

/// 构造股吧帖子链接（与 Python `monitor.make_link` 一致）
pub fn make_guba_link(code: &str, post_id: &str) -> String {
    if !code.is_empty() && !post_id.is_empty() {
        format!("https://guba.eastmoney.com/news,{code},{post_id}.html")
    } else if !post_id.is_empty() {
        format!("https://mguba.eastmoney.com/mguba/article/0/{post_id}")
    } else {
        "https://guba.eastmoney.com/".to_string()
    }
}

/// 生成闭区间 `[min_ms, max_ms]` 内的随机时长（不跨 `.await` 持有 `ThreadRng`）
pub(crate) fn random_delay_ms(min_ms: u64, max_ms: u64) -> Duration {
    use rand::Rng;
    let ms = if min_ms >= max_ms {
        min_ms
    } else {
        rand::thread_rng().gen_range(min_ms..=max_ms)
    };
    Duration::from_millis(ms)
}

/// 按字符安全截断字符串，避免多字节 UTF-8 切片 panic
pub(crate) fn take_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_html_to_text_matches_python() {
        // 与 Python monitor.html_to_text 实测输出逐字比对
        assert_eq!(
            html_to_text("<p>第一段<br/>换行 &amp; &nbsp;空格</p><p>第二段</p><div>第三段</div>"),
            "第一段\n换行 &  空格\n第二段\n第三段"
        );
        assert_eq!(
            html_to_text("<h1>标题</h1>\n\n\n\n<p>正文   \t\n下回</p>"),
            "标题\n\n正文\n下回"
        );
        assert_eq!(
            html_to_text(r#"<span data-hx-tag="stock">$九阳股份(002242)$</span> 利好&#33;"#),
            "$九阳股份(002242)$ 利好!"
        );
        assert_eq!(html_to_text(""), "");
        assert_eq!(html_to_text("   <BR>  <p>  </p>  "), "");
    }

    #[test]
    fn test_html_images_matches_python() {
        let html = r#"<p><img src="https://gbres.dfcfw.com/a.jpg?a=1&amp;b=2"><img class="x" data-src='https://i.thsi.cn/b.png'/></p>"#;
        assert_eq!(
            html_images(html),
            vec![
                "https://gbres.dfcfw.com/a.jpg?a=1&b=2".to_string(),
                "https://i.thsi.cn/b.png".to_string(),
            ]
        );
        assert!(html_images("纯文本无图片").is_empty());
    }

    #[test]
    fn test_parse_news_link() {
        assert_eq!(
            parse_news_link("https://guba.eastmoney.com/news,600519,1456789012.html"),
            Some(("600519".to_string(), "1456789012".to_string()))
        );
        assert_eq!(
            parse_news_link("https://guba.eastmoney.com/news,zssh000001,998877.html?foo=1"),
            Some(("zssh000001".to_string(), "998877".to_string()))
        );
        assert_eq!(
            parse_news_link("https://mguba.eastmoney.com/mguba/article/0/1456789012"),
            None
        );
        assert_eq!(parse_news_link(""), None);
    }

    #[test]
    fn test_is_truncated_by_unicode_chars() {
        // 192 个汉字 + "..." = 195 个字符 -> 截断
        let s195 = format!("{}...", "股".repeat(192));
        assert!(is_truncated(&s195));

        // 191 个汉字 + "..." = 194 个字符 -> 未达阈值
        let s194 = format!("{}...", "股".repeat(191));
        assert!(!is_truncated(&s194));

        // 194 个汉字 + "…" = 195 个字符（带尾部空白）-> 截断
        let s195_ellipsis = format!("{}…  \n", "涨".repeat(194));
        assert!(is_truncated(&s195_ellipsis));

        // 195 个汉字但未以省略号结尾 -> 不算截断
        let s195_no_dots = "稳".repeat(195);
        assert!(!is_truncated(&s195_no_dots));

        // 65 个汉字（195 字节但仅 65 字符）+ "..." -> 绝不可按字节误判为截断
        let s68_cn = format!("{}...", "牛".repeat(65));
        assert!(!is_truncated(&s68_cn));
    }

    #[test]
    fn test_http_client_proxy_rebuild() {
        let client = HttpClient::new(None).expect("默认客户端应初始化成功");
        assert_eq!(client.proxy(), None);
        assert!(!client.rebuild_with_proxy(Some("   ")).unwrap());
        assert!(client
            .rebuild_with_proxy(Some("http://127.0.0.1:7890"))
            .unwrap());
        assert_eq!(client.proxy().as_deref(), Some("http://127.0.0.1:7890"));
        assert!(!client
            .rebuild_with_proxy(Some("http://127.0.0.1:7890"))
            .unwrap());
        assert!(client.rebuild_with_proxy(None).unwrap());
        assert_eq!(client.proxy(), None);
    }
}
