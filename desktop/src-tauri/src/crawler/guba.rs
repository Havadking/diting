//! 东方财富股吧抓取模块
//!
//! 覆盖能力：
//! - 发帖/转发列表（`userdynamiclistv2?type=1`）
//! - 评论/回复列表（`myreply`，含被回复评论文本与配图分离）
//! - 离线补漏翻页汇总（`collect_guba_items`：全部启用流均失败时返回 `Err`，绝不静默返回空列表）
//! - 帖子正文与作者追加（`ArticleContent`：含反爬验证检测 `fd_guba_validate`/`em_capt.js`/`rc != 1`）
//! - 截断长帖全文补全（`complete_truncated`）与用户探测（`probe_guba_user`）

use crate::crawler::images::{extract_pic_urls, pick_images};
use crate::crawler::{
    html_images, html_to_text, is_truncated, make_guba_link, random_delay_ms, take_chars, AppError,
    AppResult, HttpClient, RawItem,
};
use crate::models::ProbeUserResp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

const POST_API_BASE: &str = "https://i.eastmoney.com/api/guba/userdynamiclistv2";
const REPLY_API_BASE: &str = "https://i.eastmoney.com/api/guba/myreply";
const ARTICLE_API_BASE: &str = "https://gbapi.eastmoney.com/content/api/Post/ArticleContent";

/// 兼容东财接口返回结构：`result.list` 或 `result` 本身为数组
pub fn extract_result_list(data: &Value) -> Vec<&Value> {
    let Some(res) = data.get("result") else {
        return Vec::new();
    };
    if let Some(list) = res.get("list").and_then(|v| v.as_array()) {
        return list.iter().collect();
    }
    if let Some(arr) = res.as_array() {
        return arr.iter().collect();
    }
    Vec::new()
}

pub(crate) fn json_str(v: Option<&Value>) -> &str {
    v.and_then(|x| x.as_str()).unwrap_or("")
}

pub(crate) fn json_id_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn is_nonzero_id(v: Option<&Value>) -> bool {
    let s = json_id_str(v);
    !s.is_empty() && s != "0"
}

fn json_nonzero_id_str(v: Option<&Value>) -> String {
    let s = json_id_str(v);
    if s.is_empty() || s == "0" {
        String::new()
    } else {
        s
    }
}

/// 解析股吧发帖/转发 JSON 响应为统一 `RawItem` 列表
pub fn parse_posts_json(data: &Value) -> Vec<RawItem> {
    let mut items = Vec::new();
    for p in extract_result_list(data) {
        let pid = json_id_str(p.get("post_id"));
        if pid.is_empty() {
            continue;
        }
        let guba = p.get("post_guba");
        let code = json_id_str(guba.and_then(|g| g.get("stockbar_code")));
        let is_repost = is_nonzero_id(p.get("source_post_id"));

        let src_title = json_str(p.get("source_post_title")).trim();
        let src_content = json_str(p.get("source_post_content")).trim();
        let ctx_text = if !src_title.is_empty() {
            src_title
        } else {
            src_content
        };

        let mut all_pics = extract_pic_urls(p.get("post_pic_url"));
        all_pics.extend(extract_pic_urls(p.get("post_pic_url2")));
        all_pics.extend(extract_pic_urls(p.get("source_post_pic_url")));

        items.push(RawItem {
            key: format!("P{pid}"),
            kind: if is_repost { "转发" } else { "发帖" }.to_string(),
            icon: if is_repost { "🔁" } else { "📝" }.to_string(),
            time: json_str(p.get("post_publish_time")).to_string(),
            title: json_str(p.get("post_title")).trim().to_string(),
            content: json_str(p.get("post_content")).trim().to_string(),
            bar: json_str(guba.and_then(|g| g.get("stockbar_name"))).to_string(),
            ctx_user: json_str(p.get("source_post_user_nickname")).to_string(),
            ctx_text: ctx_text.to_string(),
            link: make_guba_link(&code, &pid),
            quote_user: String::new(),
            quote_text: String::new(),
            images: pick_images(all_pics),
            quote_images: Vec::new(),
            ths_content_id: None,
        });
    }
    items
}

