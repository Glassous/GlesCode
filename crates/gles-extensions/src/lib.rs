pub mod manifest;
pub mod registry;
pub mod wasm_host;

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use gles_core::theme::{GlesPalette, Rgb};
use serde::Deserialize;

pub use manifest::{ZedExtensionManifest, ZedLanguageServerConfig};
pub use registry::{RegistryExtension, search_zed_registry};
pub use wasm_host::{WasmExtensionRuntime, WasmModuleSummary};

#[derive(Debug, Clone)]
pub struct InstalledExtension {
    pub manifest: ZedExtensionManifest,
    pub install_dir: PathBuf,
    pub enabled: bool,
    pub has_wasm: bool,
    pub theme_files: Vec<PathBuf>,
    pub grammar_names: Vec<String>,
}

pub struct ExtensionManager {
    root_dir: PathBuf,
}

impl ExtensionManager {
    pub fn default_root() -> PathBuf {
        gles_core::user_data_dir().join("extensions")
    }

    pub fn new(root_dir: PathBuf) -> Self {
        Self { root_dir }
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    pub fn list_installed(&self) -> Vec<InstalledExtension> {
        let Ok(entries) = fs::read_dir(&self.root_dir) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            if let Ok(ext) = load_installed_dir(&path) {
                out.push(ext);
            }
        }
        out.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
        out
    }

    /// 从本地目录安装 Zed 扩展（复制包含 `extension.toml`、主题、语法和可选 `extension.wasm` 的目录）。
    pub fn install_from_dir(&self, source_dir: &Path) -> Result<InstalledExtension> {
        let manifest_path = source_dir.join("extension.toml");
        if !manifest_path.is_file() {
            bail!(
                "所选目录不是有效的 Zed 扩展（缺少 extension.toml）：{}",
                source_dir.display()
            );
        }
        let manifest = ZedExtensionManifest::load(&manifest_path)?;
        validate_extension_id(&manifest.id)?;

        // 若含 WASM 模块，安装前先用 wasmtime 校验字节码合法性。
        let wasm_src = source_dir.join("extension.wasm");
        if wasm_src.is_file() {
            let bytes = fs::read(&wasm_src)?;
            WasmExtensionRuntime::new()?.inspect_module(&bytes)?;
        }

        fs::create_dir_all(&self.root_dir)?;
        let target = self.root_dir.join(&manifest.id);
        if target.exists() {
            fs::remove_dir_all(&target)?;
        }
        copy_dir_recursive(source_dir, &target)?;
        load_installed_dir(&target)
    }

    /// 从本地 `.zip` / `.tar.gz` 扩展包安全解压安装 Zed 扩展（防路径穿越）。
    pub fn install_from_zip_bytes(&self, archive_bytes: &[u8]) -> Result<InstalledExtension> {
        let cursor = std::io::Cursor::new(archive_bytes);
        let mut archive = zip::ZipArchive::new(cursor).context("无法解析扩展压缩包")?;
        let staging = self
            .root_dir
            .join(format!(".staging-{}", uuid_suffix()));
        fs::create_dir_all(&staging)?;

        let result = (|| -> Result<InstalledExtension> {
            for i in 0..archive.len() {
                let mut file = archive.by_index(i)?;
                let Some(rel) = file.enclosed_name() else {
                    let raw_name = file.name().map(|s| s.into_owned()).unwrap_or_else(|_| "<invalid>".to_string());
                    bail!("扩展包包含不安全路径: {raw_name}");
                };
                let dest = staging.join(rel);
                if file.is_dir() {
                    fs::create_dir_all(&dest)?;
                } else {
                    if let Some(parent) = dest.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    let mut out = fs::File::create(&dest)?;
                    std::io::copy(&mut file, &mut out)?;
                }
            }
            let ext_root = find_extension_root(&staging)
                .context("扩展压缩包中未找到 extension.toml")?;
            self.install_from_dir(&ext_root)
        })();

        let _ = fs::remove_dir_all(&staging);
        result
    }

    pub fn uninstall(&self, id: &str) -> Result<()> {
        validate_extension_id(id)?;
        let target = self.root_dir.join(id);
        if target.is_dir() {
            fs::remove_dir_all(&target)?;
        }
        Ok(())
    }

    /// 扫描所有已启用 Zed 扩展提供的主题文件，转换为 GlesCode 色板。
    pub fn load_installed_themes(&self) -> Vec<GlesPalette> {
        let mut palettes = Vec::new();
        for ext in self.list_installed() {
            if !ext.enabled {
                continue;
            }
            for theme_path in ext.theme_files {
                if let Ok(parsed) = parse_zed_theme_file(&theme_path) {
                    palettes.extend(parsed);
                }
            }
        }
        palettes
    }
}

fn load_installed_dir(dir: &Path) -> Result<InstalledExtension> {
    let manifest = ZedExtensionManifest::load(&dir.join("extension.toml"))?;
    let enabled = !dir.join(".disabled").exists();
    let has_wasm = dir.join("extension.wasm").is_file();
    let mut theme_files = Vec::new();
    let themes_dir = dir.join("themes");
    if themes_dir.is_dir()
        && let Ok(entries) = fs::read_dir(&themes_dir)
    {
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|ext| ext == "json") {
                theme_files.push(p);
            }
        }
    }
    let grammar_names = manifest.grammars.keys().cloned().collect();
    Ok(InstalledExtension {
        manifest,
        install_dir: dir.to_path_buf(),
        enabled,
        has_wasm,
        theme_files,
        grammar_names,
    })
}

