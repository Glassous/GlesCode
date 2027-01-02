fn main() {
    println!("cargo:rerun-if-changed=../gui/assets/icon.ico");

    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../gui/assets/icon.ico");
        res.set("ProductName", "GlesCode");
        res.set("FileDescription", "GlesCode 安装与卸载程序");
        res.set("CompanyName", "GlesCode");
        res.set("LegalCopyright", "MIT License");
        if let Err(err) = res.compile() {
            println!("cargo:warning=嵌入安装器 Windows PE 图标资源失败: {err}");
        }
    }
}
