//! Windows 原生桌面平台集成层（托盘、WinRT Toast、开机自启、窗态与置顶）。

pub mod autostart;
pub mod notify;
pub mod tray;
pub mod window;

use diting_core::models::FocusItemPayload;

/// 平台回调向 GPUI 主循环投递的统一动作命令。
#[derive(Debug, Clone)]
pub enum PlatformCommand {
    ShowWindow,
    ToggleRunning,
    ToggleAlwaysOnTop,
    ToggleMute,
    ToggleAutostart,
    TestToast,
    FocusItem(FocusItemPayload),
    Quit,
}
