//! 同花顺社区抓取模块
//!
//! 关键硬约束（见 `docs/desktop-design.md` §7.3）：
//! - 必须使用 `c.10jqka.com.cn` 域名（`t.` 域名需 `hexin-v` 签名否则 403）
//! - 列表请求 Body 必须为下划线写法 `{"user_id": <i64>}`，并校验 `status_code == 0`
//! - 配图同时提取 `image.urls` 与 `share.display_info.{images, image}`（忽略角标和夜间副本）
//! - 支持截断摘要单帖全文补全（含正文图与 `ext.att_share` 合并）及多种用户输入解析

use crate::crawler::guba::{json_id_str, json_str};
use crate::crawler::images::{extract_pic_urls, pick_images};
use crate::crawler::{html_images, html_to_text, AppError, AppResult, HttpClient, RawItem};
use crate::models::ProbeUserResp;
use chrono::{DateTime, FixedOffset};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::OnceLock;

const THS_LIST_API: &str = "https://c.10jqka.com.cn/user_center/open/api/content/v2/get_by_uid";
const THS_POST_API_PREFIX: &str =
    "https://c.10jqka.com.cn/lgt/post/open/api/post/info/get?content_id=";
const THS_USER_API_PREFIX: &str =
    "https://c.10jqka.com.cn/user_center/open/api/user/v1/get_info?is_audit=true&";

/// 同花顺富文本转纯文本（剥离 `<span data-hx-tag="stock">` 后保留 `$名称(代码)$`）
pub fn ths_text(s: &str) -> String {
    html_to_text(s)
}

/// 从同花顺帖子链接或跳转 URL 中提取 `contentId`
pub fn extract_ths_content_id(link: &str) -> Option<String> {
    static RE_CID: OnceLock<Regex> = OnceLock::new();
    let re = RE_CID.get_or_init(|| Regex::new(r"contentId[=_](\w+)").expect("合法正则"));
    re.captures(link)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

/// 从同花顺 `share.display_info` 提取分享卡片配图（跳过角标 `corner_mark_logo` 与夜间副本 `image_night`）
pub fn extract_ths_share_images(share: Option<&Value>) -> Vec<String> {
    let Some(info) = share
        .and_then(|s| s.get("display_info"))
        .and_then(|d| d.as_object())
    else {
        return Vec::new();
    };

    let mut urls = Vec::new();
    if let Some(arr) = info.get("images").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(u) = item.get("url").and_then(|v| v.as_str()) {
                if !u.trim().is_empty() {
                    urls.push(u.trim().to_string());
                }
            } else if let Some(u) = item.as_str() {
                if !u.trim().is_empty() {
                    urls.push(u.trim().to_string());
                }
            }
        }
    }
    if let Some(main_img) = info.get("image").and_then(|v| v.as_str()) {
        if !main_img.trim().is_empty() {
            urls.push(main_img.trim().to_string());
        }
    }
    urls
}