/// 解析股吧评论/回复 JSON 响应为统一 `RawItem` 列表
pub fn parse_replies_json(data: &Value) -> Vec<RawItem> {
    let mut items = Vec::new();
    for r in extract_result_list(data) {
        let rid = json_id_str(r.get("reply_id"));
        if rid.is_empty() {
            continue;
        }
        let guba = r.get("reply_guba");
        let code = json_id_str(guba.and_then(|g| g.get("stockbar_code")));
        let src_post = json_id_str(r.get("source_post_id"));
        let has_src_reply = is_nonzero_id(r.get("source_reply_id"));

        let src_reply_nick = json_str(r.get("source_reply_user_nickname"));
        let src_post_nick = json_str(r.get("source_post_user_nickname"));
        let to_user = if !src_reply_nick.is_empty() {
            src_reply_nick
        } else {
            src_post_nick
        };

        let quote_text = if has_src_reply {
            json_str(r.get("source_reply_text")).trim().to_string()
        } else {
            String::new()
        };
        let quote_images = if has_src_reply {
            pick_images(extract_pic_urls(r.get("source_reply_picture")))
        } else {
            Vec::new()
        };
        let quote_user = if !quote_text.is_empty() || !quote_images.is_empty() {
            src_reply_nick.trim().to_string()
        } else {
            String::new()
        };

        items.push(RawItem {
            key: format!("R{rid}"),
            kind: "评论".to_string(),
            icon: "💬".to_string(),
            time: json_str(r.get("reply_publish_time")).to_string(),
            title: String::new(),
            content: json_str(r.get("reply_text")).trim().to_string(),
            bar: json_str(guba.and_then(|g| g.get("stockbar_name"))).to_string(),
            ctx_user: to_user.to_string(),
            ctx_text: json_str(r.get("source_post_title")).trim().to_string(),
            link: make_guba_link(&code, &src_post),
            quote_user,
            quote_text,
            images: pick_images(extract_pic_urls(r.get("reply_picture"))),
            quote_images,
            ths_content_id: None,
        });
    }
    items
}

/// 「我的评论」单条原始记录（对应东财 `myreply` 接口拆解后的原始字段）
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawMyReply {
    pub key: String,
    pub time: String,
    pub content: String,
    pub bar: String,
    pub code: String,
    pub post_id: String,
    pub post_title: String,
    pub post_user: String,
    #[serde(default)]
    pub post_user_id: String,
    pub to_user: String,
    #[serde(default)]
    pub to_user_id: String,
    pub to_text: String,
    pub link: String,
}