fn validate_extension_id(id: &str) -> Result<()> {
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("无效的扩展 ID：{id}");
    }
    Ok(())
}

fn find_extension_root(dir: &Path) -> Option<PathBuf> {
    if dir.join("extension.toml").is_file() {
        return Some(dir.to_path_buf());
    }
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        if p.is_dir() && p.join("extension.toml").is_file() {
            return Some(p);
        }
    }
    None
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if ty.is_file() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

fn uuid_suffix() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{ns}")
}

#[derive(Debug, Deserialize)]
struct ZedThemeFamily {
    themes: Vec<ZedThemeEntry>,
}

#[derive(Debug, Deserialize)]
struct ZedThemeEntry {
    name: String,
    appearance: String,
    style: serde_json::Map<String, serde_json::Value>,
}

pub fn parse_zed_theme_file(path: &Path) -> Result<Vec<GlesPalette>> {
    let raw = fs::read_to_string(path)?;
    let family: ZedThemeFamily = serde_json::from_str(&raw)?;
    let mut out = Vec::new();
    for entry in family.themes {
        let is_dark = entry.appearance.eq_ignore_ascii_case("dark");
        let mut pal = if is_dark {
            GlesPalette::dark_modern()
        } else {
            GlesPalette::light_modern()
        };
        pal.name = entry.name;
        pal.is_dark = is_dark;

        let pick = |key: &str| -> Option<Rgb> {
            entry
                .style
                .get(key)
                .and_then(|v| v.as_str())
                .and_then(Rgb::from_hex_str)
        };
        if let Some(c) = pick("editor.background").or_else(|| pick("background")) {
            pal.paper = c;
        }
        if let Some(c) = pick("panel.background")
            .or_else(|| pick("surface.background"))
            .or_else(|| pick("title_bar.background"))
        {
            pal.rail = c;
        }
        if let Some(c) = pick("text").or_else(|| pick("editor.foreground")) {
            pal.text = c;
        }
        if let Some(c) = pick("text.muted") {
            pal.text_muted = c;
        }
        if let Some(c) = pick("text.accent").or_else(|| pick("border.focused")) {
            pal.accent = c;
        }
        if let Some(c) = pick("border") {
            pal.line = c;
        }
        if let Some(c) = pick("editor.active_line.background") {
            pal.active_line = c;
        }
        if let Some(c) = pick("element.selected").or_else(|| pick("editor.selection.background")) {
            pal.selected = c;
        }
        if let Some(c) = pick("search.match_background") {
            pal.match_bg = c;
        }
        if let Some(c) = pick("created") {
            pal.added = c;
        }
        if let Some(c) = pick("modified") {
            pal.modified = c;
        }
        if let Some(c) = pick("deleted").or_else(|| pick("error")) {
            pal.deleted = c;
        }
        if let Some(syntax) = entry.style.get("syntax").and_then(|v| v.as_object()) {
            let pick_syn = |key: &str| -> Option<Rgb> {
                syntax
                    .get(key)
                    .and_then(|v| v.get("color"))
                    .and_then(|v| v.as_str())
                    .and_then(Rgb::from_hex_str)
            };
            if let Some(c) = pick_syn("keyword") {
                pal.syntax_keyword = c;
            }
            if let Some(c) = pick_syn("type") {
                pal.syntax_type = c;
            }
            if let Some(c) = pick_syn("function") {
                pal.syntax_function = c;
            }
            if let Some(c) = pick_syn("string") {
                pal.syntax_string = c;
            }
            if let Some(c) = pick_syn("number") {
                pal.syntax_number = c;
            }
            if let Some(c) = pick_syn("comment") {
                pal.syntax_comment = c;
            }
        }
        out.push(pal);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn installs_local_zed_extension_with_theme_and_valid_wasm() {
        let tmp = tempdir().unwrap();
        let src = tmp.path().join("sample-ext");
        fs::create_dir_all(src.join("themes")).unwrap();
        fs::write(
            src.join("extension.toml"),
            r#"
id = "sample-nord"
name = "Sample Nord Theme"
version = "0.1.0"
schema_version = 1
authors = ["GlesCode"]
description = "测试 Zed 扩展"
"#,
        )
        .unwrap();
        fs::write(
            src.join("themes/nord.json"),
            r##"{
              "name": "Sample Nord",
              "author": "GlesCode",
              "themes": [
                {
                  "name": "Nord Test",
                  "appearance": "dark",
                  "style": {
                    "editor.background": "#2E3440",
                    "panel.background": "#242933",
                    "text": "#ECEFF4",
                    "text.accent": "#88C0D0"
                  }
                }
              ]
            }"##,
        )
        .unwrap();
        // 最小合法 WASM 模块头（magic + version 1）。
        fs::write(src.join("extension.wasm"), b"\0asm\x01\0\0\0").unwrap();

        let mgr = ExtensionManager::new(tmp.path().join("installed"));
        let installed = mgr.install_from_dir(&src).unwrap();
        assert_eq!(installed.manifest.id, "sample-nord");
        assert!(installed.has_wasm);
        assert_eq!(installed.theme_files.len(), 1);

        let themes = mgr.load_installed_themes();
        assert_eq!(themes.len(), 1);
        assert_eq!(themes[0].name, "Nord Test");
        assert_eq!(themes[0].paper, Rgb::hex(0x2E3440));
    }
}
