//! 系统托盘管理（基于 `tray-icon` + `muda`）：常态/红点图标切换、Tooltip 与 7 项右键菜单。

use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tokio::sync::mpsc::UnboundedSender;
use tray_icon::menu::MenuId;
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::platform::PlatformCommand;

const MENU_SHOW: &str = "tray_show";
const MENU_TOGGLE_RUNNING: &str = "tray_toggle_running";
const MENU_ALWAYS_ON_TOP: &str = "tray_always_on_top";
const MENU_MUTE: &str = "tray_mute";
const MENU_AUTOSTART: &str = "tray_autostart";
const MENU_TEST_TOAST: &str = "tray_test_toast";
const MENU_QUIT: &str = "tray_quit";

const TRAY_ICON_NORMAL: &[u8] = include_bytes!("../../assets/icons/tray-normal.ico");
const TRAY_ICON_UNREAD: &[u8] = include_bytes!("../../assets/icons/tray-unread.ico");

#[derive(Debug, Clone, Copy, Default)]
pub struct TrayInitialState {
    pub running: bool,
    pub always_on_top: bool,
    pub muted: bool,
    pub autostart: bool,
}

pub struct TrayManager {
    tray: TrayIcon,
    icon_normal: Icon,
    icon_unread: Icon,
    toggle_running_item: MenuItem,
    always_on_top_item: CheckMenuItem,
    mute_item: CheckMenuItem,
    autostart_item: CheckMenuItem,
}

fn decode_ico(bytes: &[u8]) -> Result<Icon, String> {
    let img = image::load_from_memory(bytes)
        .map_err(|e| format!("解码托盘图标失败：{e}"))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h).map_err(|e| format!("构建托盘 Icon 失败：{e}"))
}

impl TrayManager {
    pub fn format_tooltip(running: bool, unread_count: u32) -> String {
        if unread_count > 0 {
            format!("谛听 · {unread_count} 条未读")
        } else if running {
            "谛听 · 运行中".to_string()
        } else {
            "谛听 · 已停止".to_string()
        }
    }

    pub fn init(
        initial: TrayInitialState,
        cmd_tx: UnboundedSender<PlatformCommand>,
    ) -> Result<Self, String> {
        let icon_normal = decode_ico(TRAY_ICON_NORMAL)?;
        let icon_unread = decode_ico(TRAY_ICON_UNREAD)?;

        let show_item = MenuItem::with_id(MENU_SHOW, "显示主窗口", true, None);
        let toggle_running_item = MenuItem::with_id(
            MENU_TOGGLE_RUNNING,
            if initial.running { "暂停监控" } else { "开始监控" },
            true,
            None,
        );
        let sep1 = PredefinedMenuItem::separator();
        let always_on_top_item =
            CheckMenuItem::with_id(MENU_ALWAYS_ON_TOP, "窗口置顶", true, initial.always_on_top, None);
        let mute_item = CheckMenuItem::with_id(MENU_MUTE, "全局静音", true, initial.muted, None);
        let autostart_item =
            CheckMenuItem::with_id(MENU_AUTOSTART, "开机自启", true, initial.autostart, None);
        let sep2 = PredefinedMenuItem::separator();
        let test_toast_item = MenuItem::with_id(MENU_TEST_TOAST, "发送测试通知", true, None);
        let sep3 = PredefinedMenuItem::separator();
        let quit_item = MenuItem::with_id(MENU_QUIT, "退出谛听", true, None);

        let menu = Menu::new();
        menu.append_items(&[
            &show_item,
            &toggle_running_item,
            &sep1,
            &always_on_top_item,
            &mute_item,
            &autostart_item,
            &sep2,
            &test_toast_item,
            &sep3,
            &quit_item,
        ])
        .map_err(|e| format!("构建托盘菜单失败：{e}"))?;

        let tooltip = Self::format_tooltip(initial.running, 0);
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(&tooltip)
            .with_icon(icon_normal.clone())
            .build()
            .map_err(|e| format!("创建系统托盘失败：{e}"))?;

        // 监听托盘图标左键点击
        let tx_click = cmd_tx.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = tx_click.send(PlatformCommand::ShowWindow);
            }
        }));

        // 监听托盘菜单点击
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            let id: &MenuId = event.id();
            let cmd = match id.as_ref() {
                MENU_SHOW => Some(PlatformCommand::ShowWindow),
                MENU_TOGGLE_RUNNING => Some(PlatformCommand::ToggleRunning),
                MENU_ALWAYS_ON_TOP => Some(PlatformCommand::ToggleAlwaysOnTop),
                MENU_MUTE => Some(PlatformCommand::ToggleMute),
                MENU_AUTOSTART => Some(PlatformCommand::ToggleAutostart),
                MENU_TEST_TOAST => Some(PlatformCommand::TestToast),
                MENU_QUIT => Some(PlatformCommand::Quit),
                _ => None,
            };
            if let Some(c) = cmd {
                let _ = cmd_tx.send(c);
            }
        })));

        Ok(Self {
            tray,
            icon_normal,
            icon_unread,
            toggle_running_item,
            always_on_top_item,
            mute_item,
            autostart_item,
        })
    }

    pub fn update_status(&self, running: bool, unread_count: u32) {
        self.toggle_running_item
            .set_text(if running { "暂停监控" } else { "开始监控" });
        let _ = self.tray.set_tooltip(Some(Self::format_tooltip(running, unread_count)));
        let icon = if unread_count > 0 {
            self.icon_unread.clone()
        } else {
            self.icon_normal.clone()
        };
        let _ = self.tray.set_icon(Some(icon));
    }

    pub fn update_checks(&self, always_on_top: bool, muted: bool, autostart: bool) {
        self.always_on_top_item.set_checked(always_on_top);
        self.mute_item.set_checked(muted);
        self.autostart_item.set_checked(autostart);
    }
}
