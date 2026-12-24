//! 暴露给前端的 M1 + M2 Tauri Commands。
//!
//! 所有命令参数名通过 `rename_all = "snake_case"` 与 `desktop/src/api/tauriTransport.ts`
//! 及 `docs/desktop-design.md` §6.1 严格 1:1 匹配。

use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;
use url::Url;

use crate::desktop::window;
use crate::engine::my_sync::{MyRepliesQueryReq, MyRepliesResp, MySyncReq, MySyncResp};
use crate::engine::summary::{
    AiProfileInput, AiSettingsResp, GenerateSummaryReq, GenerateSummaryResp, GetSummaryResp,
    SaveAiSettingsReq, TestAiReq, TestAiResp,
};
use crate::lan_server::LanServerStatus;
use crate::models::{
    ActionResp, AppConfigPatch, AppInfoResp, DesktopSettings, DesktopSettingsPatch, GroupConfig,
    LoadOlderResp, ManageConfigReq, ManageConfigResp, ManageUserAdd, ManageUserPatch, MessageEntry,
    ProbeUserResp, SearchReq, SearchResp, SnapshotPayload, UserSource,
};
use crate::AppState;

// ---------- M1 Commands ----------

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
#[allow(clippy::too_many_arguments)]
pub async fn control_monitor(
    app: AppHandle,
    state: State<'_, AppState>,
    action: String,
    text: Option<String>,
    rate: Option<f64>,
    volume: Option<u8>,
    voice: Option<String>,
    provider: Option<String>,
    api_key: Option<String>,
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
        "test_tts" => match state
            .engine
            .test_tts(text, rate, volume, voice, provider, api_key)
            .await
        {
            Ok(()) => Ok(ActionResp {
                ok: true,
                error: None,
            }),
            Err(err) => Ok(ActionResp {
                ok: false,
                error: Some(err),
            }),
        },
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
    let want_zoom = patch.ui_zoom;

    if let Some(enabled) = want_autostart {
        state.sync_autostart(&app, enabled)?;
    }
    if let Some(enabled) = want_top {
        window::apply_always_on_top(&app, enabled)?;
    }
    if let Some(zoom_pct) = want_zoom {
        window::apply_ui_zoom(&app, zoom_pct)?;
    }

    let next = state
        .engine
        .update_desktop_settings(patch)
        .map_err(String::from)?;
    state.sync_tray_checks(&app, &next);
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
    state.sync_tray_checks(&app, &current);
    Ok(result)
}

/// 同步系统托盘未读计数徽标与 Tooltip。
#[tauri::command(rename_all = "snake_case")]
pub fn set_unread_badge(
    app: AppHandle,
    state: State<'_, AppState>,
    count: u32,
) -> Result<(), String> {
    state.set_unread_count(&app, count);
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

/// 返回桌面端版本、数据目录、运行模式及实时局域网访问地址。
#[tauri::command(rename_all = "snake_case")]
pub fn get_app_info(app: AppHandle, state: State<'_, AppState>) -> Result<AppInfoResp, String> {
    let version = app.package_info().version.to_string();
    let mut info = state.engine.app_info(&version);
    info.lan_urls = state.lan_server.status().urls;
    Ok(info)
}

// ---------- M2 Commands（AI 日报 + 我的评论 + 局域网服务）----------

/// 读取脱敏后的 AI 日报接口配置（绝不返回明文 `api_key`）。
#[tauri::command(rename_all = "snake_case")]
pub fn get_ai_settings(state: State<'_, AppState>) -> Result<AiSettingsResp, String> {
    state.engine.get_ai_settings().map_err(String::from)
}

/// 保存 AI 日报接口配置（未填 `api_key` 的 profile 自动保留原有密钥）。
#[tauri::command(rename_all = "snake_case")]
pub fn save_ai_settings(
    state: State<'_, AppState>,
    active: String,
    prompt: String,
    profiles: Vec<AiProfileInput>,
) -> Result<AiSettingsResp, String> {
    let req = SaveAiSettingsReq {
        active,
        prompt,
        profiles,
    };
    state.engine.save_ai_settings(req).map_err(String::from)
}

/// 测试 OpenAI 兼容接口连通性。
#[tauri::command(rename_all = "snake_case")]
pub async fn test_ai_connection(
    state: State<'_, AppState>,
    profile: AiProfileInput,
) -> Result<TestAiResp, String> {
    state
        .engine
        .test_ai_connection(TestAiReq { profile })
        .await
        .map_err(String::from)
}

/// 查询某博主某日已缓存的 AI 日报与当日动态统计。
#[tauri::command(rename_all = "snake_case")]
pub fn get_ai_summary(
    state: State<'_, AppState>,
    name: String,
    date: String,
) -> Result<GetSummaryResp, String> {
    state
        .engine
        .get_ai_summary(&name, &date)
        .map_err(String::from)
}

/// 生成或强制重新生成某博主某日的 AI 日报。
#[tauri::command(rename_all = "snake_case")]
pub async fn generate_ai_summary(
    state: State<'_, AppState>,
    name: String,
    date: String,
    force: Option<bool>,
) -> Result<GenerateSummaryResp, String> {
    let req = GenerateSummaryReq {
        name,
        date,
        force: force.unwrap_or(false),
    };
    state
        .engine
        .generate_ai_summary(req)
        .await
        .map_err(String::from)
}

/// 分页查询本地「我的评论」历史数据。
#[tauri::command(rename_all = "snake_case")]
pub fn query_my_replies(
    state: State<'_, AppState>,
    q: Option<String>,
    to: Option<String>,
    before: Option<String>,
    before_key: Option<String>,
    limit: Option<usize>,
) -> Result<MyRepliesResp, String> {
    let req = MyRepliesQueryReq {
        q,
        to,
        before,
        before_key,
        limit,
    };
    state.engine.query_my_replies(req).map_err(String::from)
}

/// 触发「我的评论」增量/全量同步、更换 UID 或取消同步。
#[tauri::command(rename_all = "snake_case")]
pub async fn sync_my_replies(
    state: State<'_, AppState>,
    uid: Option<String>,
    full: Option<bool>,
    cancel: Option<bool>,
) -> Result<MySyncResp, String> {
    let req = MySyncReq { uid, full, cancel };
    state.engine.sync_my_replies(req).map_err(String::from)
}

/// 动态启停内置局域网副屏服务，并持久化 `lan_enabled` / `lan_port` 且广播 `diting:desktop_changed`。
#[tauri::command(rename_all = "snake_case")]
pub async fn toggle_lan_server(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
    port: Option<u16>,
) -> Result<LanServerStatus, String> {
    state.toggle_lan_server(&app, enabled, port).await
}
