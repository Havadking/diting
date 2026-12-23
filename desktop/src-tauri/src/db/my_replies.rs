//! 「我的评论」SQLite 持久化与查询（兼容既有 `my_replies` 与 `my_sync_meta` 表）。
//!
//! 严格对齐 Python 版 `monitor.py` 的表结构与查询口径：
//! - 主键 `(uid, key)`，切换不同账号 UID 互不覆盖；
//! - 回复对象表达式 `COALESCE(NULLIF(to_user, ''), post_user)`（回复他人评论时取评论作者，直接评帖时取帖主）；
//! - 按 `(time DESC, key DESC)` 倒序二元游标翻页；
//! - 首页查询（未传 `before`）附带 `total`、`matched`、`targets`（前 40 位）、`range`、`meta`。

use chrono::Local;
use rusqlite::{params, types::Value as SqlValue, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::crawler::guba::RawMyReply;
use crate::db::Database;
use crate::error::AppResult;

const SELECT_COLS: &str =
    "key, uid, time, content, bar, code, post_id, post_title, post_user, post_user_id, to_user, to_user_id, to_text, link";

/// 回复对象 SQL 表达式：优先取被回复评论作者，否则取帖主
const MY_TARGET_EXPR: &str = "COALESCE(NULLIF(to_user, ''), post_user)";

/// 回复对象 UID SQL 表达式：与 `MY_TARGET_EXPR` 严格对齐
const MY_TARGET_UID_EXPR: &str =
    "CASE WHEN COALESCE(to_user, '') != '' THEN COALESCE(to_user_id, '') ELSE COALESCE(post_user_id, '') END";

/// 单条「我的评论」持久化与前端展示结构
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MyReplyEntry {
    pub key: String,
    pub uid: String,
    pub time: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub bar: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub post_id: String,
    #[serde(default)]
    pub post_title: String,
    #[serde(default)]
    pub post_user: String,
    #[serde(default)]
    pub post_user_id: String,
    #[serde(default)]
    pub to_user: String,
    #[serde(default)]
    pub to_user_id: String,
    #[serde(default)]
    pub to_text: String,
    #[serde(default)]
    pub link: String,
}

/// 回复对象排行项（按回复次数降序）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MyReplyTarget {
    pub user: String,
    pub count: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub uid: String,
}

/// 评论时间跨度（无数据时均为空串）
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MyReplyRange {
    pub earliest: String,
    pub latest: String,
}

/// 单个 UID 的同步断点元信息（映射 `my_sync_meta` 表）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MySyncMeta {
    pub uid: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub complete: bool,
    #[serde(default = "default_next_page")]
    pub next_page: u32,
    #[serde(default)]
    pub last_sync: String,
    #[serde(default)]
    pub last_error: String,
}

fn default_next_page() -> u32 {
    1
}

impl MySyncMeta {
    /// 构造尚未同步过的初始元信息
    pub fn empty(uid: &str) -> Self {
        Self {
            uid: uid.to_string(),
            nickname: String::new(),
            complete: false,
            next_page: 1,
            last_sync: String::new(),
            last_error: String::new(),
        }
    }
}

/// 「我的评论」后台同步实时状态（供前端进度条与 `diting:my_sync` 事件使用）
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MySyncState {
    pub running: bool,
    pub uid: String,
    pub page: u32,
    pub added: u64,
    pub text: String,
    pub error: String,
    pub done_at: String,
}

/// 「我的评论」查询参数（供 Tauri Command `query_my_replies` 与 `GET /api/my/replies` 共用）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MyRepliesQueryReq {
    pub q: Option<String>,
    pub to: Option<String>,
    pub before: Option<String>,
    pub before_key: Option<String>,
    pub limit: Option<usize>,
}

/// 「我的评论」查询响应
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MyRepliesResp {
    pub uid: String,
    pub sync: MySyncState,
    pub items: Vec<MyReplyEntry>,
    pub has_more: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub targets: Option<Vec<MyReplyTarget>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<MyReplyRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<MySyncMeta>,
}

fn now_str() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn escape_like_pattern(kw: &str) -> String {
    let mut out = String::with_capacity(kw.len() + 2);
    out.push('%');
    for ch in kw.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push('%');
    out
}

fn row_to_entry(row: &Row<'_>) -> rusqlite::Result<MyReplyEntry> {
    Ok(MyReplyEntry {
        key: row.get::<_, String>(0)?,
        uid: row.get::<_, String>(1)?,
        time: row.get::<_, String>(2)?,
        content: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
        bar: row.get::<_, Option<String>>(4)?.unwrap_or_default(),
        code: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
        post_id: row.get::<_, Option<String>>(6)?.unwrap_or_default(),
        post_title: row.get::<_, Option<String>>(7)?.unwrap_or_default(),
        post_user: row.get::<_, Option<String>>(8)?.unwrap_or_default(),
        post_user_id: row.get::<_, Option<String>>(9)?.unwrap_or_default(),
        to_user: row.get::<_, Option<String>>(10)?.unwrap_or_default(),
        to_user_id: row.get::<_, Option<String>>(11)?.unwrap_or_default(),
        to_text: row.get::<_, Option<String>>(12)?.unwrap_or_default(),
        link: row.get::<_, Option<String>>(13)?.unwrap_or_default(),
    })
}

