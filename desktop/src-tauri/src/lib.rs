//! 谛听桌面端 Rust 后端装配入口。
//!
//! 负责命令行参数解析、便携数据目录初始化、`MonitorEngine` 与 `LanServerManager` 装配、
//! Tauri 2 插件/自定义图片协议/系统托盘/多屏窗口记忆/事件转发桥接。

pub mod commands;
pub mod config;
pub mod crawler;
pub mod db;
pub mod desktop;
pub mod engine;
pub mod error;
pub mod lan_server;
pub mod models;
pub mod paths;
pub mod state_file;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt as AutostartExt};
use tokio::sync::broadcast::error::RecvError;

use crate::desktop::tray::{TrayAction, TrayInitialState, TrayManager};
use crate::desktop::{notify, protocol, window};
use crate::engine::{EngineEvent, MonitorEngine};
use crate::lan_server::{LanServerManager, LanServerStatus};
use crate::models::{DesktopSettings, DesktopSettingsPatch};
use crate::paths::DataPaths;

/// 命令行启动参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliArgs {
    pub mock: bool,
    pub mock_interval: u64,
    pub data_dir: Option<PathBuf>,
}

impl Default for CliArgs {
    fn default() -> Self {
        Self {
            mock: false,
            mock_interval: 10,
            data_dir: None,
        }
    }
}

/// 解析 CLI 启动参数：`--mock`、`--mock-interval <N>`、`--data-dir <PATH>`。
pub fn parse_cli_args<I, S>(args: I) -> CliArgs
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut parsed = CliArgs::default();
    let mut iter = args.into_iter().skip(1);

    while let Some(arg) = iter.next() {
        let s = arg.as_ref();
        if s == "--mock" {
            parsed.mock = true;
        } else if s == "--mock-interval" {
            if let Some(val) = iter.next() {
                if let Ok(n) = val.as_ref().trim().parse::<u64>() {
                    parsed.mock_interval = n.max(1);
                }
            }
        } else if let Some(val) = s.strip_prefix("--mock-interval=") {
            if let Ok(n) = val.trim().parse::<u64>() {
                parsed.mock_interval = n.max(1);
            }
        } else if s == "--data-dir" {
            if let Some(val) = iter.next() {
                let v = val.as_ref().trim();
                if !v.is_empty() {
                    parsed.data_dir = Some(PathBuf::from(v));
                }
            }
        } else if let Some(val) = s.strip_prefix("--data-dir=") {
            let v = val.trim();
            if !v.is_empty() {
                parsed.data_dir = Some(PathBuf::from(v));
            }
        }
    }

    parsed
}

/// 挂载在 Tauri 全局状态中的应用上下文。
pub struct AppState {
    pub engine: MonitorEngine,
    pub lan_server: LanServerManager,
    pub mock_mode: bool,
    pub tray: Mutex<Option<TrayManager<tauri::Wry>>>,
    pub is_quitting: AtomicBool,
    pub unread_count: AtomicU32,
    pub geom_seq: AtomicU64,
}

impl AppState {
    pub fn new(engine: MonitorEngine, mock_mode: bool) -> Self {
        let default_lan_port = engine.desktop_settings().lan_port;
        Self {
            engine,
            lan_server: LanServerManager::new(default_lan_port),
            mock_mode,
            tray: Mutex::new(None),
            is_quitting: AtomicBool::new(false),
            unread_count: AtomicU32::new(0),
            geom_seq: AtomicU64::new(0),
        }
    }

    pub fn set_tray(&self, manager: TrayManager<tauri::Wry>) {
        if let Ok(mut guard) = self.tray.lock() {
            *guard = Some(manager);
        }
    }

    pub fn set_unread_count(&self, app: &AppHandle, count: u32) {
        self.unread_count.store(count, Ordering::Relaxed);
        self.refresh_tray_status(app, self.engine.is_running());
    }

    pub fn add_unread(&self, app: &AppHandle, delta: u32) {
        if delta == 0 {
            return;
        }
        self.unread_count.fetch_add(delta, Ordering::Relaxed);
        self.refresh_tray_status(app, self.engine.is_running());
    }

    /// 始终投递到主线程更新托盘图标与菜单，避免后台线程持 `tray` 锁时与主线程 `WindowEvent::Focused` 发生 AB-BA 死锁。
    pub fn refresh_tray_status(&self, app: &AppHandle, running: bool) {
        let app_c = app.clone();
        let _ = app.run_on_main_thread(move || {
            let st = app_c.state::<AppState>();
            let unread = st.unread_count.load(Ordering::Relaxed);
            if let Ok(guard) = st.tray.lock() {
                if let Some(ref tray) = *guard {
                    tray.update_status(running, unread);
                }
            };
        });
    }

