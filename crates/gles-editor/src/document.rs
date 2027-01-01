use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use regex::RegexBuilder;
use ropey::Rope;

use crate::language::{LanguageInfo, detect_language};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    Crlf,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::Crlf => "\r\n",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::Crlf => "CRLF",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FindOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindMatch {
    pub start_byte: usize,
    pub end_byte: usize,
    pub line: usize,
    pub column: usize,
}

#[derive(Debug, Clone)]
pub struct Document {
    pub path: Option<PathBuf>,
    pub title: String,
    pub language: LanguageInfo,
    pub line_ending: LineEnding,
    rope: Rope,
    saved_text: String,
    undo_stack: Vec<String>,
    redo_stack: Vec<String>,
    pub cursor_line: usize,
    pub cursor_col: usize,
}

impl Document {
    pub fn new_untitled(index: usize) -> Self {
        Self {
            path: None,
            title: format!("未命名-{index}"),
            language: LanguageInfo::plain_text(),
            line_ending: LineEnding::Lf,
            rope: Rope::new(),
            saved_text: String::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            cursor_line: 1,
            cursor_col: 1,
        }
    }

    pub fn open(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).with_context(|| format!("无法读取文件: {}", path.display()))?;
        let raw = String::from_utf8_lossy(&bytes).into_owned();
        let line_ending = if raw.contains("\r\n") {
            LineEnding::Crlf
        } else {
            LineEnding::Lf
        };
        let normalized = raw.replace("\r\n", "\n");
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("未命名")
            .to_string();
        let language = detect_language(path);
        let rope = Rope::from_str(&normalized);
        Ok(Self {
            path: Some(path.to_path_buf()),
            title,
            language,
            line_ending,
            rope,
            saved_text: normalized,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            cursor_line: 1,
            cursor_col: 1,
        })
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn line_count(&self) -> usize {
        self.rope.len_lines().max(1)
    }

    pub fn is_dirty(&self) -> bool {
        self.text() != self.saved_text
    }

    pub fn set_text(&mut self, new_text: &str) {
        let normalized = new_text.replace("\r\n", "\n");
        let current = self.text();
        if current == normalized {
            return;
        }
        self.undo_stack.push(current);
        if self.undo_stack.len() > 200 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.rope = Rope::from_str(&normalized);
    }

    pub fn undo(&mut self) -> bool {
        if let Some(prev) = self.undo_stack.pop() {
            self.redo_stack.push(self.text());
            self.rope = Rope::from_str(&prev);
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(next) = self.redo_stack.pop() {
            self.undo_stack.push(self.text());
            self.rope = Rope::from_str(&next);
            true
        } else {
            false
        }
    }

    pub fn save(&mut self) -> Result<PathBuf> {
        let target = self
            .path
            .clone()
            .context("未命名文件尚未指定保存路径，请先另存为")?;
        self.save_as(&target)?;
        Ok(target)
    }

    pub fn save_as(&mut self, target: &Path) -> Result<()> {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = self.text();
        let disk_text = match self.line_ending {
            LineEnding::Lf => content.clone(),
            LineEnding::Crlf => content.replace('\n', "\r\n"),
        };
        fs::write(target, disk_text.as_bytes())
            .with_context(|| format!("写入文件失败: {}", target.display()))?;
        self.saved_text = content;
        self.path = Some(target.to_path_buf());
        self.title = target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("未命名")
            .to_string();
        self.language = detect_language(target);
        Ok(())
    }

    pub fn find_all(&self, query: &str, opts: &FindOptions) -> Result<Vec<FindMatch>> {
        if query.is_empty() {
            return Ok(Vec::new());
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
        let re = RegexBuilder::new(&wrapped)
            .case_insensitive(!opts.case_sensitive)
            .multi_line(true)
            .build()?;
        let text = self.text();
        let mut results = Vec::new();
        for m in re.find_iter(&text) {
            let line = self.rope.byte_to_line(m.start());
            let line_start = self.rope.line_to_byte(line);
            let col = text[line_start..m.start()].chars().count();
            results.push(FindMatch {
                start_byte: m.start(),
                end_byte: m.end(),
                line: line + 1,
                column: col + 1,
            });
        }
        Ok(results)
    }

    pub fn replace_all(&mut self, query: &str, replacement: &str, opts: &FindOptions) -> Result<usize> {
        let matches = self.find_all(query, opts)?;
        if matches.is_empty() {
            return Ok(0);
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
        let re = RegexBuilder::new(&wrapped)
            .case_insensitive(!opts.case_sensitive)
            .multi_line(true)
            .build()?;
        let current = self.text();
        let count = matches.len();
        let next = if opts.use_regex {
            re.replace_all(&current, replacement).into_owned()
        } else {
            re.replace_all(&current, regex::NoExpand(replacement))
                .into_owned()
        };
        self.set_text(&next);
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn preserves_crlf_undo_redo_and_find_replace() {
        let tmp = tempdir().unwrap();
        let p = tmp.path().join("main.ts");
        fs::write(&p, "const app = 1;\r\nconst other = app;\r\n").unwrap();

        let mut doc = Document::open(&p).unwrap();
        assert_eq!(doc.line_ending, LineEnding::Crlf);
        assert_eq!(doc.language.id, "typescript");
        assert!(!doc.is_dirty());

        let hits = doc.find_all("app", &FindOptions::default()).unwrap();
        assert_eq!(hits.len(), 2);

        let replaced = doc
            .replace_all("app", "gles", &FindOptions { whole_word: true, ..Default::default() })
            .unwrap();
        assert_eq!(replaced, 2);
        assert!(doc.is_dirty());
        assert!(doc.text().contains("const gles = 1;"));

        assert!(doc.undo());
        assert!(!doc.is_dirty());
        assert!(doc.redo());
        assert!(doc.is_dirty());

        doc.save().unwrap();
        assert!(!doc.is_dirty());
        let saved = fs::read_to_string(&p).unwrap();
        assert_eq!(saved, "const gles = 1;\r\nconst other = gles;\r\n");
    }
}
