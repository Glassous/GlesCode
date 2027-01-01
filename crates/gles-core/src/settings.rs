use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::theme::ThemeMode;
use crate::user_data_dir;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppSettings {
    pub theme_mode: ThemeMode,
    pub custom_theme_name: Option<String>,
    pub editor_font_family: String,
    pub editor_font_size: f32,
    pub editor_line_height: f32,
    pub terminal_font_size: f32,
    pub terminal_shell: String,
    pub tab_size: usize,
    pub insert_spaces: bool,
    pub word_wrap: bool,
    pub diff_side_by_side: bool,
    pub minimap_enabled: bool,
    pub workspace_trust_enabled: bool,
    pub window_width: f32,
    pub window_height: f32,
    pub sidebar_width: f32,
    pub panel_height: f32,
    pub terminal_list_width: f32,
    pub recent_folders: Vec<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::System,
            custom_theme_name: None,
            editor_font_family: "Consolas".to_string(),
            editor_font_size: 15.0,
            editor_line_height: 24.0,
            terminal_font_size: 14.0,
            terminal_shell: "powershell.exe".to_string(),
            tab_size: 4,
            insert_spaces: true,
            word_wrap: false,
            diff_side_by_side: true,
            minimap_enabled: false,
            workspace_trust_enabled: true,
            window_width: 1280.0,
            window_height: 820.0,
            sidebar_width: 260.0,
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
        fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .unwrap_or_default()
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
            ..Default::default()
        };
        settings.push_recent_folder(Path::new(r"D:\Work\A"));
        settings.push_recent_folder(Path::new(r"D:\Work\B"));
        settings.push_recent_folder(Path::new(r"d:\work\a"));
        settings.save_to(&path).unwrap();

        let loaded = AppSettings::load_from(&path);
        assert_eq!(loaded.theme_mode, ThemeMode::Dark);
        assert_eq!(loaded.editor_font_size, 16.0);
        assert_eq!(loaded.recent_folders, vec![r"d:\work\a", r"D:\Work\B"]);
    }
}
