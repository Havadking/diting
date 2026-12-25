//! Windows 原生 WinRT Toast 通知与点击定位闭环。

use diting_core::models::FocusItemPayload;
use tokio::sync::mpsc::UnboundedSender;

use crate::platform::PlatformCommand;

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

/// 发送静默 WinRT Toast 通知（由引擎按关注等级播报提示音），点击通知后唤醒主窗口并定位条目。
#[cfg(windows)]
pub fn send_toast(
    title: &str,
    body: &str,
    focus: Option<FocusItemPayload>,
    cmd_tx: UnboundedSender<PlatformCommand>,
) -> Result<(), String> {
    use tauri_winrt_notification::{Duration, Toast};

    let clean_title = truncate_toast_body(title, 80);
    let clean_body = truncate_toast_body(body, MAX_TOAST_BODY_CHARS);

    let mut toast = Toast::new(Toast::POWERSHELL_APP_ID)
        .title(&clean_title)
        .duration(Duration::Short)
        .sound(None)
        .on_activated(move |_action| {
            let _ = cmd_tx.send(PlatformCommand::ShowWindow);
            if let Some(ref payload) = focus {
                let _ = cmd_tx.send(PlatformCommand::FocusItem(payload.clone()));
            }
            Ok(())
        });

    if !clean_body.is_empty() {
        toast = toast.text1(&clean_body);
    }

    toast
        .show()
        .map_err(|e| format!("发送 Windows 系统通知失败：{e}"))
}

#[cfg(not(windows))]
pub fn send_toast(
    title: &str,
    body: &str,
    _focus: Option<FocusItemPayload>,
    _cmd_tx: UnboundedSender<PlatformCommand>,
) -> Result<(), String> {
    tracing::info!(target: "notify", title = title, body = body, "非 Windows 平台跳过 WinRT Toast");
    Ok(())
}
