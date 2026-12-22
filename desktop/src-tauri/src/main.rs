// 发布模式下在 Windows 上隐藏额外控制台黑框
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    diting_desktop_lib::run();
}
