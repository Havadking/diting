//! 统一错误类型定义。
//!
//! 所有 Rust 内部模块统一返回 `AppResult<T>`，并在 Tauri Command 边界自动转换为中文错误文案。

use serde::Serialize;
use thiserror::Error;

/// 应用级统一错误类型。
#[derive(Debug, Error)]
pub enum AppError {
    #[error("文件读写失败：{0}")]
    Io(#[from] std::io::Error),

    #[error("JSON 解析或序列化失败：{0}")]
    Json(#[from] serde_json::Error),

    #[error("数据库操作失败：{0}")]
    Db(#[from] rusqlite::Error),

    #[error("网络请求失败：{0}")]
    Http(#[from] reqwest::Error),

    #[error("参数不合法：{0}")]
    InvalidInput(String),

    #[error("未找到目标资源：{0}")]
    NotFound(String),

    #[error("触发目标站点反爬验证：{0}")]
    AntiBot(String),

    #[error("抓取或解析失败：{0}")]
    Crawler(String),

    #[error("配置错误：{0}")]
    Config(String),

    #[error("内部错误：{0}")]
    Internal(String),
}

/// 统一结果别名。
pub type AppResult<T> = Result<T, AppError>;

impl From<AppError> for String {
    fn from(err: AppError) -> Self {
        err.to_string()
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}
