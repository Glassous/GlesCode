use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use grep_regex::RegexMatcherBuilder;
use grep_searcher::sinks::UTF8;
use grep_searcher::{BinaryDetection, SearcherBuilder};
use ignore::WalkBuilder;
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

#[derive(Debug, Clone, Default)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
    pub max_results: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub path: PathBuf,
    pub relative_path: String,
    pub line_number: u64,
    pub line_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSearchHit {
    pub path: PathBuf,
    pub relative_path: String,
    pub score: u32,
}

/// 枚举工作区全部可见文件（自动遵循 `.gitignore` 并跳过 `.git` 目录）。
pub fn list_workspace_files(root: &Path, limit: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let walker = WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .filter_entry(|e| e.file_name() != ".git")
        .build();

    for entry in walker.flatten() {
        if entry.file_type().is_some_and(|ft| ft.is_file()) {
            out.push(entry.into_path());
            if limit > 0 && out.len() >= limit {
                break;
            }
        }
    }
    out.sort();
    out
}

/// 使用 `nucleo-matcher` 实现 `Ctrl+P` 快速模糊文件跳转。
pub fn fuzzy_find_files(root: &Path, query: &str, limit: usize) -> Vec<FileSearchHit> {
    let files = list_workspace_files(root, 25_000);
    let q = query.trim();
    if q.is_empty() {
        return files
            .into_iter()
            .take(limit)
            .map(|path| {
                let relative_path = rel_display(root, &path);
                FileSearchHit {
                    path,
                    relative_path,
                    score: 0,
                }
            })
            .collect();
    }

    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let pattern = Pattern::parse(q, CaseMatching::Ignore, Normalization::Smart);
    let mut buf = Vec::new();
    let mut hits = Vec::new();

    for path in files {
        let relative_path = rel_display(root, &path);
        buf.clear();
        let haystack = Utf32Str::new(&relative_path, &mut buf);
        if let Some(score) = pattern.score(haystack, &mut matcher) {
            hits.push(FileSearchHit {
                path,
                relative_path,
                score,
            });
        }
    }

    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.relative_path.len().cmp(&b.relative_path.len()))
            .then_with(|| a.relative_path.cmp(&b.relative_path))
    });
    hits.truncate(limit);
    hits
}

/// 使用 ripgrep 核心（`ignore` + `grep-searcher`）执行毫秒级全局搜索。
pub fn search_in_files(root: &Path, query: &str, opts: &SearchOptions) -> Result<Vec<SearchHit>> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = if opts.use_regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let matcher = RegexMatcherBuilder::new()
        .case_insensitive(!opts.case_sensitive)
        .word(opts.whole_word)
        .build(&pattern)?;

    let mut searcher = SearcherBuilder::new()
        .binary_detection(BinaryDetection::quit(b'\x00'))
        .line_number(true)
        .build();

    let max_results = if opts.max_results == 0 {
        500
    } else {
        opts.max_results
    };
    let mut hits = Vec::new();

    let walker = WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .filter_entry(|e| e.file_name() != ".git")
        .build();

    for entry in walker.flatten() {
        if hits.len() >= max_results {
            break;
        }
        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }
        let path = entry.into_path();
        let relative_path = rel_display(root, &path);
        let _ = searcher.search_path(
            &matcher,
            &path,
            UTF8(|line_number, line| {
                if hits.len() >= max_results {
                    return Ok(false);
                }
                hits.push(SearchHit {
                    path: path.clone(),
                    relative_path: relative_path.clone(),
                    line_number,
                    line_text: line.trim_end_matches(['\r', '\n']).to_string(),
                });
                Ok(true)
            }),
        );
    }
    Ok(hits)
}

/// 批量替换匹配文件内的文本，返回修改文件数与替换次数。
pub fn replace_in_files(
    root: &Path,
    query: &str,
    replacement: &str,
    opts: &SearchOptions,
) -> Result<(usize, usize)> {
    if query.is_empty() {
        return Ok((0, 0));
    }
    let pattern = if opts.use_regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let wrapped = if opts.whole_word {
        format!(r"\b(?:{pattern})\b")
    } else {
        pattern
    };
    let re = regex::RegexBuilder::new(&wrapped)
        .case_insensitive(!opts.case_sensitive)
        .multi_line(true)
        .build()?;

    let hits = search_in_files(
        root,
        query,
        &SearchOptions {
            max_results: 10_000,
            ..opts.clone()
        },
    )?;
    let mut unique_files = Vec::new();
    for h in hits {
        if !unique_files.contains(&h.path) {
            unique_files.push(h.path);
        }
    }

    let mut files_changed = 0usize;
    let mut total_replacements = 0usize;
    for path in unique_files {
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        let count = re.find_iter(&content).count();
        if count == 0 {
            continue;
        }
        let replaced = if opts.use_regex {
            re.replace_all(&content, replacement).into_owned()
        } else {
            re.replace_all(&content, regex::NoExpand(replacement))
                .into_owned()
        };
        fs::write(&path, replaced)?;
        files_changed += 1;
        total_replacements += count;
    }
    Ok((files_changed, total_replacements))
}

fn rel_display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn searches_and_fuzzy_matches_respecting_gitignore() {
        let tmp = tempdir().unwrap();
        fs::create_dir_all(tmp.path().join(".git")).unwrap();
        fs::write(tmp.path().join(".gitignore"), "ignored.txt\n").unwrap();
        fs::write(tmp.path().join("ignored.txt"), "needle inside ignored\n").unwrap();
        fs::create_dir_all(tmp.path().join("src")).unwrap();
        fs::write(
            tmp.path().join("src/main.rs"),
            "fn main() {\n    let needle = 42;\n}\n",
        )
        .unwrap();

        let hits = search_in_files(tmp.path(), "needle", &SearchOptions::default()).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].relative_path, "src/main.rs");
        assert_eq!(hits[0].line_number, 2);

        let files = fuzzy_find_files(tmp.path(), "mnrs", 10);
        assert!(!files.is_empty());
        assert_eq!(files[0].relative_path, "src/main.rs");
    }
}
