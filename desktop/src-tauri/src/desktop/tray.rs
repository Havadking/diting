//! 系统托盘管理：图标状态切换、Tooltip 更新与右键菜单。

use std::sync::Arc;

use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Runtime};

/// 托盘唯一 ID。
pub const TRAY_ID: &str = "diting-tray";

const MENU_SHOW: &str = "tray_show";
const MENU_TOGGLE_RUNNING: &str = "tray_toggle_running";
const MENU_ALWAYS_ON_TOP: &str = "tray_always_on_top";
const MENU_MUTE: &str = "tray_mute";
const MENU_AUTOSTART: &str = "tray_autostart";
const MENU_TEST_TOAST: &str = "tray_test_toast";
const MENU_QUIT: &str = "tray_quit";

/// 编译期嵌入常态与未读红点 32×32 托盘图标，避免运行时路径依赖。
const TRAY_ICON_NORMAL: &[u8] = include_bytes!("../../icons/tray-normal.ico");
const TRAY_ICON_UNREAD: &[u8] = include_bytes!("../../icons/tray-unread.ico");

/// 托盘触发的动作枚举（经回调向引擎与命令层解耦分发）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ShowWindow,
    ToggleRunning,
    ToggleAlwaysOnTop,
    ToggleMute,
    ToggleAutostart,
    TestToast,
    Quit,
}

/// 初始化托盘菜单勾选与运行态所需的初始状态。
#[derive(Debug, Clone, Copy, Default)]
pub struct TrayInitialState {
    pub running: bool,
    pub always_on_top: bool,
    pub muted: bool,
    pub autostart: bool,
}

/// 系统托盘管理器，负责动态更新图标、Tooltip 与菜单项状态。
pub struct TrayManager<R: Runtime> {
    tray: TrayIcon<R>,
    toggle_running_item: MenuItem<R>,
    always_on_top_item: CheckMenuItem<R>,
    mute_item: CheckMenuItem<R>,
    autostart_item: CheckMenuItem<R>,
}

impl<R: Runtime> TrayManager<R> {
    /// 生成托盘悬停 Tooltip 文案。
    pub fn format_tooltip(running: bool, unread_count: u32) -> String {
        if unread_count > 0 {
            format!("谛听 · {unread_count} 条未读")
        } else if running {
            "谛听 · 运行中".to_string()
        } else {
            "谛听 · 已停止".to_string()
        }
    }