/// 解析「我的评论」分页 JSON（与 Python `monitor.parse_my_replies` 1:1 等价）
///
/// 返回 `(本页评论记录, 解析到的账号昵称)`；记录为空表示已翻到最后一页。
pub fn parse_my_replies_json(data: &Value) -> (Vec<RawMyReply>, String) {
    let mut records = Vec::new();
    let mut nick = String::new();

    for r in extract_result_list(data) {
        let rid = json_id_str(r.get("reply_id"));
        if rid.is_empty() {
            continue;
        }
        if nick.is_empty() {
            let reply_user = r.get("reply_user");
            let n1 = json_str(r.get("reply_user_nickname")).trim();
            let n2 = json_str(r.get("reply_user_name")).trim();
            let n3 = json_str(reply_user.and_then(|u| u.get("user_nickname"))).trim();
            let n4 = json_str(reply_user.and_then(|u| u.get("user_name"))).trim();
            for candidate in [n1, n2, n3, n4] {
                if !candidate.is_empty() {
                    nick = candidate.to_string();
                    break;
                }
            }
        }
        let guba = r.get("reply_guba");
        let code = json_id_str(guba.and_then(|g| g.get("stockbar_code")));
        let src_post = json_id_str(r.get("source_post_id"));
        let is_sub = is_nonzero_id(r.get("source_reply_id"));

        records.push(RawMyReply {
            key: format!("R{rid}"),
            time: json_str(r.get("reply_publish_time")).to_string(),
            content: json_str(r.get("reply_text")).trim().to_string(),
            bar: json_str(guba.and_then(|g| g.get("stockbar_name"))).to_string(),
            code: code.clone(),
            post_id: src_post.clone(),
            post_title: json_str(r.get("source_post_title")).trim().to_string(),
            post_user: json_str(r.get("source_post_user_nickname"))
                .trim()
                .to_string(),
            post_user_id: json_nonzero_id_str(r.get("source_post_user_id")),
            to_user: if is_sub {
                json_str(r.get("source_reply_user_nickname"))
                    .trim()
                    .to_string()
            } else {
                String::new()
            },
            to_user_id: if is_sub {
                json_nonzero_id_str(r.get("source_reply_user_id"))
            } else {
                String::new()
            },
            to_text: if is_sub {
                json_str(r.get("source_reply_text")).trim().to_string()
            } else {
                String::new()
            },
            link: make_guba_link(&code, &src_post),
        });
    }

    (records, nick)
}

/// 拉取指定用户「我的评论」第 `page` 页（供 `engine::my_sync` 两阶段翻页使用）
pub async fn fetch_my_replies_page(
    client: &HttpClient,
    uid: &str,
    page: u32,
) -> AppResult<(Vec<RawMyReply>, String)> {
    let url = format!("{REPLY_API_BASE}?uid={uid}&pageindex={page}");
    let data = fetch_guba_json(client, &url, uid).await?;
    Ok(parse_my_replies_json(&data))
}

/// 校验并解析 `ArticleContent` 响应体（含东财反爬验证特征检测）
pub fn parse_article_response(body: &str) -> AppResult<Value> {
    if body.contains("fd_guba_validate") || body.contains("em_capt.js") {
        return Err(AppError::AntiBot("触发东财反爬验证，本次跳过".to_string()));
    }
    let data: Value = serde_json::from_str(body)
        .map_err(|_| AppError::Crawler(format!("接口返回的不是 JSON：{}", take_chars(body, 60))))?;

    let rc = data.get("rc").and_then(|v| v.as_i64());
    let post = data.get("post");
    if rc != Some(1) || !post.is_some_and(|v| v.is_object()) {
        let me = json_str(data.get("me"));
        return Err(AppError::Crawler(format!(
            "接口返回异常：{}",
            take_chars(me, 60)
        )));
    }

    Ok(post.cloned().expect("已检查 post 为对象"))
}

/// 从 `ArticleContent` 的 `post` 对象中解析作者追加列表（`post_add_list`）
pub fn parse_post_appends(post: &Value, code: &str, post_id: &str) -> Vec<RawItem> {
    let link = make_guba_link(code, post_id);
    let mut items = Vec::new();
    let Some(add_list) = post.get("post_add_list").and_then(|v| v.as_array()) else {
        return items;
    };

    for a in add_list {
        let add_id = json_id_str(a.get("add_id"));
        if add_id.is_empty() {
            continue;
        }
        let add_text = json_str(a.get("add_text"));
        items.push(RawItem {
            key: format!("A{add_id}"),
            kind: "追加".to_string(),
            icon: "📌".to_string(),
            time: take_chars(json_str(a.get("add_time")), 19),
            title: String::new(),
            content: html_to_text(add_text),
            bar: String::new(),
            ctx_user: String::new(),
            ctx_text: String::new(),
            link: link.clone(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: pick_images(html_images(add_text)),
            quote_images: Vec::new(),
            ths_content_id: None,
        });
    }
    items
}

async fn fetch_guba_json(client: &HttpClient, url: &str, uid: &str) -> AppResult<Value> {
    let resp = client
        .get(url)
        .header("Referer", format!("https://i.eastmoney.com/{uid}"))
        .header("Accept", "application/json, text/plain, */*")
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Crawler(format!(
            "股吧接口返回状态码 {}",
            resp.status().as_u16()
        )));
    }

    let body = resp.text().await?;
    Ok(serde_json::from_str(&body)?)
}

