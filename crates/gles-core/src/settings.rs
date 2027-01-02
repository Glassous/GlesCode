use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::theme::ThemeMode;
use crate::user_data_dir;

/// 动效偏好设置：支持跟随系统、完整舒缓动效或减少动态效果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MotionPreference {
    #[default]
    System,
    Full,
    Reduced,
}

impl MotionPreference {
    pub fn is_reduced(self, system_reduced: bool) -> bool {
        match self {
            Self::System => system_reduced,
            Self::Full => false,
            Self::Reduced => true,
        }
    }
}

/// `.h` 头文件默认语言归属（支持在状态栏或设置页覆盖为 C 或 C++）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum HeaderLanguage {
    #[default]
    C,
    Cpp,
}

/// 单组语言的本机 LSP 服务配置（方案 A：默认未启用且命令留空，由用户显式配置后在受信任项目中按需启动）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct LspServerSettings {
    pub enabled: bool,
    pub command: String,
    pub args: Vec<String>,
}

pub const LSP_SERVER_GROUPS: &[(&str, &str)] = &[
    ("rust", "Rust"),
    ("python", "Python"),
    ("js_ts", "JavaScript / TypeScript"),
    ("c_cpp", "C / C++"),
];

pub fn default_lsp_servers() -> BTreeMap<String, LspServerSettings> {
    LSP_SERVER_GROUPS
        .iter()
        .map(|(k, _)| ((*k).to_string(), LspServerSettings::default()))
        .collect()
}

pub fn recommended_lsp_server(group: &str) -> (&'static str, &'static [&'static str]) {
    match group {
        "rust" => ("rust-analyzer", &[]),
        "python" => ("pyright-langserver", &["--stdio"]),
        "js_ts" => ("typescript-language-server", &["--stdio"]),
        "c_cpp" => ("clangd", &[]),
        _ => ("", &[]),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppSettings {
    pub theme_mode: ThemeMode,
    pub custom_theme_name: Option<String>,
    pub motion_preference: MotionPreference,
    pub smooth_scrolling: bool,
    pub editor_font_family: String,
    pub editor_font_size: f32,
    pub editor_line_height: f32,
    pub terminal_font_size: f32,
    pub terminal_shell: String,
    pub tab_size: usize,
    pub insert_spaces: bool,
    pub word_wrap: bool,
    pub indent_guides: bool,
    pub auto_indent: bool,
    pub auto_close_brackets: bool,
    pub match_brackets: bool,
    pub code_folding: bool,
    pub diff_side_by_side: bool,
    pub minimap_enabled: bool,
    pub workspace_trust_enabled: bool,
    pub header_language: HeaderLanguage,
    pub lsp_servers: BTreeMap<String, LspServerSettings>,
    pub window_width: f32,
    pub window_height: f32,
    pub sidebar_width: f32,
    /// Git 更改列表占分栏区域的高度比例，None 表示按内容自动布局。
    pub scm_changes_ratio: Option<f32>,
    pub panel_height: f32,
    pub terminal_list_width: f32,
    pub recent_folders: Vec<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::System,
            custom_theme_name: None,
            motion_preference: MotionPreference::System,
            smooth_scrolling: true,
            editor_font_family: "Consolas".to_string(),
            editor_font_size: 15.0,
            editor_line_height: 24.0,
            terminal_font_size: 14.0,
            terminal_shell: "powershell.exe".to_string(),
            tab_size: 4,
            insert_spaces: true,
            word_wrap: false,
            indent_guides: true,
            auto_indent: true,
            auto_close_brackets: true,
            match_brackets: true,
            code_folding: true,
            diff_side_by_side: true,
            minimap_enabled: true,
            workspace_trust_enabled: true,
            header_language: HeaderLanguage::C,
            lsp_servers: default_lsp_servers(),
            window_width: 1280.0,
            window_height: 820.0,
            sidebar_width: 260.0,
            scm_changes_ratio: None,
            panel_height: 240.0,
            terminal_list_width: 176.0,
            recent_folders: Vec::new(),
        }
    }
}

impl AppSettings {
    pub fn default_path() -> PathBuf {
        user_data_dir().join("settings.json")
    }

    pub fn load_from(path: &Path) -> Self {
        let mut settings = fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .unwrap_or_default();
        // 补齐新增语言的默认空槽位，确保设置页始终展示全部首批语言条目
        for (group, _) in LSP_SERVER_GROUPS {
            settings
                .lsp_servers
                .entry((*group).to_string())
                .or_default();
        }
        settings
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("创建配置目录失败: {}", parent.display()))?;
        }
        let body = serde_json::to_string_pretty(self)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, body).with_context(|| format!("写入临时配置失败: {}", tmp.display()))?;
        fs::rename(&tmp, path).with_context(|| format!("保存配置文件失败: {}", path.display()))?;
        Ok(())
    }

    pub fn push_recent_folder(&mut self, folder: &Path) {
        let norm = crate::normalize_display_path(folder);
        self.recent_folders
            .retain(|existing| !existing.eq_ignore_ascii_case(&norm));
        self.recent_folders.insert(0, norm);
        self.recent_folders.truncate(12);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn roundtrips_settings_and_recents() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = AppSettings {
            theme_mode: ThemeMode::Dark,
            editor_font_size: 16.0,
            scm_changes_ratio: Some(0.32),
            motion_preference: MotionPreference::Reduced,
            header_language: HeaderLanguage::Cpp,
            ..Default::default()
        };
        settings.push_recent_folder(Path::new(r"D:\Work\A"));
        settings.push_recent_folder(Path::new(r"D:\Work\B"));
        settings.push_recent_folder(Path::new(r"d:\work\a"));
        settings.save_to(&path).unwrap();

        let loaded = AppSettings::load_from(&path);
        assert_eq!(loaded.theme_mode, ThemeMode::Dark);
        assert_eq!(loaded.editor_font_size, 16.0);
        assert_eq!(loaded.scm_changes_ratio, Some(0.32));
        assert_eq!(loaded.motion_preference, MotionPreference::Reduced);
        assert_eq!(loaded.header_language, HeaderLanguage::Cpp);
        assert!(loaded.minimap_enabled);
        assert!(!loaded.lsp_servers["rust"].enabled);
        assert_eq!(loaded.recent_folders, vec![r"d:\work\a", r"D:\Work\B"]);
    }

    #[test]
    fn loads_legacy_settings_with_sensible_defaults() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, r#"{"theme_mode":"system","tab_size":2}"#).unwrap();
        let loaded = AppSettings::load_from(&path);
        assert_eq!(loaded.tab_size, 2);
        assert_eq!(loaded.scm_changes_ratio, None);
        assert!(loaded.minimap_enabled);
        assert!(loaded.indent_guides);
        assert!(loaded.code_folding);
        assert!(loaded.lsp_servers.contains_key("rust"));
        assert!(loaded.lsp_servers.contains_key("c_cpp"));
    }
}
