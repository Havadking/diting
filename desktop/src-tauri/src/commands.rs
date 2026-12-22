//! 暴露给前端的 M1 Tauri Commands。
//!
//! 所有命令参数名通过 `rename_all = "snake_case"` 与 `desktop/src/api/tauriTransport.ts`
//! 及 `docs/desktop-design.md` §6.1 严格 1:1 匹配。

use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;
use url::Url;

use crate::desktop::window;
use crate::models::{
    ActionResp, AppConfigPatch, AppInfoResp, DesktopSettings, DesktopSettingsPatch, GroupConfig,
    LoadOlderResp, ManageConfigReq, ManageConfigResp, ManageUserAdd, ManageUserPatch, MessageEntry,
    ProbeUserResp, SearchReq, SearchResp, SnapshotPayload, UserSource,
};
use crate::AppState;

/// 获取首屏快照（默认最近 300 条动态 + 状态 + 配置 + 桌面设置 + 大盘快照）。
#[tauri::command(rename_all = "snake_case")]
pub fn get_snapshot(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<SnapshotPayload, String> {
    Ok(state.engine.snapshot(limit.unwrap_or(300)))
}

/// 按 `(before, before_key)` 二元游标加载更早历史动态。
#[tauri::command(rename_all = "snake_case")]
pub fn load_older(
    state: State<'_, AppState>,
    before: String,
    before_key: Option<String>,
    limit: Option<usize>,
) -> Result<LoadOlderResp, String> {
    state
        .engine
        .load_older(&before, before_key.as_deref(), limit.unwrap_or(200))
        .map_err(String::from)
}

/// 全库全文检索（自动走 FTS5 trigram 或 1–2 字参数化 LIKE 降级）。
#[tauri::command(rename_all = "snake_case")]
pub fn search_messages(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
    user: Option<String>,
    date_from: Option<String>,
    date_to: Option<String>,
) -> Result<SearchResp, String> {
    let req = SearchReq {
        query,
        limit,
        user,
        date_from,
        date_to,
    };
    state.engine.search_messages(req).map_err(String::from)
}

/// 按主键精确读取单条动态（供点击通知时补载定位）。
#[tauri::command(rename_all = "snake_case")]
pub fn get_item_by_key(
    state: State<'_, AppState>,
    key: String,
) -> Result<Option<MessageEntry>, String> {
    state.engine.get_item_by_key(&key).map_err(String::from)
}

/// 控制监控引擎运行态与桌面工具动作。
#[tauri::command(rename_all = "snake_case")]
pub fn control_monitor(
    app: AppHandle,
    state: State<'_, AppState>,
    action: String,
    text: Option<String>,
    rate: Option<f64>,
    volume: Option<u8>,
) -> Result<ActionResp, String> {
    match action.as_str() {
        "start" => {
            state.engine.start().map_err(String::from)?;
            Ok(ActionResp {
                ok: true,
                error: None,
            })
        }
        "stop" => {
            state.engine.stop();
            Ok(ActionResp {
                ok: true,
                error: None,
            })
        }
        "clear" => {
            state.engine.clear();
            Ok(ActionResp {
                ok: true,
                error: None,
            })
        }
        "test_toast" => {
            state.engine.test_toast();
            Ok(ActionResp {
                ok: true,
                error: None,
            })
        }
        "test_tts" => {
            let ok = state.engine.test_tts(text, rate, volume);
            Ok(ActionResp {
                ok,
                error: if ok {
                    None
                } else {
                    Some("当前环境不可用或音量为 0".to_string())
                },
            })
        }
        "stop_tts" => {
            state.engine.stop_tts();
            Ok(ActionResp {
                ok: true,
                error: None,
            })
        }
        "quit" => {
            state.quit_app(&app);
            Ok(ActionResp {
                ok: true,
                error: None,
            })
        }
        other => Err(format!("不支持的控制动作：{other}")),
    }
}

/// 探测股吧/同花顺用户 UID 或主页/帖子链接，解析昵称。
#[tauri::command(rename_all = "snake_case")]
pub async fn probe_user(
    state: State<'_, AppState>,
    uid: String,
    source: UserSource,
) -> Result<ProbeUserResp, String> {
    state
        .engine
        .probe_user(&uid, source)
        .await
        .map_err(String::from)
}

/// 统一配置管理（支持 `add` / `delete` / `update_all`）。
#[tauri::command(rename_all = "snake_case")]
#[allow(clippy::too_many_arguments)]
pub fn manage_config(
    state: State<'_, AppState>,
    action: String,
    user: Option<ManageUserAdd>,
    uid: Option<String>,
    source: Option<UserSource>,
    users: Option<Vec<ManageUserPatch>>,
    groups: Option<Vec<GroupConfig>>,
    config: Option<AppConfigPatch>,
) -> Result<ManageConfigResp, String> {
    let req = ManageConfigReq {
        action,
        user,
        uid,
        source,
        users,
        groups,
        config,
    };
    state.engine.manage_config(req).map_err(String::from)
}

/// 读取当前桌面端专属配置。
#[tauri::command(rename_all = "snake_case")]
pub fn get_desktop_settings(state: State<'_, AppState>) -> Result<DesktopSettings, String> {
    Ok(state.engine.desktop_settings())
}

/// 局部更新桌面端专属配置，并立即生效窗口置顶、开机自启与托盘勾选状态。
#[tauri::command(rename_all = "snake_case")]
pub fn update_desktop_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    patch: DesktopSettingsPatch,
) -> Result<DesktopSettings, String> {
    let want_top = patch.always_on_top;
    let want_autostart = patch.autostart;

    if let Some(enabled) = want_autostart {
        state.sync_autostart(&app, enabled)?;
    }
    if let Some(enabled) = want_top {
        window::apply_always_on_top(&app, enabled)?;
    }

    let next = state
        .engine
        .update_desktop_settings(patch)
        .map_err(String::from)?;
    state.sync_tray_checks(&next);
    Ok(next)
}

/// 切换主窗口置顶状态并持久化同步托盘勾选态。
#[tauri::command(rename_all = "snake_case")]
pub fn set_always_on_top(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<bool, String> {
    window::apply_always_on_top(&app, enabled)?;
    let result = state
        .engine
        .set_always_on_top_setting(enabled)
        .map_err(String::from)?;
    let current = state.engine.desktop_settings();
    state.sync_tray_checks(&current);
    Ok(result)
}

/// 同步系统托盘未读计数徽标与 Tooltip。
#[tauri::command(rename_all = "snake_case")]
pub fn set_unread_badge(state: State<'_, AppState>, count: u32) -> Result<(), String> {
    state.set_unread_count(count);
    Ok(())
}

/// 安全校验并通过系统默认浏览器打开外部链接（仅放行 `http://` 与 `https://`）。
#[tauri::command(rename_all = "snake_case")]
pub fn open_external_url(app: AppHandle, url: String) -> Result<(), String> {
    let trimmed = url.trim();
    let parsed = Url::parse(trimmed).map_err(|_| "链接格式非法".to_string())?;
    match parsed.scheme() {
        "http" | "https" => app
            .opener()
            .open_url(trimmed, None::<&str>)
            .map_err(|e| format!("打开外部链接失败：{e}")),
        _ => Err("仅允许打开 http 或 https 外部链接".to_string()),
    }
}

/// 返回桌面端版本、数据目录与运行模式信息。
#[tauri::command(rename_all = "snake_case")]
pub fn get_app_info(app: AppHandle, state: State<'_, AppState>) -> Result<AppInfoResp, String> {
    let version = app.package_info().version.to_string();
    Ok(state.engine.app_info(&version))
}
