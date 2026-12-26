fn main() {
    println!("cargo:rerun-if-changed=assets/icons/icon.ico");
    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icons/icon.ico");
        res.set("ProductName", "谛听");
        res.set("FileDescription", "谛听桌面端");
        res.compile().expect("编译 Windows 图标资源失败");
    }
}
