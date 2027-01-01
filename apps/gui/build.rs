fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=payload.zip");

    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "GlesCode");
        res.set("FileDescription", "GlesCode 纯 Rust 轻量代码编辑器");
        res.set("CompanyName", "GlesCode");
        res.set("LegalCopyright", "MIT License");
        if let Err(err) = res.compile() {
            println!("cargo:warning=嵌入 Windows PE 图标资源失败: {err}");
        }
    }
}
