use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::{normalize_display_path, user_data_dir};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct TrustFile {
    trusted_folders: BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub struct WorkspaceTrustStore {
    path: PathBuf,
    trusted: BTreeSet<String>,
}

impl WorkspaceTrustStore {
    pub fn default_path() -> PathBuf {
        user_data_dir().join("trusted-workspaces.json")
    }

    pub fn load_default() -> Self {
        Self::load_from(Self::default_path())
    }

    pub fn load_from(path: PathBuf) -> Self {
        let trusted = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<TrustFile>(&s).ok())
            .map(|f| f.trusted_folders)
            .unwrap_or_default();
        Self { path, trusted }
    }

    fn canonical_key(folder: &Path) -> String {
        let resolved = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        let display = normalize_display_path(&resolved);
        let trimmed = display.trim_end_matches(['\\', '/']);
        if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
            format!("{}\\", trimmed.to_ascii_lowercase())
        } else {
            trimmed.to_ascii_lowercase()
        }
    }

    /// 如果目录自身或其任一祖先目录已受信任，则返回 true。
    pub fn is_trusted(&self, folder: &Path) -> bool {
        let key = Self::canonical_key(folder);
        if self.trusted.contains(&key) {
            return true;
        }
        let mut cur = PathBuf::from(&key);
        while let Some(parent) = cur.parent() {
            let p_str = parent.to_string_lossy().to_ascii_lowercase();
            let p_trimmed = p_str.trim_end_matches(['\\', '/']);
            if self.trusted.contains(&p_str) || self.trusted.contains(p_trimmed) {
                return true;
            }
            if parent == cur {
                break;
            }
            cur = parent.to_path_buf();
        }
        false
    }

    pub fn trust(&mut self, folder: &Path) -> Result<()> {
        let key = Self::canonical_key(folder);
        self.trusted.insert(key);
        self.save()
    }

    pub fn untrust(&mut self, folder: &Path) -> Result<()> {
        let key = Self::canonical_key(folder);
        self.trusted.remove(&key);
        self.save()
    }

    pub fn list(&self) -> Vec<String> {
        self.trusted.iter().cloned().collect()
    }

    fn save(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("创建信任配置目录失败: {}", parent.display()))?;
        }
        let payload = serde_json::to_string_pretty(&TrustFile {
            trusted_folders: self.trusted.clone(),
        })?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, payload)?;
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn trusts_folder_and_children_persists_to_disk() {
        let tmp = tempdir().unwrap();
        let store_path = tmp.path().join("trust.json");
        let project = tmp.path().join("repo");
        let sub = project.join("src");
        fs::create_dir_all(&sub).unwrap();

        let mut store = WorkspaceTrustStore::load_from(store_path.clone());
        assert!(!store.is_trusted(&project));
        assert!(!store.is_trusted(&sub));

        store.trust(&project).unwrap();
        assert!(store.is_trusted(&project));
        assert!(store.is_trusted(&sub));

        let reloaded = WorkspaceTrustStore::load_from(store_path);
        assert!(reloaded.is_trusted(&project));
        assert!(reloaded.is_trusted(&sub));
    }
}