    /// 始终投递到主线程同步托盘勾选状态，彻底杜绝跨线程调用 Win32 菜单 API 导致的界面假死。
    pub fn sync_tray_checks(&self, app: &AppHandle, settings: &DesktopSettings) {
        let always_on_top = settings.always_on_top;
        let muted = !settings.notify_enabled && !settings.sound_enabled;
        let autostart = settings.autostart;
        let app_c = app.clone();
        let _ = app.run_on_main_thread(move || {
            let st = app_c.state::<AppState>();
            if let Ok(guard) = st.tray.lock() {
                if let Some(ref tray) = *guard {
                    tray.sync_checks(always_on_top, muted, autostart);
                }
            };
        });
    }

    /// 同步 Windows 开机自启注册表项（`--mock` 模式下跳过真实写入，避免污染本机环境）。
    pub fn sync_autostart(&self, app: &AppHandle, enabled: bool) -> Result<(), String> {
        if self.mock_mode {
            return Ok(());
        }
        let mgr = app.autolaunch();
        if enabled {
            mgr.enable().map_err(|e| format!("启用开机自启失败：{e}"))
        } else if mgr.is_enabled().unwrap_or(false) {
            mgr.disable().map_err(|e| format!("关闭开机自启失败：{e}"))
        } else {
            Ok(())
        }
    }

    /// 动态启停内置局域网服务，并将 `lan_enabled` / `lan_port` 持久化并广播 `diting:desktop_changed`。
    pub async fn toggle_lan_server(
        &self,
        app: &AppHandle,
        enabled: bool,
        port: Option<u16>,
    ) -> Result<LanServerStatus, String> {
        let current_port = self.engine.desktop_settings().lan_port;
        let target_port = port.filter(|p| *p > 0).unwrap_or(current_port);
        let version = app.package_info().version.to_string();

        let status = if enabled {
            self.lan_server
                .start(target_port, self.engine.clone(), version)
                .await?
        } else {
            self.lan_server.stop().await
        };

        let _ = self.engine.update_desktop_settings(DesktopSettingsPatch {
            lan_enabled: Some(status.running),
            lan_port: Some(if enabled { status.port } else { target_port }),
            ..Default::default()
        });

        Ok(status)
    }

    /// 优雅退出应用：先停局域网服务与监控引擎/TTS、刷新脏 `state.json` 后结束进程。
    pub fn quit_app(&self, app: &AppHandle) {
        self.is_quitting.store(true, Ordering::SeqCst);
        self.lan_server.stop_nonblocking();
        self.engine.shutdown();
        app.exit(0);
    }

    /// 窗口移动/缩放后防抖 500ms 持久化几何状态到 `desktop-settings.json`。
    pub fn schedule_save_window_state(&self, app: AppHandle) {
        if self.mock_mode {
            return;
        }
        let seq = self.geom_seq.fetch_add(1, Ordering::SeqCst) + 1;
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let state = app.state::<AppState>();
            if state.geom_seq.load(Ordering::SeqCst) != seq {
                return;
            }
            if state.is_quitting.load(Ordering::SeqCst) {
                return;
            }
            let Some(win) = app.get_webview_window(window::MAIN_WINDOW_LABEL) else {
                return;
            };
            let Some(captured) = window::capture_window_state(&win) else {
                return;
            };
            let current = state.engine.desktop_settings();
            if current.window_state.as_ref() == Some(&captured) {
                return;
            }
            let _ = state.engine.update_desktop_settings(DesktopSettingsPatch {
                window_state: Some(Some(captured)),
                ..Default::default()
            });
        });
    }
}

/// 处理系统托盘菜单与左键点击触发的所有动作。
fn handle_tray_action(app: &AppHandle, action: TrayAction) {
    let state = app.state::<AppState>();
    match action {
        TrayAction::ShowWindow => {
            window::bring_to_front(app);
            state.set_unread_count(app, 0);
        }
        TrayAction::ToggleRunning => {
            if state.engine.is_running() {
                state.engine.stop();
            } else if let Err(e) = state.engine.start() {
                tracing::warn!("从托盘启动监控失败：{}", e);
            }
        }
        TrayAction::ToggleAlwaysOnTop => {
            let next = !state.engine.desktop_settings().always_on_top;
            if window::apply_always_on_top(app, next).is_ok()
                && state.engine.set_always_on_top_setting(next).is_ok()
            {
                let current = state.engine.desktop_settings();
                state.sync_tray_checks(app, &current);
            }
        }
        TrayAction::ToggleMute => {
            let cur = state.engine.desktop_settings();
            let currently_muted = !cur.notify_enabled && !cur.sound_enabled;
            let patch = if currently_muted {
                DesktopSettingsPatch {
                    notify_enabled: Some(true),
                    sound_enabled: Some(true),
                    ..Default::default()
                }
            } else {
                DesktopSettingsPatch {
                    notify_enabled: Some(false),
                    sound_enabled: Some(false),
                    ..Default::default()
                }
            };
            if let Ok(updated) = state.engine.update_desktop_settings(patch) {
                state.sync_tray_checks(app, &updated);
            }
        }
        TrayAction::ToggleAutostart => {
            let next = !state.engine.desktop_settings().autostart;
            match state.sync_autostart(app, next) {
                Ok(()) => {
                    let patch = DesktopSettingsPatch {
                        autostart: Some(next),
                        ..Default::default()
                    };
                    if let Ok(updated) = state.engine.update_desktop_settings(patch) {
                        state.sync_tray_checks(app, &updated);
                    }
                }
                Err(e) => {
                    tracing::warn!("托盘切换开机自启失败：{}", e);
                    let current = state.engine.desktop_settings();
                    state.sync_tray_checks(app, &current);
                }
            }
        }
        TrayAction::TestToast => {
            state.engine.test_toast();
        }
        TrayAction::Quit => {
            state.quit_app(app);
        }
    }
}

