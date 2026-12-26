#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod cli;
mod platform;
mod theme;
mod ui;
mod utils;

use std::borrow::Cow;

use diting_core::config::load_desktop_settings;
use diting_core::engine::MonitorEngine;
use diting_core::models::{DesktopSettingsPatch, SavedWindowState};
use diting_core::paths::DataPaths;
use gpui_kit::assets::icon_assets;
use gpui_kit::component::TitleBar;
use gpui_kit::*;
use tokio::sync::mpsc;

icon_assets!(
    ExtraIcons,
    [
        ChartLine,
        Volume2,
        VolumeX,
        Pin,
        SlidersHorizontal,
        LayoutList,
        UnfoldVertical,
        Trash,
        X,
        ArrowUpRight,
        Reply,
        Image,
    ]
);

const BRAND_WORDMARK_SVG: &[u8] = include_bytes!("../assets/brand/diting-wordmark.svg");
const BRAND_SEAL_WEN_SVG: &[u8] = include_bytes!("../assets/brand/diting-seal-wen.svg");

/// 组合资产源：优先加载品牌矢量与顶栏/浮层额外选用的 Lucide 矢量图标，其余回落到 `gpui-kit` 默认组件图标包。
struct DitingAssets;

impl AssetSource for DitingAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            "brand/diting-wordmark.svg" => return Ok(Some(Cow::Borrowed(BRAND_WORDMARK_SVG))),
            "brand/diting-seal-wen.svg" => return Ok(Some(Cow::Borrowed(BRAND_SEAL_WEN_SVG))),
            _ => {}
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = gpui_kit::assets::Assets.list(path)?;
        for extra in ExtraIcons.list(path)? {
            if !items.contains(&extra) {
                items.push(extra);
            }
        }
        if path.is_empty() || path == "brand" {
            for brand_asset in ["brand/diting-wordmark.svg", "brand/diting-seal-wen.svg"] {
                let s = SharedString::from(brand_asset);
                if !items.contains(&s) {
                    items.push(s);
                }
            }
        }
        Ok(items)
    }
}

use crate::app::DitingApp;
use crate::cli::parse_cli_args;
use crate::platform::tray::{TrayInitialState, TrayManager};
use crate::platform::{autostart, window as win_platform, PlatformCommand};
use crate::theme::register_embedded_fonts;

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,diting_core=info,diting_gpui=info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

fn build_window_options(saved: Option<&SavedWindowState>, cx: &App) -> WindowOptions {
    let base = TitleBar::window_options();
    let display_size = cx
        .primary_display()
        .map(|d| d.bounds().size)
        .unwrap_or_else(|| size(px(1440.0), px(900.0)));
    let max_w = (f32::from(display_size.width) * 0.94).max(800.0);
    let max_h = (f32::from(display_size.height) * 0.92).max(600.0);

    let window_bounds = if let Some(st) = saved {
        // 兼容旧 Tauri 写入的物理像素：若尺寸超出当前主屏逻辑尺寸，则安全居中回退
        let fits_logical = (st.width as f32) <= max_w && (st.height as f32) <= max_h;
        if fits_logical && win_platform::validate_saved_window_state(st) {
            let b = Bounds::new(
                point(px(st.x as f32), px(st.y as f32)),
                size(px(st.width as f32), px(st.height as f32)),
            );
            Some(if st.maximized {
                WindowBounds::Maximized(b)
            } else {
                WindowBounds::Windowed(b)
            })
        } else {
            let w = win_platform::DEFAULT_WIDTH.min(max_w);
            let h = win_platform::DEFAULT_HEIGHT.min(max_h);
            Some(WindowBounds::centered(None, size(px(w), px(h)), cx))
        }
    } else {
        let w = win_platform::DEFAULT_WIDTH.min(max_w);
        let h = win_platform::DEFAULT_HEIGHT.min(max_h);
        Some(WindowBounds::centered(None, size(px(w), px(h)), cx))
    };

    WindowOptions {
        window_bounds,
        window_min_size: Some(size(
            px(win_platform::MIN_WINDOW_WIDTH as f32),
            px(win_platform::MIN_WINDOW_HEIGHT as f32),
        )),
        titlebar: Some(TitlebarOptions {
            title: Some("谛听".into()),
            ..TitleBar::title_bar_options()
        }),
        ..base
    }
}

