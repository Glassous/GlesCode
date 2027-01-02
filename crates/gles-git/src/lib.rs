pub mod diff;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

pub use diff::{
    DiffKind, DiffRow, FileDiff, LineChangeKind, compute_diff, compute_working_line_markers,
};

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
    pub hash: String,
    pub short_hash: String,
    pub parents: Vec<String>,
    pub refs: Vec<String>,
    pub summary: String,
    pub author: String,
    pub relative_date: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitFileChange {
    pub rel_path: String,
    pub kind: ChangeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchEntry {
    pub name: String,
    pub is_current: bool,
    pub upstream: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StashEntry {
    pub index: usize,
    pub message: String,
    pub relative_date: String,
}

#[derive(Debug, Clone, Default)]
pub struct RepoStatus {
    pub repo_root: Option<PathBuf>,
    pub branch: String,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub has_remote: bool,
    pub conflicted: Vec<FileChange>,
    pub staged: Vec<FileChange>,
    pub unstaged: Vec<FileChange>,
    pub branches: Vec<BranchEntry>,
    pub stashes: Vec<StashEntry>,
    pub commits: Vec<CommitEntry>,
    pub more_commits: bool,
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

pub fn init_repo(dir: &Path) -> Result<PathBuf> {
    run_git(dir, &["init"])?;
    Ok(discover_repo_root(dir).unwrap_or_else(|| dir.to_path_buf()))
}

pub fn read_status(workspace: &Path) -> RepoStatus {
    let Some(root) = discover_repo_root(workspace) else {
        return RepoStatus::default();
    };
    let branch = run_git(&root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|s| {
            let trimmed = s.trim();
            if trimmed == "HEAD" {
                run_git(&root, &["rev-parse", "--short", "HEAD"])
                    .map(|h| format!("HEAD@{}", h.trim()))
                    .unwrap_or_else(|_| "HEAD".to_string())
            } else {
                trimmed.to_string()
            }
        })
        .unwrap_or_else(|_| "main".to_string());

    let upstream = run_git(
        &root,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )
    .ok()
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty());

    let (ahead, behind) = if upstream.is_some() {
        run_git(
            &root,
            &["rev-list", "--left-right", "--count", "HEAD...@{u}"],
        )
        .ok()
        .and_then(|s| {
            let mut parts = s.split_whitespace();
            let a = parts.next()?.parse::<usize>().ok()?;
            let b = parts.next()?.parse::<usize>().ok()?;
            Some((a, b))
        })
        .unwrap_or((0, 0))
    } else {
        (0, 0)
    };

    let has_remote = run_git(&root, &["remote"])
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);

    let mut conflicted = Vec::new();
    let mut staged = Vec::new();
    let mut unstaged = Vec::new();

    if let Ok(raw) = run_git(&root, &["status", "--porcelain=v1", "-z", "-uall"]) {
        let mut entries = raw.split_terminator('\0');
        while let Some(line) = entries.next() {
            if line.len() < 4 {
                continue;
            }
            let bytes = line.as_bytes();
            let x = bytes[0] as char;
            let y = bytes[1] as char;
            // -z 返回原始 UTF-8 路径，重命名的目标在前，原路径单独占下一项。
            let rel_path = line[3..].to_string();
            if matches!(x, 'R' | 'C') || matches!(y, 'R' | 'C') {
                entries.next();
            }

            if x == '?' && y == '?' {
                unstaged.push(FileChange {
                    rel_path,
                    staged: false,
                    kind: ChangeKind::Untracked,
                });
                continue;
            }
            if x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D') {
                conflicted.push(FileChange {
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

    let branches = list_branches(&root).unwrap_or_default();
    let stashes = list_stashes(&root).unwrap_or_default();
    let (commits, more_commits) = history_page(&root, "HEAD", 0).unwrap_or_default();

    RepoStatus {
        repo_root: Some(root),
        branch,
        upstream,
        ahead,
        behind,
        has_remote,
        conflicted,
        staged,
        unstaged,
        branches,
        stashes,
        commits,
        more_commits,
    }
}

fn parse_kind(ch: char) -> ChangeKind {
    match ch {
        'A' => ChangeKind::Added,
        'D' => ChangeKind::Deleted,
        'R' | 'C' => ChangeKind::Renamed,
        'U' => ChangeKind::Conflicted,
        '?' => ChangeKind::Untracked,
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
        } else if target.is_dir() {
            fs::remove_dir_all(target)?;
        }
    } else {
        run_git(repo_root, &["checkout", "--", rel_path])?;
    }
    Ok(())
}

pub fn discard_all(repo_root: &Path) -> Result<()> {
    if !run_git(repo_root, &["ls-files", "--cached"])?.is_empty() {
        run_git(repo_root, &["checkout", "--", "."])?;
    }
    run_git(repo_root, &["clean", "-fd"])?;
    Ok(())
}

pub fn commit(repo_root: &Path, message: &str) -> Result<String> {
    commit_with_options(repo_root, message, false)
}

pub fn commit_with_options(repo_root: &Path, message: &str, amend: bool) -> Result<String> {
    let msg = message.trim();
    if amend && msg.is_empty() {
        return run_git(repo_root, &["commit", "--amend", "--no-edit"]);
    }
    if msg.is_empty() {
        bail!("请输入提交说明");
    }
    if amend {
        run_git(repo_root, &["commit", "--amend", "-m", msg])
    } else {
        run_git(repo_root, &["commit", "-m", msg])
    }
}

pub fn fetch(repo_root: &Path) -> Result<String> {
    run_git(repo_root, &["fetch", "--all", "--prune"])
}

pub fn pull(repo_root: &Path) -> Result<String> {
    run_git(repo_root, &["pull"])
}

pub fn push(repo_root: &Path) -> Result<String> {
    if run_git(repo_root, &["push"]).is_ok() {
        return Ok("推送成功".to_string());
    }
    let branch = run_git(repo_root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if !branch.is_empty() && branch != "HEAD" {
        run_git(repo_root, &["push", "-u", "origin", &branch])
    } else {
        run_git(repo_root, &["push"])
    }
}

pub fn sync(repo_root: &Path) -> Result<String> {
    let _ = pull(repo_root)?;
    push(repo_root)
}

pub fn list_branches(repo_root: &Path) -> Result<Vec<BranchEntry>> {
    let out = run_git(
        repo_root,
        &[
            "for-each-ref",
            "--format=%(refname:short)%09%(HEAD)%09%(upstream:short)",
            "refs/heads",
        ],
    )?;
    let mut list = Vec::new();
    for line in out.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 3 {
            let upstream = parts[2].trim();
            list.push(BranchEntry {
                name: parts[0].trim().to_string(),
                is_current: parts[1].trim() == "*",
                upstream: (!upstream.is_empty()).then(|| upstream.to_string()),
            });
        }
    }
    Ok(list)
}

pub fn create_branch(repo_root: &Path, name: &str) -> Result<()> {
    let clean = name.trim();
    if clean.is_empty() {
        bail!("请输入分支名称");
    }
    run_git(repo_root, &["checkout", "-b", clean])?;
    Ok(())
}

pub fn checkout_branch(repo_root: &Path, name: &str) -> Result<()> {
    run_git(repo_root, &["checkout", name.trim()])?;
    Ok(())
}

pub fn merge_branch(root: &Path, name: &str) -> Result<()> {
    let branch = format!("refs/heads/{name}");
    run_git(root, &["show-ref", "--verify", "--", &branch])?;
    run_git(root, &["merge", "--no-edit", "--", &branch])?;
    Ok(())
}

pub fn list_stashes(repo_root: &Path) -> Result<Vec<StashEntry>> {
    let out = run_git(repo_root, &["stash", "list", "--format=%gd%x1f%s%x1f%ar"])?;
    let mut list = Vec::new();
    for (idx, line) in out.lines().enumerate() {
        let parts: Vec<&str> = line.split('\x1f').collect();
        if parts.len() >= 3 {
            list.push(StashEntry {
                index: idx,
                message: parts[1].trim().to_string(),
                relative_date: parts[2].trim().to_string(),
            });
        }
    }
    Ok(list)
}

pub fn stash_save(repo_root: &Path, message: &str) -> Result<()> {
    let msg = message.trim();
    if msg.is_empty() {
        run_git(repo_root, &["stash", "push", "-u"])?;
    } else {
        run_git(repo_root, &["stash", "push", "-u", "-m", msg])?;
    }
    Ok(())
}

pub fn stash_pop(repo_root: &Path, index: usize) -> Result<()> {
    let spec = format!("stash@{{{index}}}");
    run_git(repo_root, &["stash", "pop", &spec])?;
    Ok(())
}

pub fn stash_apply(repo_root: &Path, index: usize) -> Result<()> {
    let spec = format!("stash@{{{index}}}");
    run_git(repo_root, &["stash", "apply", &spec])?;
    Ok(())
}

pub fn stash_drop(repo_root: &Path, index: usize) -> Result<()> {
    let spec = format!("stash@{{{index}}}");
    run_git(repo_root, &["stash", "drop", &spec])?;
    Ok(())
}

pub fn read_commit_history(repo_root: &Path, limit: usize) -> Result<Vec<CommitEntry>> {
    history_range(repo_root, "HEAD", 0, limit)
}

pub fn history_page(root: &Path, tip: &str, skip: usize) -> Result<(Vec<CommitEntry>, bool)> {
    const PAGE: usize = 80;
    let mut commits = history_range(root, tip, skip, PAGE + 1)?;
    let more = commits.len() > PAGE;
    commits.truncate(PAGE);
    Ok((commits, more))
}

fn history_range(
    repo_root: &Path,
    tip: &str,
    skip: usize,
    limit: usize,
) -> Result<Vec<CommitEntry>> {
    let limit_arg = format!("-n{limit}");
    let out = run_git(
        repo_root,
        &[
            "log",
            &limit_arg,
            "--topo-order",
            &format!("--skip={skip}"),
            "--format=%H%x1f%h%x1f%P%x1f%D%x1f%s%x1f%an%x1f%ar",
            "--end-of-options",
            tip,
            "--",
        ],
    )?;
    let mut list = Vec::new();
    for line in out.lines() {
        let parts: Vec<&str> = line.split('\x1f').collect();
        if parts.len() >= 7 {
            let parents = parts[2]
                .split_whitespace()
                .map(|s| s.to_string())
                .collect::<Vec<_>>();
            let refs = parts[3]
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>();
            list.push(CommitEntry {
                hash: parts[0].to_string(),
                short_hash: parts[1].to_string(),
                parents,
                refs,
                summary: parts[4].to_string(),
                author: parts[5].to_string(),
                relative_date: parts[6].to_string(),
            });
        }
    }
    Ok(list)
}

pub fn commit_files(repo_root: &Path, hash: &str) -> Result<Vec<CommitFileChange>> {
    let out = run_git(
        repo_root,
        &["diff-tree", "--no-commit-id", "--name-status", "-r", hash],
    )?;
    let mut list = Vec::new();
    for line in out.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 2 {
            let status_ch = parts[0].chars().next().unwrap_or('M');
            let rel_path = parts.last().copied().unwrap_or(parts[1]).to_string();
            list.push(CommitFileChange {
                rel_path,
                kind: parse_kind(status_ch),
            });
        }
    }
    Ok(list)
}

pub fn commit_file_diff(repo_root: &Path, hash: &str, rel_path: &str) -> Result<FileDiff> {
    let parent_spec = format!("{hash}^:{rel_path}");
    let cur_spec = format!("{hash}:{rel_path}");
    let short = &hash[..hash.len().min(7)];
    let old_text = run_git(repo_root, &["show", &parent_spec]).unwrap_or_default();
    let new_text = run_git(repo_root, &["show", &cur_spec]).unwrap_or_default();
    Ok(compute_diff(
        rel_path,
        &format!("{short}^"),
        short,
        &old_text,
        &new_text,
    ))
}

/// 读取文件在 Git HEAD（或暂存区回退）中的基准文本，供编辑器行号旁 Gutter 变更标记使用。
pub fn read_base_file_content(repo_root: &Path, abs_path: &Path) -> Option<String> {
    let rel = abs_path
        .strip_prefix(repo_root)
        .ok()?
        .to_string_lossy()
        .replace('\\', "/");
    let spec_head = format!("HEAD:{rel}");
    run_git(repo_root, &["show", &spec_head]).ok()
}

pub fn file_diff(repo_root: &Path, rel_path: &str, staged: bool) -> Result<FileDiff> {
    let spec_head = format!("HEAD:{rel_path}");
    let spec_index = format!(":{rel_path}");
    let (old_text, new_text, old_label, new_label) = if staged {
        let head = run_git(repo_root, &["show", &spec_head]).unwrap_or_default();
        let index = run_git(repo_root, &["show", &spec_index]).unwrap_or_default();
        (
            head,
            index,
            "HEAD".to_string(),
            "已暂存 (Index)".to_string(),
        )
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
        rel_path, &old_label, &new_label, &old_text, &new_text,
    ))
}

/// 只修改索引中的一行。先核对整个视图，防止旧行号应用到已变动的文件。
pub fn toggle_line(root: &Path, view: &FileDiff, index: usize, staged: bool) -> Result<()> {
    use std::io::Write;
    use std::process::Stdio;
    let path = &view.rel_path;
    if path.contains(['\n', '\r', '\t', '"', '\\']) || file_diff(root, path, staged)? != *view {
        bail!("文件已更改或路径不受支持，请刷新差异");
    }
    let row = view.rows.get(index).context("找不到差异行")?;
    if row.kind == DiffKind::Equal {
        bail!("该行没有更改");
    }
    let original = run_git(root, &["show", &format!(":{path}")])
        .context("该文件尚未加入索引，请使用文件级暂存操作")?;
    let target = if staged {
        run_git(root, &["show", &format!("HEAD:{path}")]).unwrap_or_default()
    } else {
        fs::read_to_string(root.join(path))?.replace("\r\n", "\n")
    };
    if [&original, &target]
        .iter()
        .any(|s| s.contains(['\0', '\r', '\u{fffd}']) || (!s.is_empty() && !s.ends_with('\n')))
    {
        bail!("此文件的编码或行尾需要按整个文件处理");
    }
    let before = view.rows[..index]
        .iter()
        .filter(|r| {
            if staged {
                r.new_line.is_some()
            } else {
                r.old_line.is_some()
            }
        })
        .count();
    let (remove, add) = if staged {
        (
            row.new_line.map(|_| &row.new_text),
            row.old_line.map(|_| &row.old_text),
        )
    } else {
        (
            row.old_line.map(|_| &row.old_text),
            row.new_line.map(|_| &row.new_text),
        )
    };
    let from = usize::from(remove.is_some());
    let to = usize::from(add.is_some());
    let mut patch = format!(
        "--- \"a/{path}\"\n+++ \"b/{path}\"\n@@ -{},{from} +{},{to} @@\n",
        before + from,
        before + to
    );
    if let Some(line) = remove {
        patch.push_str(&format!("-{line}\n"));
    }
    if let Some(line) = add {
        patch.push_str(&format!("+{line}\n"));
    }
    let mut cmd = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd
        .current_dir(root)
        .args([
            "apply",
            "--cached",
            "--unidiff-zero",
            "--whitespace=nowarn",
            "-",
        ])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let sent = child
        .stdin
        .take()
        .context("无法传递差异")?
        .write_all(patch.as_bytes());
    let out = child.wait_with_output()?;
    sent?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn setup_temp_repo() -> tempfile::TempDir {
        let tmp = tempdir().unwrap();
        let repo = tmp.path();
        init_repo(repo).unwrap();
        run_git(repo, &["config", "user.name", "GlesCode Test"]).unwrap();
        run_git(repo, &["config", "user.email", "test@example.invalid"]).unwrap();
        run_git(repo, &["config", "commit.gpgsign", "false"]).unwrap();
        tmp
    }

    #[test]
    fn toggle_insert_and_delete_without_touching_worktree() {
        let tmp = setup_temp_repo();
        let root = tmp.path();
        run_git(root, &["config", "core.autocrlf", "false"]).unwrap();
        let file = "lines.txt";
        fs::write(root.join(file), "one\ntwo\nthree\n").unwrap();
        stage_all(root).unwrap();
        commit(root, "initial").unwrap();
        let working = "first\none\nthree\n";
        fs::write(root.join(file), working).unwrap();
        for kind in [DiffKind::Insert, DiffKind::Delete] {
            for staged in [false, true] {
                let view = file_diff(root, file, staged).unwrap();
                let index = view.rows.iter().position(|row| row.kind == kind).unwrap();
                toggle_line(root, &view, index, staged).unwrap();
                assert_eq!(fs::read_to_string(root.join(file)).unwrap(), working);
            }
            assert_eq!(
                run_git(root, &["show", ":lines.txt"]).unwrap(),
                "one\ntwo\nthree\n"
            );
        }
    }

    #[test]
    fn stage_line_and_merge_in_isolated_repo() {
        let tmp = setup_temp_repo();
        let root = tmp.path();
        run_git(root, &["config", "core.autocrlf", "false"]).unwrap();
        let file = "测试 file.txt";
        fs::write(root.join(file), "one\ntwo\nthree\n").unwrap();
        stage_all(root).unwrap();
        commit(root, "base").unwrap();
        let main = read_status(root).branch;
        create_branch(root, "topic").unwrap();
        fs::write(root.join(file), "ONE\ntwo\nTHREE\n").unwrap();
        let diff = file_diff(root, file, false).unwrap();
        toggle_line(root, &diff, 0, false).unwrap();
        assert!(toggle_line(root, &diff, 0, false).is_err());
        assert_eq!(
            run_git(root, &["show", &format!(":{file}")]).unwrap(),
            "ONE\ntwo\nthree\n"
        );
        toggle_line(root, &file_diff(root, file, true).unwrap(), 0, true).unwrap();
        assert!(read_status(root).staged.is_empty());
        stage_all(root).unwrap();
        commit(root, "topic").unwrap();
        checkout_branch(root, &main).unwrap();
        merge_branch(root, "topic").unwrap();
        assert_eq!(
            fs::read_to_string(root.join(file)).unwrap(),
            "ONE\ntwo\nTHREE\n"
        );
    }

    #[test]
    fn status_preserves_unicode_paths_in_both_groups() {
        let tmp = setup_temp_repo();
        let root = tmp.path();
        let path = "源文件/示例 文档.rs";
        fs::create_dir(root.join("源文件")).unwrap();
        fs::write(root.join(path), "first").unwrap();
        stage_all(root).unwrap();
        fs::write(root.join(path), "second").unwrap();
        let status = read_status(root);
        assert_eq!(status.staged[0].rel_path, path);
        assert_eq!(status.unstaged[0].rel_path, path);
    }

    #[test]
    fn pages_remain_stable_when_head_advances() {
        let tmp = setup_temp_repo();
        let repo = tmp.path();
        for n in 0..83 {
            run_git(repo, &["commit", "--allow-empty", "-m", &n.to_string()]).unwrap();
        }
        let first = read_status(repo);
        assert!(first.more_commits);
        assert_eq!(first.commits[40].summary, "42");
        run_git(repo, &["commit", "--allow-empty", "-m", "new"]).unwrap();
        let (rest, more) = history_page(repo, &first.commits[0].hash, first.commits.len()).unwrap();
        assert!(!more);
        assert_eq!(rest.len(), 3);
        assert_eq!(first.commits.last().unwrap().parents[0], rest[0].hash);
        assert_eq!(rest.last().unwrap().summary, "0");
    }

    #[test]
    fn git_status_diff_stage_and_commit_in_temp_repo() {
        let tmp = setup_temp_repo();
        let repo = tmp.path();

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

        // 测试提交文件列表与提交 Diff
        let files = commit_files(repo, &st2.commits[0].hash).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].rel_path, "main.ts");
        let cdiff = commit_file_diff(repo, &st2.commits[0].hash, "main.ts").unwrap();
        assert_eq!(cdiff.additions, 1);
        assert_eq!(cdiff.deletions, 1);
    }

    #[test]
    fn git_branch_amend_stash_and_discard_in_temp_repo() {
        let tmp = setup_temp_repo();
        let repo = tmp.path();
        let file = repo.join("app.rs");
        fs::write(&file, "fn main() {}\n").unwrap();
        stage_all(repo).unwrap();
        commit(repo, "initial").unwrap();

        // 追加提交 Amend
        commit_with_options(repo, "initial amended", true).unwrap();
        let st = read_status(repo);
        assert_eq!(st.commits[0].summary, "initial amended");

        // 创建并切换分支
        let orig_branch = st.branch.clone();
        create_branch(repo, "feat/ui").unwrap();
        assert_eq!(read_status(repo).branch, "feat/ui");
        assert!(list_branches(repo).unwrap().len() >= 2);
        checkout_branch(repo, &orig_branch).unwrap();
        assert_eq!(read_status(repo).branch, orig_branch);

        // 储藏与弹出
        fs::write(&file, "fn main() { println!(\"stash\"); }\n").unwrap();
        stash_save(repo, "wip").unwrap();
        assert!(read_status(repo).unstaged.is_empty());
        assert_eq!(list_stashes(repo).unwrap().len(), 1);
        stash_pop(repo, 0).unwrap();
        assert_eq!(read_status(repo).unstaged.len(), 1);

        // 放弃更改
        discard_file(repo, "app.rs", false).unwrap();
        assert!(read_status(repo).unstaged.is_empty());
    }
}