/// 启动 `MonitorEngine` 事件总线到 Tauri 前端事件、WinRT Toast 与系统托盘的桥接任务。
fn spawn_event_bridge(app: AppHandle, engine: MonitorEngine) {
    let mut rx = engine.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    let state = app.state::<AppState>();
                    match event {
                        EngineEvent::History(items) => {
                            let _ = app.emit("diting:history", &items);
                        }
                        EngineEvent::New(items) => {
                            let count = items.len() as u32;
                            let _ = app.emit("diting:new", &items);

                            let main_active = app
                                .get_webview_window(window::MAIN_WINDOW_LABEL)
                                .map(|w| {
                                    w.is_visible().unwrap_or(false)
                                        && w.is_focused().unwrap_or(false)
                                })
                                .unwrap_or(false);
                            if !main_active && count > 0 {
                                state.add_unread(&app, count);
                            }
                        }
                        EngineEvent::Status(status) => {
                            state.refresh_tray_status(&app, status.running);
                            let _ = app.emit("diting:status", &status);
                        }
                        EngineEvent::Market(market) => {
                            let _ = app.emit("diting:market", &market);
                        }
                        EngineEvent::Config(cfg) => {
                            let _ = app.emit("diting:config", &cfg);
                        }
                        EngineEvent::Cleared => {
                            let _ = app.emit("diting:cleared", serde_json::json!({}));
                        }
                        EngineEvent::DesktopChanged(settings) => {
                            state.sync_tray_checks(&app, &settings);
                            let _ = app.emit("diting:desktop_changed", &settings);
                        }
                        EngineEvent::MySync(sync_state) => {
                            let _ = app.emit("diting:my_sync", &sync_state);
                        }
                        EngineEvent::Toast { title, body, focus } => {
                            if state.engine.desktop_settings().notify_enabled {
                                if let Err(e) = notify::send_toast(&app, &title, &body, focus) {
                                    tracing::warn!("发送系统通知失败：{}", e);
                                }
                            }
                        }
                    }
                }
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!("事件转发队列滞后，跳过 {} 条旧事件", skipped);
                }
                Err(RecvError::Closed) => break,
            }
        }
    });
}

