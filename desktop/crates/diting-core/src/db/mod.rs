//! SQLite 持久化连接管理、幂等建表与 FTS5 增量升级。
//!
//! 严格遵循 `docs/desktop-design.md` §4.4：
//! - 100% 兼容现有 `messages.db` 四张表结构，不破坏任何既有列与主键；
//! - 开启 `WAL` + `busy_timeout = 5000`，支持单写多读；
//! - 增量创建 `messages_fts (tokenize='trigram')` 外部内容虚表及 3 条纯 SQL 同步触发器；
//! - 通过 `schema_meta` 标记避免重复回填，支持启动后后台异步回填并通过 `AtomicBool` 指示就绪状态。

pub mod messages;
pub mod my_replies;
pub mod summaries;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::error::AppResult;

const FTS_META_KEY: &str = "fts5_messages_v1";

/// SQLite 数据库句柄（线程安全，支持在 `spawn_blocking` 中并发读与串行写）。
#[derive(Debug)]
pub struct Database {
    db_path: PathBuf,
    is_memory: bool,
    writer: Mutex<Connection>,
    fts_ready: Arc<AtomicBool>,
}

impl Database {
    /// 打开或创建磁盘 SQLite 数据库并执行幂等结构升级。
    pub fn open(path: impl Into<PathBuf>) -> AppResult<Self> {
        let db_path = path.into();
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(&db_path)?;
        configure_writer_connection(&conn)?;
        let fts_ready = init_schema(&conn)?;
        Ok(Self {
            db_path,
            is_memory: false,
            writer: Mutex::new(conn),
            fts_ready: Arc::new(AtomicBool::new(fts_ready)),
        })
    }

    /// 打开内存 SQLite 数据库（供单元测试与 `--mock` 使用）。
    pub fn open_in_memory() -> AppResult<Self> {
        let conn = Connection::open_in_memory()?;
        configure_writer_connection(&conn)?;
        let fts_ready = init_schema(&conn)?;
        Ok(Self {
            db_path: PathBuf::from(":memory:"),
            is_memory: true,
            writer: Mutex::new(conn),
            fts_ready: Arc::new(AtomicBool::new(fts_ready)),
        })
    }

    /// 当前数据库文件路径。
    pub fn path(&self) -> &Path {
        &self.db_path
    }

    /// FTS5 索引是否已完成回填并就绪。
    pub fn is_fts_ready(&self) -> bool {
        self.fts_ready.load(Ordering::Acquire)
    }

    /// 获取只读/就绪原子标记克隆，便于状态观测。
    pub fn fts_ready_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.fts_ready)
    }

    /// 若老库尚未完成 FTS5 回填，则在事务中执行 `rebuild` 并落盘 `schema_meta` 标记。
    ///
    /// 返回 `Ok(true)` 表示本次实际执行了回填，`Ok(false)` 表示此前已就绪。
    pub fn rebuild_fts_if_needed(&self) -> AppResult<bool> {
        if self.is_fts_ready() {
            return Ok(false);
        }
        let mut conn = self
            .writer
            .lock()
            .expect("SQLite 写连接锁已被污染");
        let already: Option<String> = conn
            .query_row(
                "SELECT value FROM schema_meta WHERE key = ?1",
                [FTS_META_KEY],
                |r| r.get(0),
            )
            .optional()?;
        if already.as_deref() == Some("1") {
            self.fts_ready.store(true, Ordering::Release);
            return Ok(false);
        }

        let tx = conn.transaction()?;
        tx.execute("INSERT INTO messages_fts(messages_fts) VALUES('rebuild')", [])?;
        tx.execute(
            "INSERT OR REPLACE INTO schema_meta(key, value) VALUES (?1, '1')",
            [FTS_META_KEY],
        )?;
        tx.commit()?;
        self.fts_ready.store(true, Ordering::Release);
        tracing::info!("messages_fts (trigram) 历史数据回填完成");
        Ok(true)
    }

    /// 在写连接锁内执行闭包（适用于写库或内存库读取）。
    pub(crate) fn with_writer<F, R>(&self, f: F) -> AppResult<R>
    where
        F: FnOnce(&mut Connection) -> AppResult<R>,
    {
        let mut conn = self
            .writer
            .lock()
            .expect("SQLite 写连接锁已被污染");
        f(&mut conn)
    }

    /// 在独立只读连接上执行查询（文件库 WAL 并发不阻塞写；内存库自动复用写连接）。
    pub(crate) fn with_reader<F, R>(&self, f: F) -> AppResult<R>
    where
        F: FnOnce(&Connection) -> AppResult<R>,
    {
        if self.is_memory {
            let conn = self
                .writer
                .lock()
                .expect("SQLite 写连接锁已被污染");
            return f(&conn);
        }
        let conn = Connection::open_with_flags(
            &self.db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.execute_batch(
            "PRAGMA busy_timeout = 5000;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -8000;
             PRAGMA query_only = ON;",
        )?;
        f(&conn)
    }
}

fn configure_writer_connection(conn: &Connection) -> AppResult<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA busy_timeout = 5000;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -16000;",
    )?;
    Ok(())
}

