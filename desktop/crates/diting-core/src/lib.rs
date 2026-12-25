//! 谛听核心引擎（纯 Rust，零 UI/WebView 依赖）。
//!
//! 负责东方财富股吧/同花顺抓取、大盘行情、SQLite/FTS5 存储、本地图片缓存、
//! 监控轮询调度、AI 日报、我的评论同步、TTS 与零文件波形合成提示音。

pub mod config;
pub mod crawler;
pub mod db;
pub mod engine;
pub mod error;
pub mod models;
pub mod paths;
pub mod runtime;
pub mod state_file;
pub mod ui_prefs;
