//! 前端 UI 偏好持久化（替代原 WebView `localStorage`，落盘至 `<data_dir>/ui-prefs.json`）。

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::AppResult;

pub const UI_ZOOM_MIN: u16 = 75;
pub const UI_ZOOM_MAX: u16 = 150;
pub const UI_ZOOM_STEP: u16 = 5;

pub const UI_FONT_MIN: u16 = 11;
pub const UI_FONT_MAX: u16 = 20;
pub const UI_FONT_DEFAULT: u16 = 13;

pub const BODY_FONT_MIN: u16 = 12;
pub const BODY_FONT_MAX: u16 = 24;
pub const BODY_FONT_DEFAULT: u16 = 14;

/// 界面主题模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn next(self) -> Self {
        match self {
            ThemeMode::System => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
            ThemeMode::Dark => ThemeMode::System,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::System => "跟随系统",
            ThemeMode::Light => "浅色",
            ThemeMode::Dark => "深色",
        }
    }
}

/// 当前一级视图。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AppView {
    #[default]
    Feed,
    Summary,
    Mine,
}

/// 动态流筛选条件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct FeedFilter {
    pub user: Option<String>,
    pub group: Option<String>,
    pub kind_off: Vec<String>,
}

/// 持久化至 `ui-prefs.json` 的界面偏好集合。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    pub theme: ThemeMode,
    pub rail: bool,
    pub dense: bool,
    pub default_expanded: bool,
    pub show_market: bool,
    pub ui_zoom: u16,
    pub ui_font_size: u16,
    pub body_font_size: u16,
    pub view: AppView,
    pub filter: FeedFilter,
    pub group_fold: Vec<String>,
    pub collapsed_dates: BTreeMap<String, bool>,
    pub last_seen_key: Option<String>,
    pub divider_time: Option<String>,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            rail: false,
            dense: false,
            default_expanded: false,
            show_market: true,
            ui_zoom: 100,
            ui_font_size: UI_FONT_DEFAULT,
            body_font_size: BODY_FONT_DEFAULT,
            view: AppView::Feed,
            filter: FeedFilter::default(),
            group_fold: Vec::new(),
            collapsed_dates: BTreeMap::new(),
            last_seen_key: None,
            divider_time: None,
        }
    }
}

pub fn clamp_ui_zoom(pct: u16) -> u16 {
    pct.clamp(UI_ZOOM_MIN, UI_ZOOM_MAX)
}

pub fn clamp_ui_font_size(px: u16) -> u16 {
    if px == 0 {
        UI_FONT_DEFAULT
    } else {
        px.clamp(UI_FONT_MIN, UI_FONT_MAX)
    }
}

pub fn clamp_body_font_size(px: u16) -> u16 {
    if px == 0 {
        BODY_FONT_DEFAULT
    } else {
        px.clamp(BODY_FONT_MIN, BODY_FONT_MAX)
    }
}

/// 从磁盘加载 `ui-prefs.json`（文件不存在或损坏时安全回退默认值）。
pub fn load_ui_prefs(path: &Path) -> UiPrefs {
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(_) => return UiPrefs::default(),
    };
    let clean = raw.trim_start_matches('\u{feff}');
    let mut prefs = serde_json::from_str::<UiPrefs>(clean).unwrap_or_default();
    prefs.ui_zoom = clamp_ui_zoom(prefs.ui_zoom);
    prefs.ui_font_size = clamp_ui_font_size(prefs.ui_font_size);
    prefs.body_font_size = clamp_body_font_size(prefs.body_font_size);
    prefs
}

/// 原子写盘保存 `ui-prefs.json`。
pub fn save_ui_prefs(path: &Path, prefs: &UiPrefs) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut normalized = prefs.clone();
    normalized.ui_zoom = clamp_ui_zoom(normalized.ui_zoom);
    normalized.ui_font_size = clamp_ui_font_size(normalized.ui_font_size);
    normalized.body_font_size = clamp_body_font_size(normalized.body_font_size);
    let content = serde_json::to_string_pretty(&normalized)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, content)?;
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ui_prefs_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "diting_ui_prefs_test_{}",
            std::process::id()
        ));
        let path = dir.join("ui-prefs.json");
        let _ = std::fs::remove_dir_all(&dir);

        let mut prefs = UiPrefs::default();
        prefs.theme = ThemeMode::Dark;
        prefs.dense = true;
        prefs.ui_zoom = 125;
        prefs.ui_font_size = 15;
        prefs.body_font_size = 18;
        prefs.last_seen_key = Some("P123".to_string());
        prefs.collapsed_dates.insert("2026-12-25".to_string(), true);

        save_ui_prefs(&path, &prefs).expect("save ui prefs");
        let loaded = load_ui_prefs(&path);
        assert_eq!(loaded, prefs);

        // 校验越界截断与 0 回退默认值
        assert_eq!(clamp_ui_font_size(0), UI_FONT_DEFAULT);
        assert_eq!(clamp_ui_font_size(5), UI_FONT_MIN);
        assert_eq!(clamp_ui_font_size(99), UI_FONT_MAX);
        assert_eq!(clamp_body_font_size(0), BODY_FONT_DEFAULT);
        assert_eq!(clamp_body_font_size(5), BODY_FONT_MIN);
        assert_eq!(clamp_body_font_size(99), BODY_FONT_MAX);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