/// 幂等建表、补齐老库缺失列、创建增量索引与 FTS5 触发器。
/// 返回 FTS5 索引是否已立即可用。
fn init_schema(conn: &Connection) -> AppResult<bool> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS messages (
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

        CREATE TABLE IF NOT EXISTS summaries (
            name TEXT NOT NULL,
            date TEXT NOT NULL,
            model TEXT,
            created_at TEXT NOT NULL,
            item_count INTEGER,
            text TEXT,
            PRIMARY KEY (name, date)
        );

        CREATE TABLE IF NOT EXISTS my_replies (
            key TEXT NOT NULL,
            uid TEXT NOT NULL,
            time TEXT NOT NULL,
            content TEXT,
            bar TEXT,
            code TEXT,
            post_id TEXT,
            post_title TEXT,
            post_user TEXT,
            post_user_id TEXT,
            to_user TEXT,
            to_user_id TEXT,
            to_text TEXT,
            link TEXT,
            saved_at TEXT NOT NULL,
            PRIMARY KEY (uid, key)
        );

        CREATE TABLE IF NOT EXISTS my_sync_meta (
            uid TEXT PRIMARY KEY,
            nickname TEXT,
            complete INTEGER NOT NULL DEFAULT 0,
            next_page INTEGER NOT NULL DEFAULT 1,
            last_sync TEXT,
            last_error TEXT
        );

        CREATE TABLE IF NOT EXISTS schema_meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );",
    )?;

    // 老库增量补列（兼容早期不含 quote_* / images 列的 messages.db）
    let existing_cols = {
        let mut stmt = conn.prepare("PRAGMA table_info(messages)")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
        let mut set = HashSet::new();
        for col in rows {
            set.insert(col?);
        }
        set
    };
    for col in ["quote_user", "quote_text", "images", "quote_images"] {
        if !existing_cols.contains(col) {
            conn.execute(&format!("ALTER TABLE messages ADD COLUMN {} TEXT", col), [])?;
        }
    }

    // 老库 my_replies 增量补列（记录被回复用户与帖主 UID，供跳转个人主页）
    let existing_my_cols = {
        let mut stmt = conn.prepare("PRAGMA table_info(my_replies)")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
        let mut set = HashSet::new();
        for col in rows {
            set.insert(col?);
        }
        set
    };
    for col in ["post_user_id", "to_user_id"] {
        if !existing_my_cols.contains(col) {
            conn.execute(
                &format!("ALTER TABLE my_replies ADD COLUMN {} TEXT", col),
                [],
            )?;
        }
    }

    // 增量索引与 FTS5 外部内容虚表及同步触发器
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_messages_time ON messages(time);
         CREATE INDEX IF NOT EXISTS idx_messages_time_key ON messages(time DESC, key DESC);
         CREATE INDEX IF NOT EXISTS idx_messages_name_time ON messages(name, time);
         CREATE INDEX IF NOT EXISTS idx_messages_name_time_key ON messages(name, time DESC, key DESC);
         CREATE INDEX IF NOT EXISTS idx_my_replies_time ON my_replies(uid, time);

         CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
             content,
             bar,
             name,
             quote_text,
             content='messages',
             content_rowid='rowid',
             tokenize='trigram'
         );

         CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
             INSERT INTO messages_fts(rowid, content, bar, name, quote_text)
             VALUES (
                 new.rowid,
                 COALESCE(new.content, ''),
                 COALESCE(new.bar, ''),
                 COALESCE(new.name, ''),
                 COALESCE(new.quote_text, '')
             );
         END;

         CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
             INSERT INTO messages_fts(messages_fts, rowid, content, bar, name, quote_text)
             VALUES (
                 'delete',
                 old.rowid,
                 COALESCE(old.content, ''),
                 COALESCE(old.bar, ''),
                 COALESCE(old.name, ''),
                 COALESCE(old.quote_text, '')
             );
         END;

         CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE ON messages BEGIN
             INSERT INTO messages_fts(messages_fts, rowid, content, bar, name, quote_text)
             VALUES (
                 'delete',
                 old.rowid,
                 COALESCE(old.content, ''),
                 COALESCE(old.bar, ''),
                 COALESCE(old.name, ''),
                 COALESCE(old.quote_text, '')
             );
             INSERT INTO messages_fts(rowid, content, bar, name, quote_text)
             VALUES (
                 new.rowid,
                 COALESCE(new.content, ''),
                 COALESCE(new.bar, ''),
                 COALESCE(new.name, ''),
                 COALESCE(new.quote_text, '')
             );
         END;",
    )?;

    let already: Option<String> = conn
        .query_row(
            "SELECT value FROM schema_meta WHERE key = ?1",
            [FTS_META_KEY],
            |r| r.get(0),
        )
        .optional()?;
    if already.as_deref() == Some("1") {
        return Ok(true);
    }

    // 全新空库无需等待回填，直接标记就绪
    let msg_count: i64 = conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))?;
    if msg_count == 0 {
        conn.execute(
            "INSERT OR REPLACE INTO schema_meta(key, value) VALUES (?1, '1')",
            [FTS_META_KEY],
        )?;
        return Ok(true);
    }

    Ok(false)
}