fn format_beijing_ms(ms: i64) -> String {
    let tz = FixedOffset::east_opt(8 * 3600).expect("东八区偏移有效");
    DateTime::from_timestamp_millis(ms)
        .map(|dt| dt.with_timezone(&tz).format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default()
}

/// 解析同花顺 `get_by_uid` 接口的 `data` 字段为统一 `RawItem` 列表
pub fn parse_ths_posts_json(data: &Value) -> Vec<RawItem> {
    let mut items = Vec::new();
    let Some(contents) = data.get("contents").and_then(|v| v.as_array()) else {
        return items;
    };

    for c in contents {
        let info = c.get("info");
        let pid = json_id_str(info.and_then(|i| i.get("id")));
        let ctime_ms = info.and_then(|i| i.get("ctime")).and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
        });
        let Some(ms) = ctime_ms else {
            continue;
        };
        if pid.is_empty() || ms <= 0 {
            continue;
        }

        let is_forward = json_str(info.and_then(|i| i.get("type"))) == "forward";
        let text = ths_text(json_str(c.get("abstract").and_then(|a| a.get("content"))));
        let title = c
            .get("title")
            .and_then(|t| t.as_object())
            .map(|t| ths_text(json_str(t.get("content"))))
            .unwrap_or_default();

        let mut pics = extract_pic_urls(c.get("image").and_then(|im| im.get("urls")));
        pics.extend(extract_ths_share_images(c.get("share")));

        let stock_name = c
            .get("tag")
            .and_then(|t| t.get("tags"))
            .and_then(|t| t.as_array())
            .and_then(|tags| {
                tags.iter().find_map(|tag| {
                    if json_str(tag.get("type")) == "stock" {
                        let nm = json_str(tag.get("name")).trim();
                        if !nm.is_empty() {
                            return Some(nm.to_string());
                        }
                    }
                    None
                })
            });

        let pc_jump = json_str(info.and_then(|i| i.get("pc_jump_url")));
        let jump = json_str(info.and_then(|i| i.get("jump_url")));
        let link = if !pc_jump.is_empty() { pc_jump } else { jump };
        // 与 monitor.py 一致：优先从 jump_url 提取 contentId，取不到再从 pc_jump_url 提取
        let ths_content_id =
            extract_ths_content_id(jump).or_else(|| extract_ths_content_id(pc_jump));

        items.push(RawItem {
            key: format!("H{pid}"),
            kind: if is_forward { "转发" } else { "发帖" }.to_string(),
            icon: if is_forward { "🔁" } else { "📝" }.to_string(),
            time: format_beijing_ms(ms),
            title,
            content: text,
            bar: stock_name.unwrap_or_else(|| "同花顺".to_string()),
            ctx_user: String::new(),
            ctx_text: String::new(),
            link: link.to_string(),
            quote_user: String::new(),
            quote_text: String::new(),
            images: pick_images(pics),
            quote_images: Vec::new(),
            ths_content_id,
        });
    }
    items
}

/// 校验并拆包同花顺接口响应（必须满足 `status_code == 0`）
pub fn parse_ths_envelope(body: &str) -> AppResult<Value> {
    let d: Value = serde_json::from_str(body)?;
    let code = d.get("status_code").and_then(|v| v.as_i64());
    if code != Some(0) {
        let msg = json_str(d.get("status_msg"));
        return Err(AppError::Crawler(format!(
            "同花顺接口返回 {}：{}",
            code.map(|c| c.to_string())
                .unwrap_or_else(|| "未知".to_string()),
            msg
        )));
    }
    Ok(d.get("data").cloned().unwrap_or_else(|| json!({})))
}

async fn ths_request(
    client: &HttpClient,
    url: &str,
    body: Option<&Value>,
) -> AppResult<Value> {
    let req = match body {
        Some(payload) => client.post(url).json(payload),
        None => client.get(url),
    };

    let resp = req
        .header("Accept", "application/json, text/plain, */*")
        .header("Referer", "https://c.10jqka.com.cn/")
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Crawler(format!(
            "同花顺接口返回状态码 {}",
            resp.status().as_u16()
        )));
    }

    let text = resp.text().await?;
    parse_ths_envelope(&text)
}

/// 拉取同花顺用户最近发帖（最多 10 条，必须用下划线 `{"user_id": i64}`）
pub async fn fetch_ths_posts(client: &HttpClient, uid: &str) -> AppResult<Vec<RawItem>> {
    let uid_num: i64 = uid
        .trim()
        .parse()
        .map_err(|_| AppError::InvalidInput("同花顺用户 ID 必须是纯数字".to_string()))?;
    let payload = json!({ "user_id": uid_num });
    let data = ths_request(client, THS_LIST_API, Some(&payload)).await?;
    Ok(parse_ths_posts_json(&data))
}