fn build_where(uid: &str, keyword: &str, target: &str) -> (Vec<String>, Vec<SqlValue>) {
    let mut clauses = vec!["uid = ?".to_string()];
    let mut values: Vec<SqlValue> = vec![SqlValue::Text(uid.to_string())];

    let kw = keyword.trim();
    if !kw.is_empty() {
        let pat = escape_like_pattern(kw);
        clauses.push(
            "(content LIKE ? ESCAPE '\\' OR post_title LIKE ? ESCAPE '\\' OR to_text LIKE ? ESCAPE '\\' OR to_user LIKE ? ESCAPE '\\' OR post_user LIKE ? ESCAPE '\\' OR bar LIKE ? ESCAPE '\\')".to_string(),
        );
        for _ in 0..6 {
            values.push(SqlValue::Text(pat.clone()));
        }
    }

    let to = target.trim();
    if !to.is_empty() {
        clauses.push(format!("{MY_TARGET_EXPR} = ?"));
        values.push(SqlValue::Text(to.to_string()));
    }

    (clauses, values)
}

fn count_conn(conn: &Connection, uid: &str, keyword: &str, target: &str) -> AppResult<u64> {
    let (clauses, values) = build_where(uid, keyword, target);
    let sql = format!("SELECT COUNT(*) FROM my_replies WHERE {}", clauses.join(" AND "));
    let n: i64 = conn.query_row(&sql, rusqlite::params_from_iter(values.iter()), |r| {
        r.get(0)
    })?;
    Ok(n.max(0) as u64)
}