fn main() {
    init_logging();

    // 1. 创建常驻多线程 Tokio 运行时并注入 diting-core
    let tokio_rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("diting-tokio")
        .build()
        .expect("初始化 Tokio 运行时失败");
    diting_core::runtime::init_tokio_handle(tokio_rt.handle().clone());

    // 2. 解析启动参数与便携数据目录
    let cli = parse_cli_args(std::env::args());
    let paths = DataPaths::resolve(cli.mock, cli.data_dir).expect("初始化数据目录失败");

    let initial_desktop =
        load_desktop_settings(&paths.desktop_settings_path()).unwrap_or_default();
    let saved_win = initial_desktop.window_state.clone();
    let autostart_now = autostart::is_enabled();

    // 3. 初始化核心引擎并自动启动监控
    let engine = MonitorEngine::new(paths.clone(), cli.mock, cli.mock_interval)
        .expect("初始化 MonitorEngine 失败");
    if let Err(err) = engine.start() {
        tracing::warn!("自动启动监控失败: {err}");
    }

    // 4. 初始化系统托盘与平台命令通道
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<PlatformCommand>();
    let tray = match TrayManager::init(
        TrayInitialState {
            running: true,
            always_on_top: initial_desktop.always_on_top,
            muted: !initial_desktop.sound_enabled,
            autostart: autostart_now,
        },
        cmd_tx.clone(),
    ) {
        Ok(t) => Some(t),
        Err(err) => {
            tracing::warn!("初始化系统托盘失败（降级为无托盘运行）: {err}");
            None
        }
    };

    // 5. 启动 GPUI 原生窗口主循环
    gpui_kit::application()
        .with_assets(DitingAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            register_embedded_fonts(cx);

            let options = build_window_options(saved_win.as_ref(), cx);
            let engine_for_win = engine.clone();
            let paths_for_win = paths.clone();
            let cmd_tx_for_win = cmd_tx.clone();
            let always_on_top = initial_desktop.always_on_top;
            let start_minimized = initial_desktop.start_minimized;

            gpui_kit::open_window(options, cx, move |window, cx| {
                // 应用 EXE 内嵌图标到主窗口与任务栏
                win_platform::apply_window_icon();
                // 若开启置顶则应用 Win32 HWND_TOPMOST
                if always_on_top {
                    win_platform::set_always_on_top(true);
                }
                if start_minimized {
                    win_platform::hide_to_tray();
                }

                // 拦截窗口关闭：按 close_to_tray 决定隐藏到托盘或保存窗态退出
                let engine_close = engine_for_win.clone();
                window.on_window_should_close(cx, move |window, _cx| {
                    let bounds = window.bounds();
                    let st = SavedWindowState {
                        x: f32::from(bounds.origin.x).round() as i32,
                        y: f32::from(bounds.origin.y).round() as i32,
                        width: f32::from(bounds.size.width).round().max(420.0) as u32,
                        height: f32::from(bounds.size.height).round().max(520.0) as u32,
                        maximized: window.is_maximized(),
                        monitor_name: None,
                    };
                    let _ = engine_close.update_desktop_settings(DesktopSettingsPatch {
                        window_state: Some(Some(st)),
                        ..Default::default()
                    });

                    if engine_close.desktop_settings().close_to_tray {
                        win_platform::hide_to_tray();
                        false
                    } else {
                        engine_close.shutdown();
                        true
                    }
                });

                cx.new(|cx| {
                    DitingApp::new(
                        engine_for_win,
                        paths_for_win,
                        tray,
                        cmd_tx_for_win,
                        cmd_rx,
                        window,
                        cx,
                    )
                })
            })
            .detach_and_log_err(cx);
        });

    drop(tokio_rt);
}

#[cfg(test)]
mod asset_tests {
    use super::DitingAssets;
    use gpui_kit::assets::IconName;
    use gpui_kit::AssetSource;

    #[test]
    fn all_topbar_and_popover_icons_resolve_non_empty() {
        let icons = [
            IconName::Search,
            IconName::Calendar,
            IconName::ChartLine,
            IconName::Volume2,
            IconName::VolumeX,
            IconName::Pin,
            IconName::SlidersHorizontal,
            IconName::Settings,
            IconName::LayoutList,
            IconName::UnfoldVertical,
            IconName::Trash,
            IconName::X,
            IconName::WindowMinimize,
            IconName::WindowMaximize,
            IconName::WindowRestore,
            IconName::WindowClose,
            IconName::Copy,
            IconName::ArrowUpRight,
            IconName::Reply,
            IconName::Image,
            IconName::ChevronRight,
            IconName::ChevronDown,
        ];
        for icon in icons {
            let path = icon.path();
            let loaded = DitingAssets
                .load(path.as_ref())
                .expect("asset load error")
                .unwrap_or_else(|| panic!("missing icon asset: {path}"));
            assert!(!loaded.is_empty(), "empty icon asset: {path}");
        }
        for brand_path in ["brand/diting-wordmark.svg", "brand/diting-seal-wen.svg"] {
            let loaded = DitingAssets
                .load(brand_path)
                .expect("brand asset load error")
                .unwrap_or_else(|| panic!("missing brand asset: {brand_path}"));
            assert!(!loaded.is_empty(), "empty brand asset: {brand_path}");
        }
    }
}