/// 拉取指定用户第 `page` 页发帖/转发（必须使用 `userdynamiclistv2` + `type=1`）
pub async fn fetch_posts(client: &HttpClient, uid: &str, page: u32) -> AppResult<Vec<RawItem>> {
    let url = format!("{POST_API_BASE}?uid={uid}&pagenum={page}&pagesize=20&type=1");
    let data = fetch_guba_json(client, &url, uid).await?;
    Ok(parse_posts_json(&data))
}

/// 拉取指定用户第 `page` 页评论/回复（`myreply`）
pub async fn fetch_replies(client: &HttpClient, uid: &str, page: u32) -> AppResult<Vec<RawItem>> {
    let url = format!("{REPLY_API_BASE}?uid={uid}&pageindex={page}");
    let data = fetch_guba_json(client, &url, uid).await?;
    Ok(parse_replies_json(&data))
}

async fn collect_pages<F, Fut>(
    mut fetcher: F,
    seen: &HashSet<String>,
    max_pages: u32,
) -> AppResult<Vec<RawItem>>
where
    F: FnMut(u32) -> Fut,
    Fut: std::future::Future<Output = AppResult<Vec<RawItem>>>,
{
    let pages = max_pages.max(1);
    let mut items = Vec::new();
    for page in 1..=pages {
        if page > 1 {
            tokio::time::sleep(random_delay_ms(1000, 2000)).await;
        }
        let batch = match fetcher(page).await {
            Ok(v) => v,
            Err(e) => {
                // 第 1 页失败直接向上报错；翻后续补漏页失败时保留已拿到的条目
                if page == 1 {
                    return Err(e);
                }
                tracing::warn!(page, err = %e, "离线补漏翻页失败，提前结束当前流");
                break;
            }
        };
        let is_empty = batch.is_empty();
        let hit_seen = !seen.is_empty() && batch.iter().any(|it| seen.contains(&it.key));
        items.extend(batch);
        // 仅当 seen 非空且整页全未见过时继续翻页；空页或命中已见 key 立即停止
        if is_empty || seen.is_empty() || hit_seen {
            break;
        }
    }
    Ok(items)
}

/// 综合拉取指定用户的发帖与评论（支持离线补漏多页抓取）
///
/// 若 `monitor_posts` 与 `monitor_replies` 中所有启用的流均失败，必须返回 `Err`，避免静默吞错
pub async fn collect_guba_items(
    client: &HttpClient,
    uid: &str,
    monitor_posts: bool,
    monitor_replies: bool,
    seen: &HashSet<String>,
    max_pages: u32,
) -> AppResult<Vec<RawItem>> {
    let mut items = Vec::new();
    let mut attempted = 0usize;
    let mut succeeded = 0usize;
    let mut last_err: Option<AppError> = None;

    if monitor_posts {
        attempted += 1;
        match collect_pages(|page| fetch_posts(client, uid, page), seen, max_pages).await {
            Ok(batch) => {
                succeeded += 1;
                items.extend(batch);
            }
            Err(e) => {
                tracing::warn!(uid = %uid, err = %e, "抓取股吧发帖失败");
                last_err = Some(AppError::Crawler(format!("抓发帖失败：{e}")));
            }
        }
        if monitor_replies {
            tokio::time::sleep(random_delay_ms(1000, 2000)).await;
        }
    }

    if monitor_replies {
        attempted += 1;
        match collect_pages(|page| fetch_replies(client, uid, page), seen, max_pages).await {
            Ok(batch) => {
                succeeded += 1;
                items.extend(batch);
            }
            Err(e) => {
                tracing::warn!(uid = %uid, err = %e, "抓取股吧评论失败");
                last_err = Some(AppError::Crawler(format!("抓评论失败：{e}")));
            }
        }
    }

    if attempted > 0 && succeeded == 0 {
        return Err(
            last_err.unwrap_or_else(|| AppError::Crawler("股吧抓取全部失败".to_string())),
        );
    }
    Ok(items)
}