/// 启动谛听桌面应用。
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 初始化日志订阅器（可通过 RUST_LOG 环境变量调整日志级别）
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();

    let cli = parse_cli_args(std::env::args());
    let paths = DataPaths::resolve(cli.mock, cli.data_dir).expect("解析谛听数据目录失败");
    tracing::info!(
        "谛听启动：data_dir={}, mock={}, mock_interval={}s",
        paths.root.display(),
        cli.mock,
        cli.mock_interval
    );

    let engine = MonitorEngine::new(paths, cli.mock, cli.mock_interval)
        .expect("初始化谛听监控引擎失败");
    let protocol_engine = engine.clone();
    let setup_engine = engine.clone();
    let mock_mode = cli.mock;

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None,
        ));

    // 注册自定义异步图片协议 diting-img://（零外联本地缓存/代理拉取）
    let builder = protocol::register_image_protocol(builder, move |remote_url| {
        let eng = protocol_engine.clone();
        async move { eng.fetch_protocol_image(&remote_url).await }
    });

    builder
        .manage(AppState::new(engine, mock_mode))
        .invoke_handler(tauri::generate_handler![
            // M1 Commands
            commands::get_snapshot,
            commands::load_older,
            commands::search_messages,
            commands::get_item_by_key,
            commands::control_monitor,
            commands::probe_user,
            commands::manage_config,
            commands::get_desktop_settings,
            commands::update_desktop_settings,
            commands::set_always_on_top,
            commands::set_unread_badge,
            commands::open_external_url,
            commands::get_app_info,
            // M2 Commands
            commands::get_ai_settings,
            commands::save_ai_settings,
            commands::test_ai_connection,
            commands::get_ai_summary,
            commands::generate_ai_summary,
            commands::query_my_replies,
            commands::sync_my_replies,
            commands::toggle_lan_server,
        ])
        .setup(move |app| {
            let app_handle = app.handle().clone();
            let state = app.state::<AppState>();
            let desktop_cfg = setup_engine.desktop_settings();

            // 1. 恢复多显示器窗口几何与应用置顶（先恢复再显示，消除启动闪烁跳移）
            if let Some(main_win) = app.get_webview_window(window::MAIN_WINDOW_LABEL) {
                window::restore_window_geometry(&main_win, desktop_cfg.window_state.as_ref());
                let _ = window::apply_always_on_top(&app_handle, desktop_cfg.always_on_top);
                let _ = window::apply_ui_zoom(&app_handle, desktop_cfg.ui_zoom);

                if !desktop_cfg.start_minimized {
                    let _ = main_win.show();
                    let _ = main_win.set_focus();
                }

                // 绑定主窗口关闭拦截、获焦清未读、移动/缩放防抖持久化
                let win_handle = app_handle.clone();
                let win_ref = main_win.clone();
                main_win.on_window_event(move |event| match event {
                    WindowEvent::CloseRequested { api, .. } => {
                        let st = win_handle.state::<AppState>();
                        let quitting = st.is_quitting.load(Ordering::SeqCst);
                        if !quitting && st.engine.desktop_settings().close_to_tray {
                            api.prevent_close();
                            let _ = win_ref.hide();
                        } else {
                            st.is_quitting.store(true, Ordering::SeqCst);
                            st.lan_server.stop_nonblocking();
                            st.engine.shutdown();
                        }
                    }
                    WindowEvent::Focused(true) => {
                        if win_ref.is_visible().unwrap_or(false) {
                            let st = win_handle.state::<AppState>();
                            st.set_unread_count(&win_handle, 0);
                        }
                    }
                    WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                        let st = win_handle.state::<AppState>();
                        st.schedule_save_window_state(win_handle.clone());
                    }
                    _ => {}
                });
            }

            // 2. 启动期对齐开机自启状态（不阻断主流程）
            if !mock_mode {
                if let Err(e) = state.sync_autostart(&app_handle, desktop_cfg.autostart) {
                    tracing::warn!("启动同步开机自启状态失败：{}", e);
                }
            }

            // 3. 若配置开启了局域网副屏服务，后台异步拉起
            if desktop_cfg.lan_enabled {
                let lan_app = app_handle.clone();
                let lan_port = desktop_cfg.lan_port;
                tauri::async_runtime::spawn(async move {
                    let st = lan_app.state::<AppState>();
                    let ver = lan_app.package_info().version.to_string();
                    if let Err(e) = st
                        .lan_server
                        .start(lan_port, st.engine.clone(), ver)
                        .await
                    {
                        tracing::warn!("启动期拉起局域网服务失败：{}", e);
                    }
                });
            }

            // 4. 初始化系统托盘与 7 项右键菜单
            let tray_app = app_handle.clone();
            let initial_tray = TrayInitialState {
                running: false,
                always_on_top: desktop_cfg.always_on_top,
                muted: !desktop_cfg.notify_enabled && !desktop_cfg.sound_enabled,
                autostart: desktop_cfg.autostart,
            };
            match TrayManager::init(
                &app_handle,
                initial_tray,
                Arc::new(move |act| handle_tray_action(&tray_app, act)),
            ) {
                Ok(tray_mgr) => state.set_tray(tray_mgr),
                Err(e) => tracing::warn!("初始化系统托盘失败：{}", e),
            }

            // 5. 启动后端事件总线到前端/托盘/通知的桥接任务
            spawn_event_bridge(app_handle, setup_engine.clone());

            // 6. 默认自动启动监控轮询（未配置用户时优雅停留在引导状态）
            if let Err(e) = setup_engine.start() {
                tracing::info!("监控未自动启动：{}", e);
            }

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("启动谛听桌面端失败");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_cli_args() {
        let a = parse_cli_args(["diting.exe"]);
        assert_eq!(a, CliArgs::default());

        let b = parse_cli_args([
            "diting.exe",
            "--mock",
            "--mock-interval",
            "3",
            "--data-dir",
            "E:\\tmp\\diting",
        ]);
        assert!(b.mock);
        assert_eq!(b.mock_interval, 3);
        assert_eq!(b.data_dir, Some(PathBuf::from("E:\\tmp\\diting")));

        let c = parse_cli_args([
            "diting.exe",
            "--mock-interval=0",
            "--data-dir=C:\\custom",
        ]);
        assert!(!c.mock);
        assert_eq!(c.mock_interval, 1);
        assert_eq!(c.data_dir, Some(PathBuf::from("C:\\custom")));
    }
}
