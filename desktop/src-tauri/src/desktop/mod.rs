//! Windows 桌面原生集成层。
//!
//! 负责系统托盘、多显示器窗口几何与置顶、WinRT Toast 点击回跳以及本地图片自定义协议。

pub mod notify;
pub mod protocol;
pub mod tray;
pub mod window;
