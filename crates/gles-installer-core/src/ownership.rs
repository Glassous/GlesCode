use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
};
use windows::core::PCWSTR;

use crate::payload::{ArchiveHeader, safe_zip_rel};
use crate::types::Manifest;

pub fn same_install_dir(a: &Path, b: &Path) -> bool {
    let na = normalize_cmp(a);
    let nb = normalize_cmp(b);
    !na.is_empty() && !nb.is_empty() && na == nb
}

fn normalize_cmp(p: &Path) -> String {
    let s = p.to_string_lossy().replace('/', "\\");
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    let trimmed = if s.len() > 3 {
        s.trim_end_matches('\\')
    } else {
        s
    };
    trimmed.to_ascii_lowercase()
}

fn check_single_path_not_reparse(path: &Path) -> Result<()> {
    let wide: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let attrs = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
    if attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
        bail!("不支持重解析点路径：{}", path.display());
    }
    Ok(())
}

pub fn check_no_reparse(path: &Path) -> Result<()> {
    let mut cur = path.to_path_buf();
    loop {
        check_single_path_not_reparse(&cur)?;
        match cur.parent() {
            Some(parent) if parent != cur && !parent.as_os_str().is_empty() => {
                cur = parent.to_path_buf();
            }
            _ => break,
        }
    }
    Ok(())
}

pub fn owned_file_path(root: &Path, rel: &str) -> Result<PathBuf> {
    let clean = safe_zip_rel(rel)?;
    if clean.as_os_str().is_empty() || clean == Path::new(".") {
        bail!("无效的安装清单路径：{rel}");
    }
    let full = root.join(&clean);
    check_no_reparse(&full)?;
    match fs::symlink_metadata(&full) {
        Ok(meta) => {
            if !meta.file_type().is_file() {
                bail!("安装清单路径不是普通文件：{}", full.display());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(full)
}

pub fn remove_owned_file(root: &Path, rel: &str) -> Result<()> {
    let path = owned_file_path(root, rel)?;
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let mut p = path.parent();
    while let Some(dir) = p {
        if same_install_dir(dir, root) {
            break;
        }
        if check_no_reparse(dir).is_err() {
            break;
        }
        if fs::remove_dir(dir).is_err() {
            break;
        }
        p = dir.parent();
    }
    Ok(())
}

pub fn validate_payload_ownership(
    header: &ArchiveHeader,
    root: &Path,
    old: Option<&Manifest>,
) -> Result<Vec<PathBuf>> {
    check_no_reparse(root)?;

    let mut owned = HashSet::new();
    if let Some(m) = old
        && same_install_dir(Path::new(&m.install_dir), root)
    {
        for rel in &m.files {
            let p = owned_file_path(root, rel)?;
            owned.insert(normalize_cmp(&p));
        }
    }

    let mut replacements = Vec::new();
    for entry in &header.entries {
        let rel = safe_zip_rel(&entry.path)?;
        // 仅检查 root 之下各相对段，避免重复上溯父目录直至磁盘根
        let mut cur = root.to_path_buf();
        for comp in rel.components() {
            cur.push(comp);
            check_single_path_not_reparse(&cur)?;
        }
        if entry.is_dir {
            continue;
        }
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if !meta.file_type().is_file() {
                    bail!("安装清单路径不是普通文件：{}", cur.display());
                }
                if !owned.contains(&normalize_cmp(&cur)) {
                    bail!("安装包会覆盖非 GlesCode 文件：{}", cur.display());
                }
                replacements.push(cur);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(replacements)
}
