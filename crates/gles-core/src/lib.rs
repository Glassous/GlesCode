pub mod cli;
pub mod i18n;
pub mod settings;
pub mod theme;
pub mod trust;

use std::path::{Path, PathBuf};

pub const APP_NAME: &str = "GlesCode";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 返回 `%LOCALAPPDATA%\GlesCode`（跨平台回退到系统本地数据目录）。
pub fn user_data_dir() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA")
        && !local.trim().is_empty()
    {
        return PathBuf::from(local).join(APP_NAME);
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(APP_NAME)
}

/// 格式化窗口标题，与原有 GlesCode 约定保持一致。
pub fn window_title(folder: Option<&Path>) -> String {
    let Some(folder) = folder else {
        return APP_NAME.to_string();
    };
    let clean = normalize_display_path(folder);
    if let Some(name) = Path::new(&clean).file_name().and_then(|s| s.to_str())
        && !name.is_empty()
    {
        return format!("{name} — {APP_NAME}");
    }
    format!("{clean} — {APP_NAME}")
}

/// 清理 Windows 扩展路径前缀 `\\?\` 以便在 UI 中展示。
pub fn normalize_display_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{stripped}")
    } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        s.into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_window_titles() {
        assert_eq!(window_title(None), "GlesCode");
        assert_eq!(
            window_title(Some(Path::new(r"D:\Projects\demo"))),
            "demo — GlesCode"
        );
        assert_eq!(
            window_title(Some(Path::new(r"\\?\D:\Projects\demo"))),
            "demo — GlesCode"
        );
    }
}
