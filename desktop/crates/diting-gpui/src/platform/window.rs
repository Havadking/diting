//! 多显示器窗口几何校验、Win32 窗口置顶、托盘隐藏与前置唤起。

use diting_core::models::SavedWindowState;

pub const DEFAULT_WIDTH: f32 = 1080.0;
pub const DEFAULT_HEIGHT: f32 = 760.0;
pub const MIN_WINDOW_WIDTH: u32 = 420;
pub const MIN_WINDOW_HEIGHT: u32 = 520;
pub const MIN_VISIBLE_OVERLAP_W: i64 = 100;
pub const MIN_VISIBLE_OVERLAP_H: i64 = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl MonitorRect {
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self { x, y, width, height }
    }
}

/// 校验目标窗口矩形是否与至少一个显示器工作区存在不少于 `100×80` 像素重叠。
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

/// 枚举当前 Windows 所有显示器的工作区矩形。
#[cfg(windows)]
pub fn enumerate_monitors() -> Vec<MonitorRect> {
    use windows_sys::Win32::Foundation::{BOOL, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };

    unsafe extern "system" fn callback(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let out = &mut *(data as *mut Vec<MonitorRect>);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut info) != 0 {
            let r = info.rcWork;
            let w = (r.right - r.left).max(0) as u32;
            let h = (r.bottom - r.top).max(0) as u32;
            out.push(MonitorRect::new(r.left, r.top, w, h));
        }
        1
    }

    let mut monitors = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(callback),
            (&mut monitors as *mut Vec<MonitorRect>) as LPARAM,
        );
    }
    monitors
}

#[cfg(not(windows))]
pub fn enumerate_monitors() -> Vec<MonitorRect> {
    Vec::new()
}

/// 验证已保存窗口几何在当前多屏环境中是否可见。
pub fn validate_saved_window_state(saved: &SavedWindowState) -> bool {
    if saved.width < MIN_WINDOW_WIDTH || saved.height < MIN_WINDOW_HEIGHT {
        return false;
    }
    let monitors = enumerate_monitors();
    if monitors.is_empty() {
        return true;
    }
    is_rect_visible_on_monitors(
        MonitorRect::new(saved.x, saved.y, saved.width, saved.height),
        &monitors,
    )
}

/// 通过窗口标题定位本进程主窗口 HWND（Win32 辅助，用于置顶、托盘隐藏与唤起）。
#[cfg(windows)]
pub fn find_main_hwnd() -> Option<isize> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId,
    };

    struct SearchCtx {
        pid: u32,
        found: Option<isize>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut SearchCtx);
        let mut win_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut win_pid);
        if win_pid == ctx.pid {
            let mut buf = [0u16; 128];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len > 0 {
                let title = String::from_utf16_lossy(&buf[..len as usize]);
                if title.contains("谛听") {
                    ctx.found = Some(hwnd as isize);
                    return 0;
                }
            }
        }
        1
    }

    let mut ctx = SearchCtx {
        pid: std::process::id(),
        found: None,
    };
    unsafe {
        EnumWindows(Some(enum_proc), (&mut ctx as *mut SearchCtx) as LPARAM);
    }
    ctx.found
}

/// 设置或取消主窗口置顶。
#[cfg(windows)]
pub fn set_always_on_top(always_on_top: bool) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };

    if let Some(raw) = find_main_hwnd() {
        let hwnd = raw as HWND;
        let insert_after = if always_on_top {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        unsafe {
            SetWindowPos(
                hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

/// 隐藏主窗口到系统托盘。
#[cfg(windows)]
pub fn hide_to_tray() {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};

    if let Some(raw) = find_main_hwnd() {
        unsafe {
            ShowWindow(raw as HWND, SW_HIDE);
        }
    }
}

/// 从托盘或后台恢复并置前显示主窗口。
#[cfg(windows)]
pub fn bring_to_front() {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
    };

    if let Some(raw) = find_main_hwnd() {
        let hwnd = raw as HWND;
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else {
                ShowWindow(hwnd, SW_SHOW);
            }
            SetForegroundWindow(hwnd);
        }
    }
}

/// 为主窗口应用 EXE 内嵌的大/小图标（确保任务栏与 Alt+Tab 正确显示应用图标）。
#[cfg(windows)]
pub fn apply_window_icon() {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, LoadImageW, SendMessageW, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_SHARED,
        SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, WM_SETICON,
    };

    let Some(raw) = find_main_hwnd() else {
        return;
    };
    let hwnd = raw as HWND;

    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        // winresource 默认将主图标写入资源 ID 1
        let icon_res = 1usize as *const u16;
        let big_w = GetSystemMetrics(SM_CXICON).max(32);
        let big_h = GetSystemMetrics(SM_CYICON).max(32);
        let small_w = GetSystemMetrics(SM_CXSMICON).max(16);
        let small_h = GetSystemMetrics(SM_CYSMICON).max(16);

        let hicon_big = LoadImageW(hinstance, icon_res, IMAGE_ICON, big_w, big_h, LR_SHARED);
        if !hicon_big.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, hicon_big as isize);
        }

        let hicon_small = LoadImageW(hinstance, icon_res, IMAGE_ICON, small_w, small_h, LR_SHARED);
        if !hicon_small.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, hicon_small as isize);
        }
    }
}

#[cfg(not(windows))]
pub fn apply_window_icon() {}
#[cfg(not(windows))]
pub fn set_always_on_top(_always_on_top: bool) {}
#[cfg(not(windows))]
pub fn hide_to_tray() {}
#[cfg(not(windows))]
pub fn bring_to_front() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_monitor_overlap_guard() {
        let primary = MonitorRect::new(0, 0, 1920, 1080);
        assert!(is_rect_visible_on_monitors(
            MonitorRect::new(100, 100, 1080, 760),
            &[primary]
        ));
        assert!(!is_rect_visible_on_monitors(
            MonitorRect::new(2500, 100, 1080, 760),
            &[primary]
        ));
    }
}
