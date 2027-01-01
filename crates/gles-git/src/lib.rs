pub mod diff;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

pub use diff::{DiffKind, DiffRow, FileDiff, compute_diff};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflicted,
}

impl ChangeKind {
    pub fn badge(&self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added => "A",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Untracked => "U",
            Self::Conflicted => "!",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub rel_path: String,
    pub staged: bool,
    pub kind: ChangeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitEntry {
    pub short_hash: String,
    pub summary: String,
    pub author: String,
    pub relative_date: String,
}

#[derive(Debug, Clone, Default)]
pub struct RepoStatus {
    pub repo_root: Option<PathBuf>,
    pub branch: String,
    pub staged: Vec<FileChange>,
    pub unstaged: Vec<FileChange>,
    pub commits: Vec<CommitEntry>,
}

fn run_git(cwd: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(cwd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd
        .output()
        .with_context(|| format!("执行 git {:?} 失败，请确认系统已安装 Git", args))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        bail!("{}", msg);
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn discover_repo_root(dir: &Path) -> Option<PathBuf> {
    run_git(dir, &["rev-parse", "--show-toplevel"])
        .ok()
        .map(|s| PathBuf::from(s.trim()))
}

pub fn read_status(workspace: &Path) -> RepoStatus {
    let Some(root) = discover_repo_root(workspace) else {
        return RepoStatus::default();
    };
    let branch = run_git(&root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "HEAD".to_string());

    let mut staged = Vec::new();
    let mut unstaged = Vec::new();

    if let Ok(raw) = run_git(&root, &["status", "--porcelain=v1", "-uall"]) {
        for line in raw.lines() {
            if line.len() < 4 {
                continue;
            }
            let bytes = line.as_bytes();
            let x = bytes[0] as char;
            let y = bytes[1] as char;
            let path_part = line[3..].trim();
            let rel_path = path_part
                .split(" -> ")
                .last()
                .unwrap_or(path_part)
                .trim_matches('"')
                .to_string();

            if x == '?' && y == '?' {
                unstaged.push(FileChange {
                    rel_path,
                    staged: false,
                    kind: ChangeKind::Untracked,
                });
                continue;
            }
            if x == 'U' || y == 'U' {
                unstaged.push(FileChange {
                    rel_path,
                    staged: false,
                    kind: ChangeKind::Conflicted,
                });
                continue;
            }
            if x != ' ' {
                staged.push(FileChange {
                    rel_path: rel_path.clone(),
                    staged: true,
                    kind: parse_kind(x),
                });
            }
            if y != ' ' {
                unstaged.push(FileChange {
                    rel_path,
                    staged: false,
                    kind: parse_kind(y),
                });
            }
        }
    }

    let commits = read_commit_history(&root, 25).unwrap_or_default();
    RepoStatus {
        repo_root: Some(root),
        branch,
        staged,
        unstaged,
        commits,
    }
}

fn parse_kind(ch: char) -> ChangeKind {
    match ch {
        'A' => ChangeKind::Added,
        'D' => ChangeKind::Deleted,
        'R' => ChangeKind::Renamed,
        'U' => ChangeKind::Conflicted,
        _ => ChangeKind::Modified,
    }
}

pub fn stage_file(repo_root: &Path, rel_path: &str) -> Result<()> {
    run_git(repo_root, &["add", "--", rel_path])?;
    Ok(())
}

pub fn unstage_file(repo_root: &Path, rel_path: &str) -> Result<()> {
    if run_git(repo_root, &["restore", "--staged", "--", rel_path]).is_err() {
        run_git(repo_root, &["rm", "--cached", "--", rel_path])?;
    }
    Ok(())
}

pub fn stage_all(repo_root: &Path) -> Result<()> {
    run_git(repo_root, &["add", "-A"])?;
    Ok(())
}

pub fn unstage_all(repo_root: &Path) -> Result<()> {
    if run_git(repo_root, &["reset", "HEAD"]).is_err() {
        let _ = run_git(repo_root, &["rm", "-r", "--cached", "."]);
    }
    Ok(())
}

pub fn discard_file(repo_root: &Path, rel_path: &str, untracked: bool) -> Result<()> {
    if untracked {
        let target = repo_root.join(rel_path);
        if target.is_file() {
            fs::remove_file(target)?;
        }
    } else {
        run_git(repo_root, &["checkout", "--", rel_path])?;
    }
    Ok(())
}

pub fn commit(repo_root: &Path, message: &str) -> Result<String> {
    let msg = message.trim();
    if msg.is_empty() {
        bail!("请输入提交说明");
    }
    run_git(repo_root, &["commit", "-m", msg])
}

pub fn read_commit_history(repo_root: &Path, limit: usize) -> Result<Vec<CommitEntry>> {
    let limit_arg = format!("-n{limit}");
    let out = run_git(
        repo_root,
        &["log", &limit_arg, "--format=%h%x1f%s%x1f%an%x1f%ar"],
    )?;
    let mut list = Vec::new();
    for line in out.lines() {
        let parts: Vec<&str> = line.split('\x1f').collect();
        if parts.len() >= 4 {
            list.push(CommitEntry {
                short_hash: parts[0].to_string(),
                summary: parts[1].to_string(),
                author: parts[2].to_string(),
                relative_date: parts[3].to_string(),
            });
        }
    }
    Ok(list)
}

pub fn file_diff(repo_root: &Path, rel_path: &str, staged: bool) -> Result<FileDiff> {
    let spec_head = format!("HEAD:{rel_path}");
    let spec_index = format!(":{rel_path}");
    let (old_text, new_text, old_label, new_label) = if staged {
        let head = run_git(repo_root, &["show", &spec_head]).unwrap_or_default();
        let index = run_git(repo_root, &["show", &spec_index]).unwrap_or_default();
        (head, index, "HEAD".to_string(), "已暂存 (Index)".to_string())
    } else {
        let base = run_git(repo_root, &["show", &spec_index])
            .or_else(|_| run_git(repo_root, &["show", &spec_head]))
            .unwrap_or_default();
        let working = fs::read_to_string(repo_root.join(rel_path)).unwrap_or_default();
        (
            base,
            working,
            "原版本 (HEAD/Index)".to_string(),
            "工作区".to_string(),
        )
    };
    Ok(compute_diff(
        rel_path,
        &old_label,
        &new_label,
        &old_text,
        &new_text,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn git_status_diff_stage_and_commit_in_temp_repo() {
        let tmp = tempdir().unwrap();
        let repo = tmp.path();
        run_git(repo, &["init", "-q"]).unwrap();
        run_git(repo, &["config", "user.name", "GlesCode Test"]).unwrap();
        run_git(repo, &["config", "user.email", "test@example.invalid"]).unwrap();
        run_git(repo, &["config", "commit.gpgsign", "false"]).unwrap();

        let file = repo.join("main.ts");
        fs::write(&file, "const app = 1;\n").unwrap();
        stage_all(repo).unwrap();
        commit(repo, "init").unwrap();

        fs::write(&file, "const app = 2;\n").unwrap();
        let st = read_status(repo);
        assert_eq!(st.unstaged.len(), 1);
        assert_eq!(st.unstaged[0].rel_path, "main.ts");

        let diff = file_diff(repo, "main.ts", false).unwrap();
        assert_eq!(diff.additions, 1);
        assert_eq!(diff.deletions, 1);

        stage_all(repo).unwrap();
        commit(repo, "preview test").unwrap();

        let st2 = read_status(repo);
        assert!(st2.staged.is_empty());
        assert!(st2.unstaged.is_empty());
        assert_eq!(st2.commits[0].summary, "preview test");
    }
}
