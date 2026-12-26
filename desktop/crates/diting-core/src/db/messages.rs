//! `messages` 表读写、二元游标翻页与 FTS5 + LIKE 混合全文检索。

use chrono::Local;
use rusqlite::{
    params, params_from_iter, types::Value as SqlValue, Connection, OptionalExtension, Row,
};

use crate::db::Database;
use crate::error::AppResult;
use crate::models::{MessageEntry, SearchReq, SearchResp};

const SELECT_COLS: &str =
    "key, name, kind, icon, time, bar, content, link, quote_user, quote_text, images, quote_images";

const SELECT_M_COLS: &str =
    "m.key, m.name, m.kind, m.icon, m.time, m.bar, m.content, m.link, m.quote_user, m.quote_text, m.images, m.quote_images";

fn now_str() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn parse_images_col(raw: Option<String>) -> Vec<String> {
    let Some(s) = raw else {
        return Vec::new();
    };
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    serde_json::from_str::<Vec<String>>(trimmed)
        .map(|list| list.into_iter().filter(|u| !u.is_empty()).collect())
        .unwrap_or_default()
}

fn row_to_entry(row: &Row<'_>) -> rusqlite::Result<MessageEntry> {
    Ok(MessageEntry {
        key: row.get::<_, String>(0)?,
        name: row.get::<_, String>(1)?,
        kind: row.get::<_, String>(2)?,
        icon: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
        time: row.get::<_, String>(4)?,
        bar: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
        content: row.get::<_, Option<String>>(6)?.unwrap_or_default(),
        link: row.get::<_, Option<String>>(7)?.unwrap_or_default(),
        quote_user: row.get::<_, Option<String>>(8)?.unwrap_or_default(),
        quote_text: row.get::<_, Option<String>>(9)?.unwrap_or_default(),
        images: parse_images_col(row.get::<_, Option<String>>(10)?),
        quote_images: parse_images_col(row.get::<_, Option<String>>(11)?),
    })
}

fn normalize_date_from(d: &str) -> String {
    let s = d.trim();
    if s.len() == 10 {
        format!("{} 00:00:00", s)
    } else {
        s.to_string()
    }
}

