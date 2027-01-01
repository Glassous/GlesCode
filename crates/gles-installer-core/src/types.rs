use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const APP_NAME: &str = "GlesCode";
pub const PROG_ID: &str = "GlesCode.File";
pub const UNINSTALL_KEY_REL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\GlesCode";
pub const APP_PATHS_KEY_REL: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\GlesCode.exe";
pub const PROG_ID_KEY_REL: &str = r"Software\Classes\GlesCode.File";
pub const APP_CLASS_KEY_REL: &str = r"Software\Classes\Applications\GlesCode.exe";
pub const DIR_SHELL_KEY_REL: &str = r"Software\Classes\Directory\shell\GlesCode";
pub const DIR_BG_SHELL_KEY_REL: &str = r"Software\Classes\Directory\Background\shell\GlesCode";
pub const ENVIRONMENT_REL: &str = "Environment";
pub const APP_USER_DATA_NAME: &str = "GlesCode";

pub const CODE_EXTENSIONS: &[&str] = &[
    ".txt", ".md", ".markdown", ".json", ".jsonc", ".js", ".mjs", ".cjs", ".jsx", ".ts", ".tsx",
    ".css", ".scss", ".html", ".htm", ".xml", ".yaml", ".yml", ".toml", ".ini", ".py", ".go",
    ".rs", ".c", ".h", ".cpp", ".hpp", ".cs", ".java", ".sh", ".ps1", ".bat", ".sql", ".vue",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    pub dir: String,
    pub add_to_path: bool,
    pub context_menu: bool,
    pub file_assoc: bool,
    pub desktop_shortcut: bool,
}

impl Options {
    pub fn defaults_for(dir: String) -> Self {
        Self {
            dir,
            add_to_path: true,
            context_menu: true,
            file_assoc: true,
            desktop_shortcut: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Progress {
    pub percent: u8,
    pub step: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub version: String,
    pub install_dir: String,
    pub options: Options,
    pub files: Vec<String>,
    pub extensions_added: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct UninstallOptions {
    pub delete_user_data: bool,
}

/// 集中管理注册表根、用户数据与快捷方式位置，便于测试注入隔离环境。
#[derive(Debug, Clone)]
pub struct System {
    pub reg_base: String,
    pub local_app_data: PathBuf,
    pub app_data: PathBuf,
    pub desktop_dir: Option<PathBuf>,
    pub skip_broadcast: bool,
}

impl System {
    pub fn default_system() -> Self {
        let local = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| {
            std::env::var("USERPROFILE")
                .map(|h| format!(r"{h}\AppData\Local"))
                .unwrap_or_default()
        });
        let roaming = std::env::var("APPDATA").unwrap_or_else(|_| {
            std::env::var("USERPROFILE")
                .map(|h| format!(r"{h}\AppData\Roaming"))
                .unwrap_or_default()
        });
        Self {
            reg_base: String::new(),
            local_app_data: PathBuf::from(local),
            app_data: PathBuf::from(roaming),
            desktop_dir: None,
            skip_broadcast: false,
        }
    }

    pub fn reg_path(&self, rel: &str) -> String {
        let base = self.reg_base.trim_matches('\\');
        let rel = rel.trim_matches('\\');
        if base.is_empty() {
            rel.to_string()
        } else if rel.is_empty() {
            base.to_string()
        } else {
            format!(r"{base}\{rel}")
        }
    }

    pub fn user_data_dir(&self) -> PathBuf {
        self.local_app_data.join(APP_USER_DATA_NAME)
    }

    pub fn manifest_path(&self) -> PathBuf {
        self.user_data_dir().join("install.json")
    }

    pub fn start_menu_dir(&self) -> PathBuf {
        self.app_data
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join(APP_NAME)
    }
}

pub fn default_install_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| {
        std::env::var("USERPROFILE")
            .map(|h| format!(r"{h}\AppData\Local"))
            .unwrap_or_else(|_| r"C:\Users\Default\AppData\Local".to_string())
    });
    PathBuf::from(base).join("Programs").join(APP_NAME)
}

pub fn clean_path_str(p: &Path) -> String {
    let s = p.to_string_lossy();
    let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
    stripped.replace('/', "\\")
}