/// 拉取单篇帖子详情（`ArticleContent`），遇反爬验证或异常返回 `Err`
pub async fn fetch_article(client: &HttpClient, post_id: &str) -> AppResult<Value> {
    let url = format!(
        "{ARTICLE_API_BASE}?postid={post_id}&plat=web&version=200&product=guba&deviceid=web"
    );
    let resp = client
        .get(&url)
        .header("Referer", "https://guba.eastmoney.com/")
        .header("Accept", "application/json, text/plain, */*")
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Crawler(format!(
            "帖子详情返回状态码 {}",
            resp.status().as_u16()
        )));
    }

    let body = resp.text().await?;
    parse_article_response(&body)
}

/// 便捷方法：拉取单篇帖子并返回作者追加列表
pub async fn fetch_post_appends(
    client: &HttpClient,
    code: &str,
    post_id: &str,
) -> AppResult<Vec<RawItem>> {
    let post = fetch_article(client, post_id).await?;
    Ok(parse_post_appends(&post, code, post_id))
}

/// 为列表接口截断的股吧长帖补全正文（就地修改 `item.content`）
///
/// - 仅处理 `发帖`/`转发`、未在 `seen` 中且 `is_truncated(&content)` 为真的条目
/// - 当 `max_count = Some(n)`（如 `first_ever` 基线传 `Some(10)`）时，仅对按时间最新的 `n` 条候选做补全
/// - 每次请求间随机等待 1–2 秒；单条失败保留原摘要不阻断，并将 `(key, err)` 收集返回
pub async fn complete_truncated(
    client: &HttpClient,
    items: &mut [RawItem],
    seen: &HashSet<String>,
    max_count: Option<usize>,
) -> Vec<(String, String)> {
    let candidate_indices: Vec<usize> = match max_count {
        Some(limit) if items.len() > limit => {
            let mut order: Vec<usize> = (0..items.len()).collect();
            order.sort_by(|&a, &b| {
                items[a]
                    .time
                    .cmp(&items[b].time)
                    .then_with(|| items[a].key.cmp(&items[b].key))
            });
            order[order.len() - limit..].to_vec()
        }
        _ => (0..items.len()).collect(),
    };

    let mut errors = Vec::new();
    let mut fetched_any = false;

    for idx in candidate_indices {
        let should_fetch = {
            let it = &items[idx];
            matches!(it.kind.as_str(), "发帖" | "转发")
                && !seen.contains(&it.key)
                && is_truncated(&it.content)
        };
        if !should_fetch {
            continue;
        }

        if fetched_any {
            tokio::time::sleep(random_delay_ms(1000, 2000)).await;
        }
        fetched_any = true;

        let post_id = items[idx]
            .key
            .strip_prefix('P')
            .unwrap_or(&items[idx].key)
            .to_string();

        match fetch_article(client, &post_id).await {
            Ok(post) => {
                let full = html_to_text(json_str(post.get("post_content")));
                if !full.is_empty() {
                    items[idx].content = full;
                }
            }
            Err(e) => {
                tracing::warn!(key = %items[idx].key, err = %e, "补全股吧长帖全文失败，保留摘要");
                errors.push((items[idx].key.clone(), e.to_string()));
            }
        }
    }

    errors
}