fn normalize_date_to(d: &str) -> String {
    let s = d.trim();
    if s.len() == 10 {
        format!("{} 23:59:59", s)
    } else {
        s.to_string()
    }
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

fn escape_fts_phrase(kw: &str) -> String {
    let escaped = kw.replace('"', "\"\"");
    format!("\"{}\"", escaped)
}

impl Database {
    /// 幂等插入单条动态（`INSERT OR IGNORE`），返回是否实际新插入。
    pub fn insert_message(&self, entry: &MessageEntry) -> AppResult<bool> {
        let images_json = serde_json::to_string(&entry.images)?;
        let quote_images_json = serde_json::to_string(&entry.quote_images)?;
        let saved_at = now_str();
        self.with_writer(|conn| {
            let changed = conn.execute(
                "INSERT OR IGNORE INTO messages
                 (key, name, kind, icon, time, bar, content, link, quote_user, quote_text, images, quote_images, saved_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    entry.key,
                    entry.name,
                    entry.kind,
                    entry.icon,
                    entry.time,
                    entry.bar,
                    entry.content,
                    entry.link,
                    entry.quote_user,
                    entry.quote_text,
                    images_json,
                    quote_images_json,
                    saved_at,
                ],
            )?;
            Ok(changed > 0)
        })
    }

    /// 事务批量插入动态，返回实际新插入条数。
    pub fn insert_messages_batch(&self, entries: &[MessageEntry]) -> AppResult<usize> {
        if entries.is_empty() {
            return Ok(0);
        }
        let saved_at = now_str();
        self.with_writer(|conn| {
            let tx = conn.transaction()?;
            let mut inserted = 0usize;
            {
                let mut stmt = tx.prepare(
                    "INSERT OR IGNORE INTO messages
                     (key, name, kind, icon, time, bar, content, link, quote_user, quote_text, images, quote_images, saved_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                )?;
                for entry in entries {
                    let images_json = serde_json::to_string(&entry.images)?;
                    let quote_images_json = serde_json::to_string(&entry.quote_images)?;
                    let changed = stmt.execute(params![
                        entry.key,
                        entry.name,
                        entry.kind,
                        entry.icon,
                        entry.time,
                        entry.bar,
                        entry.content,
                        entry.link,
                        entry.quote_user,
                        entry.quote_text,
                        images_json,
                        quote_images_json,
                        saved_at,
                    ])?;
                    if changed > 0 {
                        inserted += 1;
                    }
                }
            }
            tx.commit()?;
            Ok(inserted)
        })
    }

    /// 读取最近 `limit` 条动态，返回按 `(time, key)` 升序排列（旧在前、最新在底）。
    pub fn load_recent(&self, limit: usize) -> AppResult<Vec<MessageEntry>> {
        let lim = limit.clamp(1, 5000) as i64;
        self.with_reader(|conn| {
            let sql = format!(
                "SELECT {} FROM messages ORDER BY time DESC, key DESC LIMIT ?1",
                SELECT_COLS
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt
                .query_map([lim], row_to_entry)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows.reverse();
            Ok(rows)
        })
    }

    /// 二元游标翻页：读取严格早于 `(before_time, before_key)` 的 `limit` 条，返回按 `(time, key)` 升序。
    pub fn load_older(
        &self,
        before_time: &str,
        before_key: &str,
        limit: usize,
    ) -> AppResult<Vec<MessageEntry>> {
        let lim = limit.clamp(1, 1000) as i64;
        let sentinel_key = if before_key.is_empty() {
            "\u{ffff}"
        } else {
            before_key
        };
        self.with_reader(|conn| {
            let sql = format!(
                "SELECT {} FROM messages
                 WHERE time < ?1 OR (time = ?1 AND key < ?2)
                 ORDER BY time DESC, key DESC LIMIT ?3",
                SELECT_COLS
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt
                .query_map(params![before_time, sentinel_key, lim], row_to_entry)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows.reverse();
            Ok(rows)
        })
    }

    /// 按指定用户名集合读取最近或严格早于 `(before_time, before_key)` 的 `limit` 条动态。
    /// 返回 `(items_asc, has_more)`，`items_asc` 按 `(time, key)` 升序排列。
    pub fn load_messages_for_names(
        &self,
        names: &[String],
        before_time: Option<&str>,
        before_key: Option<&str>,
        limit: usize,
    ) -> AppResult<(Vec<MessageEntry>, bool)> {
        if names.is_empty() {
            return Ok((Vec::new(), false));
        }
        let lim = limit.clamp(1, 1000);
        let fetch_lim = (lim + 1) as i64;
        self.with_reader(|conn| {
            let mut sql = format!("SELECT {} FROM messages WHERE name IN (", SELECT_COLS);
            let mut values: Vec<SqlValue> = Vec::with_capacity(names.len() + 4);
            for (idx, name) in names.iter().enumerate() {
                if idx > 0 {
                    sql.push_str(", ");
                }
                sql.push_str(&format!("?{}", idx + 1));
                values.push(SqlValue::Text(name.clone()));
            }
            sql.push(')');

            if let Some(bt) = before_time.filter(|s| !s.is_empty()) {
                let bk = before_key
                    .filter(|s| !s.is_empty())
                    .unwrap_or("\u{ffff}");
                let p_time = values.len() + 1;
                let p_key = values.len() + 2;
                sql.push_str(&format!(
                    " AND (time < ?{p_time} OR (time = ?{p_time} AND key < ?{p_key}))"
                ));
                values.push(SqlValue::Text(bt.to_string()));
                values.push(SqlValue::Text(bk.to_string()));
            }

            let p_lim = values.len() + 1;
            sql.push_str(&format!(" ORDER BY time DESC, key DESC LIMIT ?{p_lim}"));
            values.push(SqlValue::Integer(fetch_lim));

            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt
                .query_map(params_from_iter(values.iter()), row_to_entry)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let has_more = rows.len() > lim;
            if has_more {
                rows.truncate(lim);
            }
            rows.reverse();
            Ok((rows, has_more))
        })
    }

    /// 按主键精确查询单条动态（用于点击 Windows 通知时的精准定位补载）。
    pub fn get_item_by_key(&self, key: &str) -> AppResult<Option<MessageEntry>> {
        self.with_reader(|conn| {
            let sql = format!("SELECT {} FROM messages WHERE key = ?1", SELECT_COLS);
            let item = conn.query_row(&sql, [key], row_to_entry).optional()?;
            Ok(item)
        })
    }

    /// 按博主与日期读取某天全部动态（供 M2 AI 日报使用，按时间升序）。
    pub fn load_day_messages(&self, name: &str, date: &str) -> AppResult<Vec<MessageEntry>> {
        let start = format!("{} 00:00:00", date);
        let end = format!("{} 23:59:60", date);
        self.with_reader(|conn| {
            let sql = format!(
                "SELECT {} FROM messages
                 WHERE name = ?1 AND time >= ?2 AND time < ?3
                 ORDER BY time ASC, key ASC",
                SELECT_COLS
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt
                .query_map(params![name, start, end], row_to_entry)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
    }

    /// 统计 `messages` 表总行数。
    pub fn count_messages(&self) -> AppResult<u64> {
        self.with_reader(|conn| {
            let cnt: i64 = conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))?;
            Ok(cnt.max(0) as u64)
        })
    }

    /// 列出库中有动态记录的历史日期及当日总条数（按日期降序，最多返回 180 天）。
    pub fn list_message_dates(&self) -> AppResult<Vec<(String, u64)>> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT substr(time, 1, 10) AS d, COUNT(*)
                 FROM messages
                 WHERE length(time) >= 10
                 GROUP BY d
                 ORDER BY d DESC
                 LIMIT 180",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    let d: String = r.get(0)?;
                    let c: i64 = r.get(1)?;
                    Ok((d, c.max(0) as u64))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
    }

    /// 按日期区间 `[date_from, date_to]`（含首尾，格式 `YYYY-MM-DD`）直查历史动态（时间正序）。
    pub fn load_messages_by_date_range(
        &self,
        date_from: &str,
        date_to: &str,
        limit: usize,
    ) -> AppResult<Vec<MessageEntry>> {
        let start = format!("{} 00:00:00", date_from);
        let end = format!("{} 23:59:60", date_to);
        let lim = limit.clamp(1, 5000) as i64;
        self.with_reader(|conn| {
            let sql = format!(
                "SELECT {} FROM messages
                 WHERE time >= ?1 AND time < ?2
                 ORDER BY time ASC, key ASC
                 LIMIT ?3",
                SELECT_COLS
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt
                .query_map(params![start, end, lim], row_to_entry)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
    }

    /// 清空 `messages` 表（注意：界面顶栏「清空列表」仅清内存展示，不调用此方法；仅用于测试或显式清库）。
    pub fn clear_messages(&self) -> AppResult<usize> {
        self.with_writer(|conn| {
            let deleted = conn.execute("DELETE FROM messages", [])?;
            Ok(deleted)
        })
    }

    /// 混合全文检索：≥3 字符且 FTS5 已就绪时走 `messages_fts (trigram)`；
    /// 1–2 字符或 FTS5 回填尚未完成时自动降级为参数化 `LIKE ... ESCAPE '\'`。
    ///
    /// 结果统一按 `(time, key)` 升序返回。
    pub fn search_messages(&self, req: &SearchReq) -> AppResult<SearchResp> {
        let kw = req.query.trim();
        if kw.is_empty() {
            return Ok(SearchResp {
                items: Vec::new(),
                count: 0,
                engine: if self.is_fts_ready() {
                    "fts5".into()
                } else {
                    "like".into()
                },
            });
        }
        let limit = req.limit.unwrap_or(200).clamp(1, 500) as i64;
        let user_filter = req
            .user
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let date_from = req
            .date_from
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(normalize_date_from);
        let date_to = req
            .date_to
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(normalize_date_to);

        let use_fts = self.is_fts_ready() && kw.chars().count() >= 3;
        self.with_reader(|conn| {
            if use_fts {
                let items = search_via_fts(
                    conn,
                    kw,
                    user_filter.as_deref(),
                    date_from.as_deref(),
                    date_to.as_deref(),
                    limit,
                )?;
                let count = items.len();
                Ok(SearchResp {
                    items,
                    count,
                    engine: "fts5".into(),
                })
            } else {
                let items = search_via_like(
                    conn,
                    kw,
                    user_filter.as_deref(),
                    date_from.as_deref(),
                    date_to.as_deref(),
                    limit,
                )?;
                let count = items.len();
                Ok(SearchResp {
                    items,
                    count,
                    engine: "like".into(),
                })
            }
        })
    }
}

fn search_via_fts(
    conn: &Connection,
    kw: &str,
    user: Option<&str>,
    date_from: Option<&str>,
    date_to: Option<&str>,
    limit: i64,
) -> AppResult<Vec<MessageEntry>> {
    let mut sql = format!(
        "SELECT {} FROM messages_fts f
         JOIN messages m ON m.rowid = f.rowid
         WHERE messages_fts MATCH ?1",
        SELECT_M_COLS
    );
    let mut bind: Vec<SqlValue> = vec![SqlValue::Text(escape_fts_phrase(kw))];

    if let Some(u) = user {
        bind.push(SqlValue::Text(u.to_string()));
        sql.push_str(&format!(" AND m.name = ?{}", bind.len()));
    }
    if let Some(df) = date_from {
        bind.push(SqlValue::Text(df.to_string()));
        sql.push_str(&format!(" AND m.time >= ?{}", bind.len()));
    }
    if let Some(dt) = date_to {
        bind.push(SqlValue::Text(dt.to_string()));
        sql.push_str(&format!(" AND m.time <= ?{}", bind.len()));
    }
    bind.push(SqlValue::Integer(limit));
    sql.push_str(&format!(
        " ORDER BY m.time DESC, m.key DESC LIMIT ?{}",
        bind.len()
    ));

    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt
        .query_map(rusqlite::params_from_iter(bind), row_to_entry)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.reverse();
    Ok(rows)
}

fn search_via_like(
    conn: &Connection,
    kw: &str,
    user: Option<&str>,
    date_from: Option<&str>,
    date_to: Option<&str>,
    limit: i64,
) -> AppResult<Vec<MessageEntry>> {
    let pat = escape_like_pattern(kw);
    let mut sql = format!(
        "SELECT {} FROM messages
         WHERE (content LIKE ?1 ESCAPE '\\'
             OR bar LIKE ?1 ESCAPE '\\'
             OR name LIKE ?1 ESCAPE '\\'
             OR quote_text LIKE ?1 ESCAPE '\\')",
        SELECT_COLS
    );
    let mut bind: Vec<SqlValue> = vec![SqlValue::Text(pat)];

    if let Some(u) = user {
        bind.push(SqlValue::Text(u.to_string()));
        sql.push_str(&format!(" AND name = ?{}", bind.len()));
    }
    if let Some(df) = date_from {
        bind.push(SqlValue::Text(df.to_string()));
        sql.push_str(&format!(" AND time >= ?{}", bind.len()));
    }
    if let Some(dt) = date_to {
        bind.push(SqlValue::Text(dt.to_string()));
        sql.push_str(&format!(" AND time <= ?{}", bind.len()));
    }
    bind.push(SqlValue::Integer(limit));
    sql.push_str(&format!(
        " ORDER BY time DESC, key DESC LIMIT ?{}",
        bind.len()
    ));

    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt
        .query_map(rusqlite::params_from_iter(bind), row_to_entry)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.reverse();
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entry(key: &str, name: &str, time: &str, bar: &str, content: &str) -> MessageEntry {
        MessageEntry {
            key: key.to_string(),
            name: name.to_string(),
            kind: "发帖".to_string(),
            icon: "📝".to_string(),
            time: time.to_string(),
            bar: bar.to_string(),
            content: content.to_string(),
            link: format!("https://guba.eastmoney.com/news,300308,{}.html", key),
            quote_user: String::new(),
            quote_text: String::new(),
            images: vec!["https://gbres.dfcfw.com/a.jpg".into()],
            quote_images: vec![],
        }
    }

    #[test]
    fn insert_idempotent_cursor_paging_and_same_second_ordering() {
        let db = Database::open_in_memory().unwrap();
        let batch = vec![
            sample_entry("P001", "甲", "2026-09-10 10:00:00", "中际旭创", "第一条"),
            sample_entry("P002", "甲", "2026-09-10 10:00:00", "中际旭创", "同秒第二条"),
            sample_entry("P003", "甲", "2026-09-10 10:00:00", "中际旭创", "同秒第三条"),
            sample_entry("P004", "乙", "2026-09-10 10:05:00", "宁德时代", "最新一条"),
        ];
        assert_eq!(db.insert_messages_batch(&batch).unwrap(), 4);
        // 幂等重复插入不报错且计 0
        assert!(!db.insert_message(&batch[0]).unwrap());
        assert_eq!(db.count_messages().unwrap(), 4);

        let recent = db.load_recent(2).unwrap();
        assert_eq!(
            recent.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
            vec!["P003", "P004"]
        );

        // 二元游标：严格早于 (10:00:00, P003) 应拿到 P001、P002，不重不漏
        let older = db
            .load_older(&recent[0].time, &recent[0].key, 10)
            .unwrap();
        assert_eq!(
            older.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
            vec!["P001", "P002"]
        );

        let single = db.get_item_by_key("P002").unwrap().unwrap();
        assert_eq!(single.images, vec!["https://gbres.dfcfw.com/a.jpg"]);

        let day_rows = db.load_day_messages("甲", "2026-09-10").unwrap();
        assert_eq!(day_rows.len(), 3);
        assert_eq!(db.clear_messages().unwrap(), 4);
        assert_eq!(db.count_messages().unwrap(), 0);
    }

    #[test]
    fn load_messages_for_names_single_group_cursor_and_exact_has_more() {
        let db = Database::open_in_memory().unwrap();
        let batch = vec![
            sample_entry("A1", "野人", "2026-01-01 09:00:00", "中际旭创", "野人第一条"),
            sample_entry("A2", "野人", "2026-01-02 09:00:00", "中际旭创", "野人第二条"),
            sample_entry("A3", "野人", "2026-01-02 09:00:00", "中际旭创", "野人同秒第三条"),
            sample_entry("A4", "野人", "2026-01-03 09:00:00", "中际旭创", "野人第四条"),
            sample_entry("B1", "活跃甲", "2026-06-01 10:00:00", "宁德时代", "活跃甲1"),
            sample_entry("B2", "活跃甲", "2026-06-02 10:00:00", "宁德时代", "活跃甲2"),
            sample_entry("C1", "同组乙", "2026-01-02 12:00:00", "贵州茅台", "同组乙1"),
        ];
        db.insert_messages_batch(&batch).unwrap();

        // 空集合直接返回空且 has_more=false
        let (empty, has_more) = db.load_messages_for_names(&[], None, None, 10).unwrap();
        assert!(empty.is_empty());
        assert!(!has_more);

        // 不存在的用户
        let (none, has_more) = db
            .load_messages_for_names(&["不存在".into()], None, None, 10)
            .unwrap();
        assert!(none.is_empty());
        assert!(!has_more);

        // 单用户首次加载 2 条（应精确拿到 A3, A4，且 has_more=true，完全不含 B/C）
        let target = vec!["野人".to_string()];
        let (page1, has_more1) = db.load_messages_for_names(&target, None, None, 2).unwrap();
        assert_eq!(
            page1.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
            vec!["A3", "A4"]
        );
        assert!(has_more1);

        // 单用户翻页：正好剩 2 条，limit=2 时 has_more 应精确为 false
        let (page2, has_more2) = db
            .load_messages_for_names(&target, Some(&page1[0].time), Some(&page1[0].key), 2)
            .unwrap();
        assert_eq!(
            page2.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
            vec!["A1", "A2"]
        );
        assert!(!has_more2);

        // 分组（多用户）分页：野人 + 同组乙，不含 活跃甲
        let group = vec!["野人".to_string(), "同组乙".to_string()];
        let (g1, g_more1) = db.load_messages_for_names(&group, None, None, 3).unwrap();
        assert_eq!(
            g1.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
            vec!["A3", "C1", "A4"]
        );
        assert!(g_more1);
        assert!(g1.iter().all(|e| e.name != "活跃甲"));

        let (g2, g_more2) = db
            .load_messages_for_names(&group, Some(&g1[0].time), Some(&g1[0].key), 3)
            .unwrap();
        assert_eq!(
            g2.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
            vec!["A1", "A2"]
        );
        assert!(!g_more2);
    }

    #[test]
    fn hybrid_fts5_and_like_search_with_filters() {
        let db = Database::open_in_memory().unwrap();
        assert!(db.is_fts_ready());

        let mut e1 = sample_entry(
            "P101",
            "股海老船长",
            "2026-09-10 09:35:00",
            "中际旭创",
            "光模块1.6T订单超预期，继续格局",
        );
        e1.quote_text = "储能毛利如何".into();
        let e2 = sample_entry(
            "P102",
            "茅台信徒",
            "2026-09-12 14:20:00",
            "贵州茅台",
            "批价企稳，1500以下分批加仓 600519",
        );
        let e3 = sample_entry(
            "P103",
            "半仓过节",
            "2026-09-12 14:50:00",
            "上证指数",
            "仓位控制在 50% 以内，别追高",
        );
        db.insert_messages_batch(&[e1, e2, e3]).unwrap();

        // ≥3 字中文走 FTS5 trigram
        let res_fts = db
            .search_messages(&SearchReq {
                query: "光模块".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_fts.engine, "fts5");
        assert_eq!(res_fts.count, 1);
        assert_eq!(res_fts.items[0].key, "P101");

        // 6 位股票代码走 FTS5 trigram
        let res_code = db
            .search_messages(&SearchReq {
                query: "600519".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_code.engine, "fts5");
        assert_eq!(res_code.items[0].key, "P102");

        // quote_text 命中
        let res_quote = db
            .search_messages(&SearchReq {
                query: "储能毛利".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_quote.engine, "fts5");
        assert_eq!(res_quote.items[0].key, "P101");

        // 2 字短词自动降级 LIKE
        let res_short = db
            .search_messages(&SearchReq {
                query: "茅台".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_short.engine, "like");
        assert_eq!(res_short.count, 1);
        assert_eq!(res_short.items[0].key, "P102");

        // LIKE 通配符转义（搜 "50%" 不应误匹配其它条目）
        let res_pct = db
            .search_messages(&SearchReq {
                query: "%".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_pct.engine, "like");
        assert_eq!(res_pct.count, 1);
        assert_eq!(res_pct.items[0].key, "P103");

        // 日期与用户筛选组合
        let res_filtered = db
            .search_messages(&SearchReq {
                query: "批价企稳".into(),
                user: Some("茅台信徒".into()),
                date_from: Some("2026-09-12".into()),
                date_to: Some("2026-09-12".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_filtered.count, 1);
    }

    #[test]
    fn legacy_database_upgrade_and_fts_backfill() {
        // 模拟早期不含 quote_* / images 列且已有历史数据的旧版 messages.db
        let dir = std::env::temp_dir().join(format!(
            "diting-db-legacy-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("messages.db");

        {
            let raw = Connection::open(&db_path).unwrap();
            raw.execute_batch(
                "CREATE TABLE messages (
                    key TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    icon TEXT,
                    time TEXT NOT NULL,
                    bar TEXT,
                    content TEXT,
                    link TEXT,
                    saved_at TEXT NOT NULL
                );
                INSERT INTO messages (key, name, kind, icon, time, bar, content, link, saved_at)
                VALUES ('P_OLD_1', '老用户', '发帖', '📝', '2025-01-02 10:00:00', '莲花控股', '老库里的莲花控股算力帖', '', '2025-01-02 10:00:01');",
            )
            .unwrap();
        }

        let db = Database::open(&db_path).unwrap();
        // 老库尚未回填前：fts_ready 为 false，搜索自动降级 LIKE 且能查到老数据
        assert!(!db.is_fts_ready());
        let pre = db
            .search_messages(&SearchReq {
                query: "莲花控股".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(pre.engine, "like");
        assert_eq!(pre.count, 1);
        assert_eq!(pre.items[0].images, Vec::<String>::new());
        assert_eq!(pre.items[0].quote_images, Vec::<String>::new());

        // 执行一次 FTS5 回填后：fts_ready 变 true，查老数据走 FTS5，再调一次为幂等 no-op
        assert!(db.rebuild_fts_if_needed().unwrap());
        assert!(db.is_fts_ready());
        assert!(!db.rebuild_fts_if_needed().unwrap());

        let post = db
            .search_messages(&SearchReq {
                query: "莲花控股".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(post.engine, "fts5");
        assert_eq!(post.count, 1);
        assert_eq!(post.items[0].key, "P_OLD_1");

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