/// 为同花顺摘要结尾带省略号的未见长帖补全全文，并合并正文图片与分享图
pub async fn complete_ths_truncated(
    client: &HttpClient,
    items: &mut [RawItem],
    seen: &HashSet<String>,
) -> Vec<(String, String)> {
    let mut errors = Vec::new();
    for it in items.iter_mut() {
        let cid = it
            .ths_content_id
            .take()
            .or_else(|| extract_ths_content_id(&it.link));
        if seen.contains(&it.key) {
            continue;
        }
        let Some(cid) = cid else {
            continue;
        };
        let body = it.content.trim_end();
        if !(body.ends_with("...") || body.ends_with('…')) {
            continue;
        }
        let url = format!("{THS_POST_API_PREFIX}{cid}");
        match ths_request(client, &url, None).await {
            Ok(data) => {
                let post = data.get("post");
                let raw_html = json_str(post.and_then(|p| p.get("content")));
                let full = ths_text(raw_html);
                if full.chars().count() > body.chars().count() {
                    it.content = full;
                    let att_share = post
                        .and_then(|p| p.get("ext"))
                        .and_then(|e| e.get("att_share"));
                    let mut merged = it.images.clone();
                    merged.extend(html_images(raw_html));
                    merged.extend(extract_ths_share_images(att_share));
                    it.images = pick_images(merged);
                }
            }
            Err(e) => {
                tracing::warn!(key = %it.key, err = %e, "补全同花顺长帖全文失败，保留摘要");
                errors.push((it.key.clone(), e.to_string()));
            }
        }
    }
    errors
}

/// 解析同花顺用户输入（纯数字 UID / 含 `user_code=` 的个人主页链接 / 含 `contentId` 的帖子链接）
pub async fn resolve_ths_user(client: &HttpClient, input: &str) -> AppResult<ProbeUserResp> {
    static RE_USER_CODE: OnceLock<Regex> = OnceLock::new();
    let s = input.trim();
    if s.is_empty() {
        return Err(AppError::InvalidInput(
            "请填同花顺用户 ID，或粘贴他的帖子 / 个人主页链接".to_string(),
        ));
    }

    let query = if s.chars().all(|c| c.is_ascii_digit()) {
        format!("uid={s}")
    } else {
        let re_uc =
            RE_USER_CODE.get_or_init(|| Regex::new(r"user_code=(\w+)").expect("合法正则"));
        if let Some(code) = re_uc.captures(s).and_then(|c| c.get(1)) {
            format!("user_code={}", code.as_str())
        } else if let Some(cid) = extract_ths_content_id(s) {
            let post_url = format!("{THS_POST_API_PREFIX}{cid}");
            let data = ths_request(client, &post_url, None).await?;
            let user = data.get("post").and_then(|p| p.get("user"));
            let uid = json_id_str(user.and_then(|u| u.get("uid")));
            if uid.is_empty() {
                return Err(AppError::NotFound("这个帖子链接没解析出作者".to_string()));
            }
            let name = json_str(user.and_then(|u| u.get("nickname"))).to_string();
            return Ok(ProbeUserResp { uid, name });
        } else {
            return Err(AppError::InvalidInput(
                "请填同花顺用户 ID，或粘贴他的帖子 / 个人主页链接".to_string(),
            ));
        }
    };

    let user_url = format!("{THS_USER_API_PREFIX}{query}");
    let d = ths_request(client, &user_url, None).await?;
    let uid = json_id_str(d.get("user_id"));
    if uid.is_empty() {
        return Err(AppError::NotFound("没找到这个同花顺用户".to_string()));
    }
    let name = json_str(d.get("nickname")).to_string();
    Ok(ProbeUserResp { uid, name })
}