/// 探测东财股吧纯数字 UID 并解析昵称
pub async fn probe_guba_user(client: &HttpClient, uid: &str) -> AppResult<ProbeUserResp> {
    let uid = uid.trim();
    if uid.is_empty() || !uid.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::InvalidInput("UID 必须是纯数字".to_string()));
    }

    let post_url = format!("{POST_API_BASE}?uid={uid}&pagenum=1&pagesize=20&type=1");
    let data = fetch_guba_json(client, &post_url, uid).await?;
    let mut name = String::new();

    if let Some(p0) = extract_result_list(&data).first() {
        let nick = json_str(p0.get("user_nickname"));
        let uname = json_str(p0.get("user_name"));
        if !nick.is_empty() {
            name = nick.to_string();
        } else if !uname.is_empty() {
            name = uname.to_string();
        }
    }

    if name.is_empty() {
        let reply_url = format!("{REPLY_API_BASE}?uid={uid}&pageindex=1");
        if let Ok(rdata) = fetch_guba_json(client, &reply_url, uid).await {
            if let Some(r0) = extract_result_list(&rdata).first() {
                let nick = json_str(r0.get("reply_user_nickname"));
                let uname = json_str(r0.get("reply_user_name"));
                if !nick.is_empty() {
                    name = nick.to_string();
                } else if !uname.is_empty() {
                    name = uname.to_string();
                }
            }
        }
    }

    if name.is_empty() {
        let suffix: String = uid
            .chars()
            .rev()
            .take(4)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        name = format!("股友{suffix}");
    }

    Ok(ProbeUserResp {
        uid: uid.to_string(),
        name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_posts_json_post_and_repost() {
        let data = serde_json::json!({
            "result": {
                "list": [
                    {
                        "post_id": 10001,
                        "post_publish_time": "2026-09-18 10:00:00",
                        "post_title": "看多光模块",
                        "post_content": "  业绩超预期  ",
                        "post_guba": { "stockbar_code": "300308", "stockbar_name": "中际旭创吧" },
                        "post_pic_url": ["https://gbres.dfcfw.com/size500/1.jpg"],
                        "source_post_id": 0
                    },
                    {
                        "post_id": "10002",
                        "post_publish_time": "2026-09-18 10:05:00",
                        "post_content": "转发学习",
                        "post_guba": { "stockbar_code": "", "stockbar_name": "" },
                        "source_post_id": 9999,
                        "source_post_user_nickname": "原帖大V",
                        "source_post_title": "原帖标题",
                        "source_post_pic_url": "https://gbres.dfcfw.com/2.png"
                    }
                ]
            }
        });

        let items = parse_posts_json(&data);
        assert_eq!(items.len(), 2);

        assert_eq!(items[0].key, "P10001");
        assert_eq!(items[0].kind, "发帖");
        assert_eq!(items[0].icon, "📝");
        assert_eq!(items[0].bar, "中际旭创吧");
        assert_eq!(
            items[0].link,
            "https://guba.eastmoney.com/news,300308,10001.html"
        );
        assert_eq!(items[0].images, vec!["https://gbres.dfcfw.com/size500/1.jpg"]);

        assert_eq!(items[1].key, "P10002");
        assert_eq!(items[1].kind, "转发");
        assert_eq!(items[1].icon, "🔁");
        assert_eq!(items[1].ctx_user, "原帖大V");
        assert_eq!(items[1].ctx_text, "原帖标题");
        assert_eq!(
            items[1].link,
            "https://mguba.eastmoney.com/mguba/article/0/10002"
        );
        assert_eq!(items[1].images, vec!["https://gbres.dfcfw.com/2.png"]);
    }

    #[test]
    fn test_parse_replies_json_with_quote_separation() {
        let data = serde_json::json!({
            "result": [
                {
                    "reply_id": 20001,
                    "reply_publish_time": "2026-09-18 11:00:00",
                    "reply_text": "赞同这个判断",
                    "reply_guba": { "stockbar_code": "600519", "stockbar_name": "贵州茅台吧" },
                    "source_post_id": 8888,
                    "source_post_title": "茅台估值讨论",
                    "source_post_user_nickname": "帖主A",
                    "source_reply_id": 7777,
                    "source_reply_user_nickname": "股友B",
                    "source_reply_text": "今年业绩稳健",
                    "reply_picture": "https://gbres.dfcfw.com/self.jpg",
                    "source_reply_picture": "https://gbres.dfcfw.com/quote.jpg"
                },
                {
                    "reply_id": 20002,
                    "reply_publish_time": "2026-09-18 11:05:00",
                    "reply_text": "直接评帖",
                    "reply_guba": { "stockbar_code": "600519", "stockbar_name": "贵州茅台吧" },
                    "source_post_id": 8888,
                    "source_post_title": "茅台估值讨论",
                    "source_post_user_nickname": "帖主A",
                    "source_reply_id": 0,
                    "source_reply_user_nickname": "干扰字段",
                    "source_reply_text": "不应出现"
                }
            ]
        });

        let items = parse_replies_json(&data);
        assert_eq!(items.len(), 2);

        assert_eq!(items[0].key, "R20001");
        assert_eq!(items[0].kind, "评论");
        assert_eq!(items[0].ctx_user, "股友B");
        assert_eq!(items[0].quote_user, "股友B");
        assert_eq!(items[0].quote_text, "今年业绩稳健");
        assert_eq!(items[0].images, vec!["https://gbres.dfcfw.com/self.jpg"]);
        assert_eq!(
            items[0].quote_images,
            vec!["https://gbres.dfcfw.com/quote.jpg"]
        );

        assert_eq!(items[1].key, "R20002");
        assert_eq!(items[1].quote_user, "");
        assert_eq!(items[1].quote_text, "");
        assert!(items[1].quote_images.is_empty());
    }

    #[test]
    fn test_article_anti_scrape_detection() {
        assert!(matches!(
            parse_article_response("<html><script src='em_capt.js'></script></html>"),
            Err(AppError::AntiBot(_))
        ));
        assert!(matches!(
            parse_article_response("var x = fd_guba_validate();"),
            Err(AppError::AntiBot(_))
        ));
        assert!(parse_article_response("not json at all")
            .unwrap_err()
            .to_string()
            .contains("不是 JSON"));
        assert!(parse_article_response(r#"{"rc": 0, "me": "频控"}"#)
            .unwrap_err()
            .to_string()
            .contains("频控"));
        assert!(parse_article_response(r#"{"rc": 1, "post": null}"#).is_err());

        let ok = parse_article_response(
            r#"{"rc": 1, "post": {"post_content": "<p>正文全文</p>", "post_add_list": []}}"#,
        )
        .unwrap();
        assert_eq!(html_to_text(json_str(ok.get("post_content"))), "正文全文");
    }

    #[test]
    fn test_parse_post_appends() {
        let post = serde_json::json!({
            "post_add_list": [
                {
                    "add_id": 555,
                    "add_time": "2026-09-18 14:20:30.123",
                    "add_text": "<p>补充逻辑<br/>看图</p><img src=\"https://gbres.dfcfw.com/add.png\">"
                }
            ]
        });
        let items = parse_post_appends(&post, "600519", "10001");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].key, "A555");
        assert_eq!(items[0].kind, "追加");
        assert_eq!(items[0].icon, "📌");
        assert_eq!(items[0].time, "2026-09-18 14:20:30");
        assert_eq!(items[0].content, "补充逻辑\n看图");
        assert_eq!(
            items[0].link,
            "https://guba.eastmoney.com/news,600519,10001.html"
        );
        assert_eq!(items[0].images, vec!["https://gbres.dfcfw.com/add.png"]);
    }

    #[tokio::test]
    async fn test_collect_pages_backfill_semantics() {
        let make_item = |key: &str| RawItem {
            key: key.to_string(),
            kind: "发帖".to_string(),
            time: "2026-09-18 10:00:00".to_string(),
            ..Default::default()
        };

        // 1. seen 为空（首次监控）只拉第 1 页，不翻页
        let mut called_pages = Vec::new();
        let items = collect_pages(
            |page| {
                called_pages.push(page);
                let batch = vec![make_item(&format!("P{page}"))];
                async move { Ok(batch) }
            },
            &HashSet::new(),
            3,
        )
        .await
        .unwrap();
        assert_eq!(called_pages, vec![1]);
        assert_eq!(items.len(), 1);

        // 2. seen 非空且第 2 页命中已见 key -> 翻到第 2 页即停
        let seen: HashSet<String> = ["P_OLD".to_string()].into_iter().collect();
        let mut called_pages = Vec::new();
        let items = collect_pages(
            |page| {
                called_pages.push(page);
                let batch = match page {
                    1 => vec![make_item("P_NEW_1"), make_item("P_NEW_2")],
                    2 => vec![make_item("P_NEW_3"), make_item("P_OLD")],
                    _ => vec![make_item("P_SHOULD_NOT_FETCH")],
                };
                async move { Ok(batch) }
            },
            &seen,
            3,
        )
        .await
        .unwrap();
        assert_eq!(called_pages, vec![1, 2]);
        assert_eq!(items.len(), 4);
    }

    #[test]
    fn test_parse_my_replies_json() {
        let data = serde_json::json!({
            "result": {
                "list": [
                    {
                        "reply_id": 30001,
                        "reply_user_nickname": "我自己昵称",
                        "reply_publish_time": "2026-09-18 13:15:00",
                        "reply_text": "  支持这个逻辑\n继续持有  ",
                        "reply_guba": { "stockbar_code": "300308", "stockbar_name": "中际旭创吧" },
                        "source_post_id": 91001,
                        "source_post_title": "1.6T 放量分析",
                        "source_post_user_id": "5500112233",
                        "source_post_user_nickname": "帖主甲",
                        "source_reply_id": 88001,
                        "source_reply_user_id": "6600445566",
                        "source_reply_user_nickname": "评论乙",
                        "source_reply_text": "订单能见度到明年吗？"
                    },
                    {
                        "reply_id": "30002",
                        "reply_publish_time": "2026-09-18 12:00:00",
                        "reply_text": "直接回复帖子",
                        "reply_guba": { "stockbar_code": "600519", "stockbar_name": "贵州茅台吧" },
                        "source_post_id": "91002",
                        "source_post_title": "批价跟踪",
                        "source_post_user_id": 7700889900u64,
                        "source_post_user_nickname": "帖主丙",
                        "source_reply_id": 0,
                        "source_reply_user_id": "999999",
                        "source_reply_user_nickname": "不应带入",
                        "source_reply_text": "不应带入原话"
                    }
                ]
            }
        });

        let (records, nick) = parse_my_replies_json(&data);
        assert_eq!(nick, "我自己昵称");
        assert_eq!(records.len(), 2);

        assert_eq!(records[0].key, "R30001");
        assert_eq!(records[0].content, "支持这个逻辑\n继续持有");
        assert_eq!(records[0].code, "300308");
        assert_eq!(records[0].post_id, "91001");
        assert_eq!(records[0].post_user, "帖主甲");
        assert_eq!(records[0].post_user_id, "5500112233");
        assert_eq!(records[0].to_user, "评论乙");
        assert_eq!(records[0].to_user_id, "6600445566");
        assert_eq!(records[0].to_text, "订单能见度到明年吗？");
        assert_eq!(
            records[0].link,
            "https://guba.eastmoney.com/news,300308,91001.html"
        );

        assert_eq!(records[1].key, "R30002");
        assert_eq!(records[1].to_user, "");
        assert_eq!(records[1].to_user_id, "");
        assert_eq!(records[1].to_text, "");
        assert_eq!(records[1].post_user, "帖主丙");
        assert_eq!(records[1].post_user_id, "7700889900");
    }
}
