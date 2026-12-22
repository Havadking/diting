//! Windows 原生 WinRT Toast 通知与点击定位闭环。
//!
//! 通知本身设为静默，由前端/引擎按关注等级统一播放提示音，避免双重叠加；
//! 点击通知后唤起主窗口到前台，并向前端发送 `diting:focus_item` 事件滚动展开高亮对应条目。

use tauri::{AppHandle, Emitter, Runtime};

use crate::desktop::window;
use crate::models::FocusItemPayload;

/// 点击通知后发送给前端的定位事件名。
pub const EVENT_FOCUS_ITEM: &str = "diting:focus_item";
/// 通知正文默认最大字符数。
pub const MAX_TOAST_BODY_CHARS: usize = 120;

/// 清洗并截断通知正文，折叠多余空白与换行。
pub fn truncate_toast_body(text: &str, max_chars: usize) -> String {
    let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if max_chars == 0 {
        return String::new();
    }
    let count = cleaned.chars().count();
    if count <= max_chars {
        cleaned
    } else {
        let prefix: String = cleaned.chars().take(max_chars).collect();
        format!("{prefix}…")
    }
}

/// 发送系统原生通知。
///
/// - Windows 10/11 下直接通过 `tauri-winrt-notification` 发送静默 WinRT Toast，
///   并绑定 `on_activated` 点击回调唤起主窗口且 emit `diting:focus_item`。
/// - 非 Windows 平台下记录日志作为无害降级。
#[cfg(windows)]
pub fn send_toast<R: Runtime>(
    app: &AppHandle<R>,
    title: &str,
    body: &str,
    focus: Option<FocusItemPayload>,
) -> Result<(), String> {
    use tauri_winrt_notification::{Duration, Toast};

    let clean_title = truncate_toast_body(title, 80);
    let clean_body = truncate_toast_body(body, MAX_TOAST_BODY_CHARS);
    let app_handle = app.clone();

    // 非 MSIX 绿色运行模式下，使用系统预注册的 PowerShell AppUserModelID 确保 Toast 可稳定弹出且 on_activated 回调生效
    let mut toast = Toast::new(Toast::POWERSHELL_APP_ID)
        .title(&clean_title)
        .duration(Duration::Short)
        // 静默通知：由应用自身按关注等级播放分级提示音，避免系统叮咚声叠加
        .sound(None)
        .on_activated(move |_action| {
            window::bring_to_front(&app_handle);
            if let Some(ref payload) = focus {
                let _ = app_handle.emit(EVENT_FOCUS_ITEM, payload);
            }
            Ok(())
        });

    if !clean_body.is_empty() {
        toast = toast.text1(&clean_body);
    }

    toast
        .show()
        .map_err(|e| format!("发送 Windows 系统通知失败: {e}"))
}

#[cfg(not(windows))]
pub fn send_toast<R: Runtime>(
    _app: &AppHandle<R>,
    title: &str,
    body: &str,
    _focus: Option<FocusItemPayload>,
) -> Result<(), String> {
    let clean_body = truncate_toast_body(body, MAX_TOAST_BODY_CHARS);
    tracing::info!(target: "notify", title = title, body = %clean_body, "非 Windows 平台跳过 WinRT Toast");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_truncate_toast_body() {
        assert_eq!(truncate_toast_body("  第一行\n\t第二行  ", 120), "第一行 第二行");
        assert_eq!(truncate_toast_body("一二三四五六", 4), "一二三四…");
        assert_eq!(truncate_toast_body("短文本", 10), "短文本");
        assert_eq!(truncate_toast_body("任意", 0), "");
    }
}