/// 查询同花顺用户的头像 URL（优先 `avatar`，回退 `pass_audit_avatar`）
pub async fn fetch_ths_avatar_url(client: &HttpClient, uid: &str) -> AppResult<String> {
    let uid = uid.trim();
    if uid.is_empty() || !uid.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::InvalidInput("同花顺用户 ID 必须是纯数字".to_string()));
    }
    let user_url = format!("{THS_USER_API_PREFIX}uid={uid}");
    let d = ths_request(client, &user_url, None).await?;
    let avatar = json_str(d.get("avatar")).trim();
    let fallback = json_str(d.get("pass_audit_avatar")).trim();
    let picked = if !avatar.is_empty() { avatar } else { fallback };
    if picked.is_empty() {
        return Err(AppError::NotFound("同花顺用户未返回头像地址".to_string()));
    }
    Ok(picked.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_ths_content_id() {
        assert_eq!(
            extract_ths_content_id("https://t.10jqka.com.cn/pid_1.shtml?contentId=abc123XYZ"),
            Some("abc123XYZ".to_string())
        );
        assert_eq!(
            extract_ths_content_id("https://c.10jqka.com.cn/m/post/contentId_987654.html"),
            Some("987654".to_string())
        );
        assert_eq!(extract_ths_content_id("https://c.10jqka.com.cn/"), None);
    }

    #[test]
    fn test_extract_ths_share_images_skips_corner_and_night() {
        let share = serde_json::json!({
            "display_info": {
                "images": [
                    { "url": "https://u.thsi.cn/img/1.png" },
                    "https://u.thsi.cn/img/2.jpg"
                ],
                "image": "https://u.thsi.cn/img/main.png",
                "corner_mark_logo": "https://u.thsi.cn/img/badge.png",
                "image_night": "https://u.thsi.cn/img/night.png"
            }
        });
        assert_eq!(
            extract_ths_share_images(Some(&share)),
            vec![
                "https://u.thsi.cn/img/1.png",
                "https://u.thsi.cn/img/2.jpg",
                "https://u.thsi.cn/img/main.png",
            ]
        );
    }

    #[test]
    fn test_parse_ths_posts_json() {
        // 2026-09-18 09:30:00 +08:00 == 1789695000000 ms
        let data = serde_json::json!({
            "contents": [
                {
                    "info": {
                        "id": 9001,
                        "type": "post",
                        "ctime": 1789695000000_i64,
                        "pc_jump_url": "https://c.10jqka.com.cn/post?contentId=cid9001"
                    },
                    "title": { "content": "早盘观察" },
                    "abstract": { "content": "<p><span data-hx-tag=\"stock\">$九阳股份(002242)$</span> 放量拉升</p>" },
                    "tag": {
                        "tags": [
                            { "type": "topic", "name": "热议" },
                            { "type": "stock", "name": "九阳股份" }
                        ]
                    },
                    "image": { "urls": ["https://u.thsi.cn/1.jpg"] },
                    "share": {
                        "display_info": {
                            "image": "https://u.thsi.cn/share.jpg",
                            "image_night": "https://u.thsi.cn/night.jpg"
                        }
                    }
                },
                {
                    "info": {
                        "id": "9002",
                        "type": "forward",
                        "ctime": 1789695060000_i64,
                        "jump_url": "https://c.10jqka.com.cn/m?contentId_cid9002"
                    },
                    "abstract": { "content": "转发点评" }
                }
            ]
        });

        let items = parse_ths_posts_json(&data);
        assert_eq!(items.len(), 2);

        assert_eq!(items[0].key, "H9001");
        assert_eq!(items[0].kind, "发帖");
        assert_eq!(items[0].icon, "📝");
        assert_eq!(items[0].time, "2026-09-18 09:30:00");
        assert_eq!(items[0].title, "早盘观察");
        assert_eq!(items[0].content, "$九阳股份(002242)$ 放量拉升");
        assert_eq!(items[0].bar, "九阳股份");
        assert_eq!(items[0].ths_content_id.as_deref(), Some("cid9001"));
        assert_eq!(
            items[0].images,
            vec!["https://u.thsi.cn/1.jpg", "https://u.thsi.cn/share.jpg"]
        );

        assert_eq!(items[1].key, "H9002");
        assert_eq!(items[1].kind, "转发");
        assert_eq!(items[1].icon, "🔁");
        assert_eq!(items[1].bar, "同花顺");
        assert_eq!(items[1].time, "2026-09-18 09:31:00");
        assert_eq!(items[1].ths_content_id.as_deref(), Some("cid9002"));
    }

    #[test]
    fn test_parse_ths_envelope_status_code() {
        assert!(parse_ths_envelope(r#"{"status_code": 0, "data": {"contents": []}}"#).is_ok());
        assert!(parse_ths_envelope(r#"{"status_code": 403, "status_msg": "拒绝访问"}"#)
            .unwrap_err()
            .to_string()
            .contains("拒绝访问"));
    }
}
