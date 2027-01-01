use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZedGrammarEntry {
    pub repository: Option<String>,
    pub rev: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZedLanguageServerConfig {
    pub name: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub languages: Vec<String>,
}

/// 对齐 Zed 官方 `extension.toml` 格式的纯 Rust 清单结构。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZedExtensionManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub themes: Vec<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub grammars: BTreeMap<String, ZedGrammarEntry>,
    #[serde(default)]
    pub language_servers: BTreeMap<String, ZedLanguageServerConfig>,
}

fn default_schema_version() -> u32 {
    1
}

impl ZedExtensionManifest {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("读取 extension.toml 失败: {}", path.display()))?;
        toml::from_str(&raw)
            .with_context(|| format!("解析 extension.toml 失败: {}", path.display()))
    }
}