fn targets_conn(conn: &Connection, uid: &str, limit: usize) -> AppResult<Vec<MyReplyTarget>> {
    let sql = format!(
        "SELECT {MY_TARGET_EXPR} AS t, COUNT(*) AS n, MAX({MY_TARGET_UID_EXPR}) AS target_uid
         FROM my_replies
         WHERE uid = ?1 AND {MY_TARGET_EXPR} != ''
         GROUP BY t
         ORDER BY n DESC, MAX(time) DESC
         LIMIT ?2"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(params![uid, limit as i64], |r| {
            Ok(MyReplyTarget {
                user: r.get::<_, String>(0)?,
                count: r.get::<_, i64>(1)?.max(0) as u64,
                uid: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn range_conn(conn: &Connection, uid: &str) -> AppResult<MyReplyRange> {
    let (earliest, latest): (Option<String>, Option<String>) = conn.query_row(
        "SELECT MIN(time), MAX(time) FROM my_replies WHERE uid = ?1",
        [uid],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(MyReplyRange {
        earliest: earliest.unwrap_or_default(),
        latest: latest.unwrap_or_default(),
    })
}

fn get_meta_conn(conn: &Connection, uid: &str) -> AppResult<MySyncMeta> {
    let row = conn
        .query_row(
            "SELECT uid, nickname, complete, next_page, last_sync, last_error
             FROM my_sync_meta
             WHERE uid = ?1",
            [uid],
            |r| {
                let complete_i: i64 = r.get(2)?;
                let next_page_i: i64 = r.get(3)?;
                Ok(MySyncMeta {
                    uid: r.get(0)?,
                    nickname: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    complete: complete_i != 0,
                    next_page: next_page_i.max(1) as u32,
                    last_sync: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    last_error: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or_else(|| MySyncMeta::empty(uid)))
}

impl Database {
    /// 事务批量写入「我的评论」（`INSERT OR IGNORE`），返回实际新插入条数
    pub fn upsert_my_replies(&self, uid: &str, records: &[RawMyReply]) -> AppResult<usize> {
        if records.is_empty() {
            return Ok(0);
        }
        let saved_at = now_str();
        self.with_writer(|conn| {
            let tx = conn.transaction()?;
            let mut inserted = 0usize;
            {
                let mut stmt = tx.prepare(
                    "INSERT OR IGNORE INTO my_replies
                     (key, uid, time, content, bar, code, post_id, post_title, post_user, post_user_id, to_user, to_user_id, to_text, link, saved_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                )?;
                let mut backfill_stmt = tx.prepare(
                    "UPDATE my_replies
                     SET post_user_id = CASE WHEN COALESCE(post_user_id, '') = '' THEN ?1 ELSE post_user_id END,
                         to_user_id = CASE WHEN COALESCE(to_user_id, '') = '' THEN ?2 ELSE to_user_id END
                     WHERE uid = ?3 AND key = ?4
                       AND (COALESCE(post_user_id, '') = '' OR COALESCE(to_user_id, '') = '')",
                )?;
                for r in records {
                    let changed = stmt.execute(params![
                        r.key,
                        uid,
                        r.time,
                        r.content,
                        r.bar,
                        r.code,
                        r.post_id,
                        r.post_title,
                        r.post_user,
                        r.post_user_id,
                        r.to_user,
                        r.to_user_id,
                        r.to_text,
                        r.link,
                        saved_at,
                    ])?;
                    if changed > 0 {
                        inserted += 1;
                    } else if !r.post_user_id.is_empty() || !r.to_user_id.is_empty() {
                        let _ = backfill_stmt.execute(params![
                            r.post_user_id,
                            r.to_user_id,
                            uid,
                            r.key,
                        ])?;
                    }
                }
            }
            tx.commit()?;
            Ok(inserted)
        })
    }

    /// 统计指定 UID 的评论条数（支持按关键词与回复对象筛选）
    pub fn count_my_replies(&self, uid: &str, keyword: &str, target: &str) -> AppResult<u64> {
        self.with_reader(|conn| count_conn(conn, uid, keyword, target))
    }

    /// 分页查询「我的评论」（按时间倒序，支持关键词 `q`、回复对象 `to` 与二元游标 `(before, before_key)`）
    ///
    /// 当未传 `before`（首页）时，同时返回 `total`、`matched`、`targets`（前 40 名）、`range` 与 `meta`。
    pub fn query_my_replies(&self, uid: &str, req: &MyRepliesQueryReq) -> AppResult<MyRepliesResp> {
        let keyword = req.q.as_deref().unwrap_or("").trim();
        let target = req.to.as_deref().unwrap_or("").trim();
        let before = req.before.as_deref().unwrap_or("").trim();
        let before_key = req.before_key.as_deref().unwrap_or("").trim();
        let limit = req.limit.unwrap_or(50).clamp(1, 500);

        self.with_reader(|conn| {
            let (mut clauses, mut values) = build_where(uid, keyword, target);
            if !before.is_empty() {
                clauses.push("(time < ? OR (time = ? AND key < ?))".to_string());
                let sentinel = if before_key.is_empty() {
                    "\u{ffff}"
                } else {
                    before_key
                };
                values.push(SqlValue::Text(before.to_string()));
                values.push(SqlValue::Text(before.to_string()));
                values.push(SqlValue::Text(sentinel.to_string()));
            }
            values.push(SqlValue::Integer((limit + 1) as i64));

            let sql = format!(
                "SELECT {SELECT_COLS} FROM my_replies WHERE {} ORDER BY time DESC, key DESC LIMIT ?",
                clauses.join(" AND ")
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut items = stmt
                .query_map(rusqlite::params_from_iter(values.iter()), row_to_entry)?
                .collect::<rusqlite::Result<Vec<_>>>()?;

            let has_more = items.len() > limit;
            if has_more {
                items.truncate(limit);
            }

            let (total, matched, targets, range, meta) = if before.is_empty() {
                let total_n = count_conn(conn, uid, "", "")?;
                let matched_n = if keyword.is_empty() && target.is_empty() {
                    total_n
                } else {
                    count_conn(conn, uid, keyword, target)?
                };
                (
                    Some(total_n),
                    Some(matched_n),
                    Some(targets_conn(conn, uid, 40)?),
                    Some(range_conn(conn, uid)?),
                    Some(get_meta_conn(conn, uid)?),
                )
            } else {
                (None, None, None, None, None)
            };

            Ok(MyRepliesResp {
                uid: uid.to_string(),
                sync: MySyncState::default(),
                items,
                has_more,
                total,
                matched,
                targets,
                range,
                meta,
            })
        })
    }

    /// 读取指定 UID 的同步元信息；不存在时返回默认未完成记录
    pub fn get_my_sync_meta(&self, uid: &str) -> AppResult<MySyncMeta> {
        self.with_reader(|conn| get_meta_conn(conn, uid))
    }

    /// 持久化指定 UID 的同步元信息
    pub fn save_my_sync_meta(&self, meta: &MySyncMeta) -> AppResult<()> {
        let complete_i: i64 = if meta.complete { 1 } else { 0 };
        let next_page_i: i64 = meta.next_page.max(1) as i64;
        self.with_writer(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO my_sync_meta
                 (uid, nickname, complete, next_page, last_sync, last_error)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    meta.uid,
                    meta.nickname,
                    complete_i,
                    next_page_i,
                    meta.last_sync,
                    meta.last_error,
                ],
            )?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_reply(
        key: &str,
        time: &str,
        content: &str,
        post_user: &str,
        to_user: &str,
    ) -> RawMyReply {
        let uid_for = |name: &str| match name {
            "老船长" => "10001001".to_string(),
            "路人甲" => "10001002".to_string(),
            "茅台信徒" => "10001003".to_string(),
            "半仓过节" => "10001004".to_string(),
            _ => String::new(),
        };
        RawMyReply {
            key: key.to_string(),
            time: time.to_string(),
            content: content.to_string(),
            bar: "中际旭创吧".to_string(),
            code: "300308".to_string(),
            post_id: "9001".to_string(),
            post_title: "光模块逻辑讨论".to_string(),
            post_user: post_user.to_string(),
            post_user_id: uid_for(post_user),
            to_user: to_user.to_string(),
            to_user_id: uid_for(to_user),
            to_text: if to_user.is_empty() {
                String::new()
            } else {
                "原评论内容".to_string()
            },
            link: "https://guba.eastmoney.com/news,300308,9001.html".to_string(),
        }
    }

    #[test]
    fn test_upsert_query_targets_cursor_and_meta() {
        let db = Database::open_in_memory().unwrap();
        let uid = "12345678";
        let batch = vec![
            sample_reply("R1", "2026-09-18 10:00:00", "看好光模块", "老船长", ""),
            sample_reply("R2", "2026-09-18 10:00:00", "确实稳健", "路人甲", "老船长"),
            sample_reply("R3", "2026-09-18 11:00:00", "100% 认同估值", "茅台信徒", ""),
            sample_reply("R4", "2026-09-19 09:30:00", "今天量能放大", "老船长", "半仓过节"),
        ];

        assert_eq!(db.upsert_my_replies(uid, &batch).unwrap(), 4);
        // 幂等重复写入新增为 0
        assert_eq!(db.upsert_my_replies(uid, &batch).unwrap(), 0);

        // 首页查询（带 total / matched / targets / range / meta）
        let page1 = db
            .query_my_replies(
                uid,
                &MyRepliesQueryReq {
                    limit: Some(2),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(page1.items.len(), 2);
        assert!(page1.has_more);
        assert_eq!(page1.items[0].key, "R4");
        assert_eq!(page1.items[1].key, "R3");
        assert_eq!(page1.total, Some(4));
        assert_eq!(page1.matched, Some(4));
        let targets = page1.targets.as_ref().unwrap();
        // 老船长：R1(post_user) + R2(to_user) = 2 次，排第 1
        assert_eq!(targets[0].user, "老船长");
        assert_eq!(targets[0].count, 2);
        assert_eq!(targets[0].uid, "10001001");
        assert_eq!(page1.items[0].post_user_id, "10001001");
        assert_eq!(page1.items[0].to_user_id, "10001004");
        let range = page1.range.as_ref().unwrap();
        assert_eq!(range.earliest, "2026-09-18 10:00:00");
        assert_eq!(range.latest, "2026-09-19 09:30:00");

        // 二元游标翻第 2 页：应拿到同秒的 R2 和 R1，且不重复不漏
        let last = page1.items.last().unwrap();
        let page2 = db
            .query_my_replies(
                uid,
                &MyRepliesQueryReq {
                    before: Some(last.time.clone()),
                    before_key: Some(last.key.clone()),
                    limit: Some(1),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(page2.items.len(), 1);
        assert_eq!(page2.items[0].key, "R2");
        assert!(page2.has_more);
        assert!(page2.total.is_none());

        let page3 = db
            .query_my_replies(
                uid,
                &MyRepliesQueryReq {
                    before: Some(page2.items[0].time.clone()),
                    before_key: Some(page2.items[0].key.clone()),
                    limit: Some(5),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(page3.items.len(), 1);
        assert_eq!(page3.items[0].key, "R1");
        assert!(!page3.has_more);

        // 按回复对象 + 带 % 转义的关键词筛选
        let by_target = db
            .query_my_replies(
                uid,
                &MyRepliesQueryReq {
                    to: Some("老船长".to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(by_target.matched, Some(2));

        let by_pct = db
            .query_my_replies(
                uid,
                &MyRepliesQueryReq {
                    q: Some("100%".to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(by_pct.matched, Some(1));
        assert_eq!(by_pct.items[0].key, "R3");

        // 同步元信息读写
        let mut meta = db.get_my_sync_meta(uid).unwrap();
        assert!(!meta.complete);
        assert_eq!(meta.next_page, 1);
        meta.nickname = "测试账号".to_string();
        meta.complete = true;
        meta.next_page = 1;
        meta.last_sync = "2026-09-19 10:00:00".to_string();
        db.save_my_sync_meta(&meta).unwrap();
        assert_eq!(db.get_my_sync_meta(uid).unwrap(), meta);
    }
}
