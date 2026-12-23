//! 多显示器窗口几何记忆、越界保护、前置唤起与置顶控制。

use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewWindow};

use crate::models::SavedWindowState;

/// 主窗口标识。
pub const MAIN_WINDOW_LABEL: &str = "main";
/// 默认窗口宽度（逻辑像素）。
pub const DEFAULT_WIDTH: u32 = 1080;
/// 默认窗口高度（逻辑像素）。
pub const DEFAULT_HEIGHT: u32 = 760;
/// 允许恢复的最小窗口宽度。
pub const MIN_WINDOW_WIDTH: u32 = 420;
/// 允许恢复的最小窗口高度。
pub const MIN_WINDOW_HEIGHT: u32 = 520;
/// 窗口与任意显示器工作区所需的最小可见重叠宽度（物理像素）。
pub const MIN_VISIBLE_OVERLAP_W: i64 = 100;
/// 窗口与任意显示器工作区所需的最小可见重叠高度（物理像素）。
pub const MIN_VISIBLE_OVERLAP_H: i64 = 80;

/// 用于多屏可见性校验的物理像素矩形。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl MonitorRect {
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// 纯函数：校验目标窗口矩形是否与至少一个显示器工作区存在不少于 `100×80` 像素的重叠。
///
/// 用于处理副屏拔出、分辨率变化或坐标异常场景，防止窗口恢复到不可见区域。
pub fn is_rect_visible_on_monitors(rect: MonitorRect, monitors: &[MonitorRect]) -> bool {
    if rect.width == 0 || rect.height == 0 || monitors.is_empty() {
        return false;
    }

    let r_left = i64::from(rect.x);
    let r_top = i64::from(rect.y);
    let r_right = r_left + i64::from(rect.width);
    let r_bottom = r_top + i64::from(rect.height);

    monitors.iter().any(|m| {
        if m.width == 0 || m.height == 0 {
            return false;
        }
        let m_left = i64::from(m.x);
        let m_top = i64::from(m.y);
        let m_right = m_left + i64::from(m.width);
        let m_bottom = m_top + i64::from(m.height);

        let overlap_w = r_right.min(m_right) - r_left.max(m_left);
        let overlap_h = r_bottom.min(m_bottom) - r_top.max(m_top);

        overlap_w >= MIN_VISIBLE_OVERLAP_W && overlap_h >= MIN_VISIBLE_OVERLAP_H
    })
}

/// 启动时恢复多显示器窗口几何状态。
///
/// - 优先枚举当前已连接显示器的工作区，确认已保存矩形至少有 `100×80` 像素可见后恢复坐标、尺寸与最大化状态；
/// - 若无记录、尺寸非法或原副屏已拔出导致越界，则自动回退至主屏居中 `1080×760`。
/// - 返回 `true` 表示按已保存几何恢复，返回 `false` 表示触发了默认居中回退。
pub fn restore_window_geometry<R: Runtime>(
    window: &WebviewWindow<R>,
    saved_state: Option<&SavedWindowState>,
) -> bool {
    let monitors: Vec<MonitorRect> = window
        .available_monitors()
        .unwrap_or_default()
        .into_iter()
        .map(|m| {
            let area = m.work_area();
            MonitorRect::new(
                area.position.x,
                area.position.y,
                area.size.width,
                area.size.height,
            )
        })
        .collect();

    if let Some(st) = saved_state {
        if st.width >= MIN_WINDOW_WIDTH && st.height >= MIN_WINDOW_HEIGHT {
            let candidate = MonitorRect::new(st.x, st.y, st.width, st.height);
            if is_rect_visible_on_monitors(candidate, &monitors) {
                let _ = window.set_size(PhysicalSize::new(st.width, st.height));
                let _ = window.set_position(PhysicalPosition::new(st.x, st.y));
                if st.maximized {
                    let _ = window.maximize();
                }
                return true;
            }
        }
    }

    let _ = window.set_size(LogicalSize::new(
        f64::from(DEFAULT_WIDTH),
        f64::from(DEFAULT_HEIGHT),
    ));
    let _ = window.center();
    false
}

/// 唤起主窗口到前台：`show()` → `unminimize()` → `set_focus()`。
pub fn bring_to_front<R: Runtime>(app: &AppHandle<R>) -> bool {
    let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) else {
        return false;
    };
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
    true
}

