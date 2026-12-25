//! `summaries` 表持久化读写（AI 日报缓存）。
//!
//! 100% 兼容既有 `messages.db` 中的表结构：
//! `summaries(name, date, model, created_at, item_count, text)`，主键 `(name, date)`。

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::AppResult;

/// 单份 AI 日报记录（与 `summaries` 表及前端 `SummaryRecord` 1:1 对齐）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryRecord {
    pub name: String,
    pub date: String,
    pub model: String,
    pub created_at: String,
    pub item_count: usize,
    pub text: String,
}

fn row_to_summary(row: &Row<'_>) -> rusqlite::Result<SummaryRecord> {
    let item_count_i64: i64 = row.get::<_, Option<i64>>(4)?.unwrap_or(0);
    Ok(SummaryRecord {
        name: row.get::<_, String>(0)?,
        date: row.get::<_, String>(1)?,
        model: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
        created_at: row.get::<_, String>(3)?,
        item_count: item_count_i64.max(0) as usize,
        text: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
    })
}

impl Database {
    /// 读取指定博主在指定日期（`YYYY-MM-DD`）的缓存日报。
    ///
    /// 与 Python `monitor.load_summary` 一致：若历史库中误存了空白正文，视作无缓存返回 `None`。
    pub fn get_summary(&self, name: &str, date: &str) -> AppResult<Option<SummaryRecord>> {
        self.with_reader(|conn| {
            let rec = conn
                .query_row(
                    "SELECT name, date, model, created_at, item_count, text
                     FROM summaries
                     WHERE name = ?1 AND date = ?2",
                    params![name, date],
                    row_to_summary,
                )
                .optional()?;
            Ok(rec.filter(|r| !r.text.trim().is_empty()))
        })
    }

    /// 写入或覆盖指定博主某天的 AI 日报缓存。
    pub fn save_summary(&self, rec: &SummaryRecord) -> AppResult<()> {
        self.with_writer(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO summaries (name, date, model, created_at, item_count, text)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    rec.name,
                    rec.date,
                    rec.model,
                    rec.created_at,
                    rec.item_count as i64,
                    rec.text,
                ],
            )?;
            Ok(())
        })
    }

    /// 列出某天已生成过有效日报的博主名列表（用于日报页博主芯片打勾状态）。
    pub fn list_summary_names(&self, date: &str) -> AppResult<Vec<String>> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT name, text FROM summaries
                 WHERE date = ?1 AND text IS NOT NULL AND text != ''
                 ORDER BY name ASC",
            )?;
            let rows = stmt
                .query_map([date], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let names = rows
                .into_iter()
                .filter(|(_, text)| text.as_deref().is_some_and(|t| !t.trim().is_empty()))
                .map(|(name, _)| name)
                .collect();
            Ok(names)
        })
    }

    /// 列出某博主已生成过有效日报的全部日期（按日期倒序）。
    pub fn list_summary_dates(&self, name: &str) -> AppResult<Vec<String>> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT date, text FROM summaries
                 WHERE name = ?1 AND text IS NOT NULL AND text != ''
                 ORDER BY date DESC",
            )?;
            let rows = stmt
                .query_map([name], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let dates = rows
                .into_iter()
                .filter(|(_, text)| text.as_deref().is_some_and(|t| !t.trim().is_empty()))
                .map(|(date, _)| date)
                .collect();
            Ok(dates)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_record(name: &str, date: &str, text: &str, count: usize) -> SummaryRecord {
        SummaryRecord {
            name: name.to_string(),
            date: date.to_string(),
            model: "deepseek-chat".to_string(),
            created_at: "2026-09-18 16:00:00".to_string(),
            item_count: count,
            text: text.to_string(),
        }
    }

    #[test]
    fn test_summary_crud_empty_filter_and_lists() {
        let db = Database::open_in_memory().unwrap();
        assert!(db.get_summary("老船长", "2026-09-18").unwrap().is_none());

        let r1 = make_record("老船长", "2026-09-18", "## 今日总结\n偏多", 12);
        db.save_summary(&r1).unwrap();
        let got = db.get_summary("老船长", "2026-09-18").unwrap().unwrap();
        assert_eq!(got, r1);

        // 同主键覆盖更新
        let r1_v2 = make_record("老船长", "2026-09-18", "## 更新总结\n加仓光模块", 18);
        db.save_summary(&r1_v2).unwrap();
        assert_eq!(
            db.get_summary("老船长", "2026-09-18").unwrap().unwrap(),
            r1_v2
        );

        // 空白正文应视作无缓存，且不进入日期/博主列表
        let empty = make_record("空记录", "2026-09-18", "   \n ", 3);
        db.save_summary(&empty).unwrap();
        assert!(db.get_summary("空记录", "2026-09-18").unwrap().is_none());

        db.save_summary(&make_record("老船长", "2026-09-17", "昨日复盘", 8))
            .unwrap();
        db.save_summary(&make_record("半仓过节", "2026-09-18", "观望为主", 5))
            .unwrap();

        assert_eq!(
            db.list_summary_dates("老船长").unwrap(),
            vec!["2026-09-18".to_string(), "2026-09-17".to_string()]
        );
        assert_eq!(
            db.list_summary_names("2026-09-18").unwrap(),
            vec!["半仓过节".to_string(), "老船长".to_string()]
        );
    }
}
