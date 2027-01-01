use std::fs::{self, OpenOptions};
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use zip::ZipArchive;

/// 严格拒绝路径穿越、绝对路径、盘符、以及 Windows 尾部空格/句点别名。
pub fn safe_zip_rel(name: &str) -> Result<PathBuf> {
    let norm = name.replace('\\', "/");
    if norm.is_empty() || norm.starts_with('/') || norm.contains(':') {
        bail!("不安全的压缩包路径：{name}");
    }
    let trimmed = norm.trim_end_matches('/');
    if trimmed.is_empty() {
        bail!("不安全的压缩包路径：{name}");
    }
    let mut out = PathBuf::new();
    for part in trimmed.split('/') {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.trim_end_matches(['.', ' ']) != part
        {
            bail!("不安全的压缩包路径：{name}");
        }
        out.push(part);
    }
    Ok(out)
}

pub fn zip_uncompressed_size(data: &[u8]) -> Result<u64> {
    let mut archive = ZipArchive::new(Cursor::new(data))?;
    let mut total = 0u64;
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let entry_name = entry.name()?;
        safe_zip_rel(&entry_name)?;
        if !entry.is_dir() {
            total = total.saturating_add(entry.size());
        }
    }
    Ok(total)
}

struct FileBackup {
    target: PathBuf,
    saved: PathBuf,
}

#[derive(Default)]
pub struct PayloadChanges {
    created: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
    backup_dir: Option<PathBuf>,
    backups: Vec<FileBackup>,
}

impl PayloadChanges {
    pub fn mkdir(&mut self, dir: &Path) -> Result<()> {
        match fs::metadata(dir) {
            Ok(meta) => {
                if !meta.is_dir() {
                    bail!("目标不是目录：{}", dir.display());
                }
                return Ok(());
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        if let Some(parent) = dir.parent()
            && parent != dir
            && !parent.as_os_str().is_empty()
        {
            self.mkdir(parent)?;
        }
        fs::create_dir(dir)?;
        self.dirs.push(dir.to_path_buf());
        Ok(())
    }

    pub fn backup(&mut self, root: &Path, target: &Path) -> Result<()> {
        if self.backup_dir.is_none() {
            let dir = root.join(format!(".gles-backup-{}", uuid::Uuid::new_v4().simple()));
            fs::create_dir(&dir)?;
            self.backup_dir = Some(dir);
        }
        let saved = self
            .backup_dir
            .as_ref()
            .unwrap()
            .join(self.backups.len().to_string());
        fs::rename(target, &saved)?;
        self.backups.push(FileBackup {
            target: target.to_path_buf(),
            saved,
        });
        Ok(())
    }

    pub fn finish(&mut self, commit: bool) -> Result<()> {
        let mut errs = Vec::new();
        if !commit {
            for p in &self.created {
                if let Err(e) = fs::remove_file(p)
                    && e.kind() != io::ErrorKind::NotFound
                {
                    errs.push(format!("{}: {e}", p.display()));
                }
            }
        }
        for b in &self.backups {
            if commit {
                if let Err(e) = fs::remove_file(&b.saved)
                    && e.kind() != io::ErrorKind::NotFound
                {
                    errs.push(format!("{}: {e}", b.saved.display()));
                }
            } else if fs::symlink_metadata(&b.target).is_err() {
                if let Err(e) = fs::rename(&b.saved, &b.target) {
                    errs.push(format!("恢复 {} 失败: {e}", b.target.display()));
                }
            } else {
                errs.push(format!(
                    "无法恢复 {}，备份保留在 {}",
                    b.target.display(),
                    b.saved.display()
                ));
            }
        }
        if let Some(dir) = &self.backup_dir
            && let Err(e) = fs::remove_dir(dir)
            && e.kind() != io::ErrorKind::NotFound
        {
            errs.push(format!("{}: {e}", dir.display()));
        }
        if !commit {
            for dir in self.dirs.iter().rev() {
                let _ = fs::remove_dir(dir);
            }
        }
        if !errs.is_empty() {
            bail!("{}", errs.join("; "));
        }
        Ok(())
    }

    pub fn extract_zip<F>(
        &mut self,
        cancel: Option<&AtomicBool>,
        data: &[u8],
        dest: &Path,
        mut on_progress: F,
    ) -> Result<Vec<String>>
    where
        F: FnMut(u64, u64, &str),
    {
        let mut archive = ZipArchive::new(Cursor::new(data))?;
        let mut total = 0u64;
        for i in 0..archive.len() {
            let entry = archive.by_index(i)?;
            let entry_name = entry.name()?;
            safe_zip_rel(&entry_name)?;
            if !entry.is_dir() {
                total = total.saturating_add(entry.size());
            }
        }

        let mut written = Vec::new();
        let mut done = 0u64;
        let mut last_emit = Instant::now() - Duration::from_secs(1);

        for i in 0..archive.len() {
            if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                bail!("安装已取消");
            }
            let mut entry = archive.by_index(i)?;
            let entry_name = entry.name()?.into_owned();
            let rel = safe_zip_rel(&entry_name)?;
            let target = dest.join(&rel);
            if entry.is_dir() {
                self.mkdir(&target)?;
                continue;
            }
            if let Some(parent) = target.parent() {
                self.mkdir(parent)?;
            }
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)?;
            self.created.push(target.clone());
            let n = io::copy(&mut entry, &mut out)?;
            drop(out);
            done = done.saturating_add(n);
            let rel_slash = rel.to_string_lossy().replace('\\', "/");
            written.push(rel_slash.clone());
            if last_emit.elapsed() >= Duration::from_millis(80) {
                last_emit = Instant::now();
                on_progress(done, total, &rel_slash);
            }
        }
        on_progress(total, total, "完成");
        Ok(written)
    }
}
