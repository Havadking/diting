//! 正文上下文拆分、日期与星期格式化工具（1:1 移植自原 `utils/content.ts`）。

use std::sync::OnceLock;

use chrono::{Datelike, Local, NaiveDate};
use regex::Regex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedContext {
    pub label: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitContentResult {
    pub ctx: Option<ParsedContext>,
    pub body: String,
}

fn ctx_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?s)^\[(评论|转发自|转推自)\s*([^《\]]*?)\s*(?:《(.*?)》)?\]\s*(.*)$")
            .expect("ctx regex")
    })
}

/// 拆分正文开头的 `[评论《xx》]` / `[转发自 某人《xx》]` / `[转推自 某人]` 上下文前缀。
pub fn split_ctx(raw: &str) -> SplitContentResult {
    if let Some(cap) = ctx_regex().captures(raw) {
        let verb = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let who = cap.get(2).map(|m| m.as_str().trim()).unwrap_or("");
        let title = cap.get(3).map(|m| m.as_str().trim()).unwrap_or("");
        let body = cap.get(4).map(|m| m.as_str()).unwrap_or("");
        let label = if verb == "评论" {
            "评论".to_string()
        } else if who.is_empty() {
            verb.to_string()
        } else {
            format!("{verb} {who}")
        };
        return SplitContentResult {
            ctx: Some(ParsedContext {
                label,
                title: title.to_string(),
            }),
            body: body.to_string(),
        };
    }
    SplitContentResult {
        ctx: None,
        body: raw.to_string(),
    }
}

/// 返回本地当前日期 `YYYY-MM-DD`。
pub fn today_str() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

/// 返回 `YYYY-MM-DD` 对应的中文星期。
pub fn weekday_of(date_str: &str) -> &'static str {
    if date_str.len() < 10 {
        return "";
    }
    let Ok(d) = NaiveDate::parse_from_str(&date_str[..10], "%Y-%m-%d") else {
        return "";
    };
    match d.weekday() {
        chrono::Weekday::Sun => "周日",
        chrono::Weekday::Mon => "周一",
        chrono::Weekday::Tue => "周二",
        chrono::Weekday::Wed => "周三",
        chrono::Weekday::Thu => "周四",
        chrono::Weekday::Fri => "周五",
        chrono::Weekday::Sat => "周六",
    }
}

/// 提取 `"YYYY-MM-DD HH:MM:SS"` 中的 `"HH:MM"`。
pub fn format_time_hm(time_str: &str) -> &str {
    if time_str.len() >= 16 {
        &time_str[11..16]
    } else {
        time_str
    }
}

/// 提取用户名首字用于窄轨头像。
pub fn user_initial(name: &str) -> String {
    let clean = name.trim().trim_start_matches(|c| c == '@' || c == '#' || c == ' ');
    clean
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_split_ctx_comment_and_repost() {
        let r = split_ctx("[评论《光模块大涨》] 看好三季度业绩");
        assert_eq!(r.ctx.as_ref().unwrap().label, "评论");
        assert_eq!(r.ctx.as_ref().unwrap().title, "光模块大涨");
        assert_eq!(r.body, "看好三季度业绩");

        let r2 = split_ctx("普通原帖正文");
        assert!(r2.ctx.is_none());
        assert_eq!(r2.body, "普通原帖正文");
    }
}