/// 设置主窗口置顶状态。
pub fn apply_always_on_top<R: Runtime>(app: &AppHandle<R>, enabled: bool) -> Result<(), String> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or_else(|| "未找到主窗口".to_string())?;
    window
        .set_always_on_top(enabled)
        .map_err(|e| format!("设置窗口置顶失败: {e}"))
}

/// 应用界面整体缩放百分比（75..=150，底层调用 WebView 原生缩放）。
pub fn apply_ui_zoom<R: Runtime>(app: &AppHandle<R>, zoom_pct: u16) -> Result<(), String> {
    let clamped = zoom_pct.clamp(75, 150);
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or_else(|| "未找到主窗口".to_string())?;
    window
        .set_zoom(f64::from(clamped) / 100.0)
        .map_err(|e| format!("设置界面缩放失败: {e}"))
}

/// 采集当前窗口几何状态用于持久化。
///
/// 窗口处于最小化状态或尺寸无效时返回 `None`，避免覆盖有效的历史尺寸与位置。
pub fn capture_window_state<R: Runtime>(window: &WebviewWindow<R>) -> Option<SavedWindowState> {
    if window.is_minimized().unwrap_or(false) {
        return None;
    }

    let pos = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    if size.width < MIN_WINDOW_WIDTH || size.height < MIN_WINDOW_HEIGHT {
        return None;
    }

    let maximized = window.is_maximized().unwrap_or(false);
    let monitor_name = window
        .current_monitor()
        .ok()
        .flatten()
        .and_then(|m| m.name().cloned());

    Some(SavedWindowState {
        x: pos.x,
        y: pos.y,
        width: size.width,
        height: size.height,
        maximized,
        monitor_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_primary_and_secondary_monitor_visibility() {
        let monitors = vec![
            MonitorRect::new(0, 0, 1920, 1040),
            MonitorRect::new(1920, 0, 1080, 1880), // 右侧竖屏副屏
            MonitorRect::new(-1920, 0, 1920, 1040), // 左侧副屏（负坐标）
        ];

        assert!(is_rect_visible_on_monitors(
            MonitorRect::new(200, 100, 1080, 760),
            &monitors
        ));
        assert!(is_rect_visible_on_monitors(
            MonitorRect::new(2000, 120, 900, 1400),
            &monitors
        ));
        assert!(is_rect_visible_on_monitors(
            MonitorRect::new(-1600, 80, 1080, 760),
            &monitors
        ));
    }

    #[test]
    fn test_unplugged_monitor_out_of_bounds_rejected() {
        let primary_only = vec![MonitorRect::new(0, 0, 1920, 1040)];

        // 原右侧副屏已拔出
        assert!(!is_rect_visible_on_monitors(
            MonitorRect::new(2100, 100, 1080, 760),
            &primary_only
        ));
        // 原左侧副屏已拔出
        assert!(!is_rect_visible_on_monitors(
            MonitorRect::new(-1500, 100, 1080, 760),
            &primary_only
        ));
    }

    #[test]
    fn test_partial_overlap_threshold_100x80() {
        let monitors = vec![MonitorRect::new(0, 0, 1920, 1040)];

        // 恰好 100x80 重叠 → 允许恢复
        assert!(is_rect_visible_on_monitors(
            MonitorRect::new(1820, 960, 1080, 760),
            &monitors
        ));
        // 宽度仅 99 像素重叠 → 拒绝并回退
        assert!(!is_rect_visible_on_monitors(
            MonitorRect::new(1821, 960, 1080, 760),
            &monitors
        ));
        // 高度仅 79 像素重叠 → 拒绝并回退
        assert!(!is_rect_visible_on_monitors(
            MonitorRect::new(1820, 961, 1080, 760),
            &monitors
        ));
    }

    #[test]
    fn test_degenerate_inputs_rejected() {
        let monitors = vec![MonitorRect::new(0, 0, 1920, 1040)];
        assert!(!is_rect_visible_on_monitors(
            MonitorRect::new(100, 100, 0, 760),
            &monitors
        ));
        assert!(!is_rect_visible_on_monitors(
            MonitorRect::new(100, 100, 1080, 760),
            &[]
        ));
    }
}
