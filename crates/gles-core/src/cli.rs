use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum LaunchError {
    #[error("请选择一个有效的项目文件夹或文件：{0}")]
    InvalidTarget(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LaunchArgs {
    pub folder: Option<PathBuf>,
    pub open_file: Option<PathBuf>,
    pub smoke_screenshot: Option<PathBuf>,
    pub isolated_data_dir: Option<PathBuf>,
}

impl LaunchArgs {
    pub fn parse<I, S>(args: I) -> Result<Self, LaunchError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut iter = args.into_iter().skip(1).peekable();
        let mut out = LaunchArgs::default();
        let mut target: Option<String> = None;

        while let Some(arg) = iter.next() {
            let s = arg.as_ref();
            if let Some(p) = s.strip_prefix("--smoke-screenshot=") {
                out.smoke_screenshot = Some(PathBuf::from(p));
            } else if s == "--smoke-screenshot" {
                if let Some(next) = iter.next() {
                    out.smoke_screenshot = Some(PathBuf::from(next.as_ref()));
                }
            } else if let Some(p) = s.strip_prefix("--data-dir=") {
                out.isolated_data_dir = Some(PathBuf::from(p));
            } else if s == "--data-dir" {
                if let Some(next) = iter.next() {
                    out.isolated_data_dir = Some(PathBuf::from(next.as_ref()));
                }
            } else if s.starts_with("--") {
                continue;
            } else if target.is_none() {
                target = Some(s.to_string());
            }
        }

        if let Some(raw) = target {
            let abs = absolutize(Path::new(&raw));
            let meta = fs::metadata(&abs)
                .map_err(|_| LaunchError::InvalidTarget(abs.display().to_string()))?;
            if meta.is_dir() {
                out.folder = Some(abs);
            } else if meta.is_file() {
                out.folder = abs.parent().map(Path::to_path_buf);
                out.open_file = Some(abs);
            } else {
                return Err(LaunchError::InvalidTarget(abs.display().to_string()));
            }
        }

        Ok(out)
    }
}

fn absolutize(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    fs::canonicalize(&abs)
        .map(|p| PathBuf::from(crate::normalize_display_path(&p)))
        .unwrap_or(abs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parses_empty_folder_and_spaced_file() {
        let empty = LaunchArgs::parse(["GlesCode.exe"]).unwrap();
        assert_eq!(empty.folder, None);
        assert_eq!(empty.open_file, None);

        let dir = tempdir().unwrap();
        let file = dir.path().join("note with space.ts");
        fs::write(&file, "export const x = 1;\n").unwrap();

        let parsed = LaunchArgs::parse(["GlesCode.exe", file.to_str().unwrap()]).unwrap();
        assert!(parsed.folder.is_some());
        assert_eq!(
            parsed.open_file.as_ref().and_then(|p| p.file_name()),
            file.file_name()
        );
    }
}