    /// 创建并注册常驻系统托盘图标与 7 项右键菜单。
    pub fn init(
        app: &AppHandle<R>,
        initial: TrayInitialState,
        on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
    ) -> Result<Self, String> {
        let show_item = MenuItem::with_id(app, MENU_SHOW, "显示主窗口", true, None::<&str>)
            .map_err(|e| format!("创建托盘菜单项失败: {e}"))?;
        let toggle_running_text = if initial.running {
            "暂停监控"
        } else {
            "开始监控"
        };
        let toggle_running_item = MenuItem::with_id(
            app,
            MENU_TOGGLE_RUNNING,
            toggle_running_text,
            true,
            None::<&str>,
        )
        .map_err(|e| format!("创建托盘菜单项失败: {e}"))?;

        let sep1 = PredefinedMenuItem::separator(app)
            .map_err(|e| format!("创建托盘分隔符失败: {e}"))?;

        let always_on_top_item = CheckMenuItem::with_id(
            app,
            MENU_ALWAYS_ON_TOP,
            "窗口置顶",
            true,
            initial.always_on_top,
            None::<&str>,
        )
        .map_err(|e| format!("创建托盘勾选菜单失败: {e}"))?;
        let mute_item = CheckMenuItem::with_id(
            app,
            MENU_MUTE,
            "静音提醒",
            true,
            initial.muted,
            None::<&str>,
        )
        .map_err(|e| format!("创建托盘勾选菜单失败: {e}"))?;
        let autostart_item = CheckMenuItem::with_id(
            app,
            MENU_AUTOSTART,
            "开机自启",
            true,
            initial.autostart,
            None::<&str>,
        )
        .map_err(|e| format!("创建托盘勾选菜单失败: {e}"))?;

        let sep2 = PredefinedMenuItem::separator(app)
            .map_err(|e| format!("创建托盘分隔符失败: {e}"))?;

        let test_toast_item =
            MenuItem::with_id(app, MENU_TEST_TOAST, "测试通知", true, None::<&str>)
                .map_err(|e| format!("创建托盘菜单项失败: {e}"))?;
        let quit_item = MenuItem::with_id(app, MENU_QUIT, "退出谛听", true, None::<&str>)
            .map_err(|e| format!("创建托盘菜单项失败: {e}"))?;

        let menu = Menu::with_items(
            app,
            &[
                &show_item,
                &toggle_running_item,
                &sep1,
                &always_on_top_item,
                &mute_item,
                &autostart_item,
                &sep2,
                &test_toast_item,
                &quit_item,
            ],
        )
        .map_err(|e| format!("构建托盘菜单失败: {e}"))?;

        let normal_icon = Image::from_bytes(TRAY_ICON_NORMAL)
            .map_err(|e| format!("解码常态托盘图标失败: {e}"))?;

        let menu_cb = Arc::clone(&on_action);
        let click_cb = Arc::clone(&on_action);

        let tray = TrayIconBuilder::with_id(TRAY_ID)
            .icon(normal_icon)
            .tooltip(Self::format_tooltip(initial.running, 0))
            .menu(&menu)
            .show_menu_on_left_click(false)
            .on_menu_event(move |_app, event| {
                let action = match event.id().as_ref() {
                    MENU_SHOW => Some(TrayAction::ShowWindow),
                    MENU_TOGGLE_RUNNING => Some(TrayAction::ToggleRunning),
                    MENU_ALWAYS_ON_TOP => Some(TrayAction::ToggleAlwaysOnTop),
                    MENU_MUTE => Some(TrayAction::ToggleMute),
                    MENU_AUTOSTART => Some(TrayAction::ToggleAutostart),
                    MENU_TEST_TOAST => Some(TrayAction::TestToast),
                    MENU_QUIT => Some(TrayAction::Quit),
                    _ => None,
                };
                if let Some(act) = action {
                    menu_cb(act);
                }
            })
            .on_tray_icon_event(move |_tray, event| match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
                | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => {
                    click_cb(TrayAction::ShowWindow);
                }
                _ => {}
            })
            .build(app)
            .map_err(|e| format!("初始化系统托盘失败: {e}"))?;

        Ok(Self {
            tray,
            toggle_running_item,
            always_on_top_item,
            mute_item,
            autostart_item,
        })
    }

    /// 根据监控运行状态与未读计数动态更新托盘图标、Tooltip 和启停菜单文案。
    pub fn update_status(&self, running: bool, unread_count: u32) {
        let text = if running { "暂停监控" } else { "开始监控" };
        let _ = self.toggle_running_item.set_text(text);

        let icon_bytes = if unread_count > 0 {
            TRAY_ICON_UNREAD
        } else {
            TRAY_ICON_NORMAL
        };
        if let Ok(icon) = Image::from_bytes(icon_bytes) {
            let _ = self.tray.set_icon(Some(icon));
        }
        let _ = self
            .tray
            .set_tooltip(Some(Self::format_tooltip(running, unread_count)));
    }

    /// 同步托盘菜单中三个勾选状态（与前端顶栏/设置抽屉双向一致）。
    pub fn sync_checks(&self, always_on_top: bool, muted: bool, autostart: bool) {
        let _ = self.always_on_top_item.set_checked(always_on_top);
        let _ = self.mute_item.set_checked(muted);
        let _ = self.autostart_item.set_checked(autostart);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_tooltip() {
        assert_eq!(TrayManager::<tauri::Wry>::format_tooltip(true, 0), "谛听 · 运行中");
        assert_eq!(TrayManager::<tauri::Wry>::format_tooltip(false, 0), "谛听 · 已停止");
        assert_eq!(TrayManager::<tauri::Wry>::format_tooltip(true, 3), "谛听 · 3 条未读");
        assert_eq!(TrayManager::<tauri::Wry>::format_tooltip(false, 12), "谛听 · 12 条未读");
    }

    #[test]
    fn test_embedded_tray_icons_valid() {
        assert!(Image::from_bytes(TRAY_ICON_NORMAL).is_ok());
        assert!(Image::from_bytes(TRAY_ICON_UNREAD).is_ok());
    }
}
