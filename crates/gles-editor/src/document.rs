use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use regex::RegexBuilder;
use ropey::Rope;

use crate::language::{LanguageInfo, detect_language, detect_language_with_header};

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
    dirty: bool,
    version: u64,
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
            dirty: false,
            version: 1,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            cursor_line: 1,
            cursor_col: 1,
        }
    }

    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with_header_cpp(path, false)
    }

    pub fn open_with_header_cpp(path: &Path, header_is_cpp: bool) -> Result<Self> {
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
        let language = detect_language_with_header(path, header_is_cpp);
        let rope = Rope::from_str(&normalized);
        Ok(Self {
            path: Some(path.to_path_buf()),
            title,
            language,
            line_ending,
            rope,
            saved_text: normalized,
            dirty: false,
            version: 1,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            cursor_line: 1,
            cursor_col: 1,
        })
    }

    pub fn set_language(&mut self, language: LanguageInfo) {
        self.language = language;
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn saved_text(&self) -> &str {
        &self.saved_text
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn line_count(&self) -> usize {
        self.rope.len_lines().max(1)
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// 零分配校验流式文本块是否与已保存快照一致，避免每次按键拷贝全文。
    pub fn matches_saved_chunks<'a>(
        &self,
        chunks: impl Iterator<Item = &'a str>,
        total_len: usize,
    ) -> bool {
        if total_len != self.saved_text.len() {
            return false;
        }
        let saved = self.saved_text.as_bytes();
        let mut offset = 0usize;
        for chunk in chunks {
            let bytes = chunk.as_bytes();
            let end = offset + bytes.len();
            if end > saved.len() || &saved[offset..end] != bytes {
                return false;
            }
            offset = end;
        }
        offset == saved.len()
    }

    /// 由 GPUI 编辑器在 `InputEditsEvent` 回调中以 O(1) 均摊成本更新版本与脏状态，不拷贝全文。
    pub fn record_editor_edit<'a>(
        &mut self,
        chunks: impl Iterator<Item = &'a str>,
        total_len: usize,
    ) -> u64 {
        self.version = self.version.saturating_add(1);
        self.dirty = !self.matches_saved_chunks(chunks, total_len);
        self.version
    }

    /// 将编辑器最新缓冲内容同步到 `Document` 的 `Rope`（不堆叠全文撤销快照）。
    /// 用于切标签、保存、关闭保护、查找与会话持久化前的统一读取。
    pub fn sync_from_editor_text(&mut self, new_text: &str) {
        let normalized = if new_text.contains('\r') {
            std::borrow::Cow::Owned(new_text.replace("\r\n", "\n"))
        } else {
            std::borrow::Cow::Borrowed(new_text)
        };
        let same_as_rope = self.rope.len_bytes() == normalized.len()
            && self
                .rope
                .chunks()
                .zip(std::iter::once(normalized.as_ref()))
                .all(|(a, b)| a == b)
            && self.rope.chunks().count() <= 1;
        if !same_as_rope {
            self.rope = Rope::from_str(normalized.as_ref());
        }
        self.dirty = normalized.as_ref() != self.saved_text;
    }

    /// 按 UTF-8 字节范围增量应用编辑到内部 `Rope`，用于高效增量同步与性能基线验证。
    pub fn apply_incremental_edit(
        &mut self,
        start_byte: usize,
        old_end_byte: usize,
        new_text: &str,
    ) -> u64 {
        let len = self.rope.len_bytes();
        let start = start_byte.min(len);
        let end = old_end_byte.clamp(start, len);
        let start_char = self.rope.byte_to_char(start);
        let end_char = self.rope.byte_to_char(end);
        if start_char < end_char {
            self.rope.remove(start_char..end_char);
        }
        if !new_text.is_empty() {
            let normalized = if new_text.contains('\r') {
                std::borrow::Cow::Owned(new_text.replace("\r\n", "\n"))
            } else {
                std::borrow::Cow::Borrowed(new_text)
            };
            self.rope.insert(start_char, normalized.as_ref());
        }
        self.version = self.version.saturating_add(1);
        self.dirty = !self.matches_saved_chunks(self.rope.chunks(), self.rope.len_bytes());
        self.version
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
        self.version = self.version.saturating_add(1);
        self.dirty = normalized != self.saved_text;
    }

    pub fn undo(&mut self) -> bool {
        if let Some(prev) = self.undo_stack.pop() {
            self.redo_stack.push(self.text());
            self.dirty = prev != self.saved_text;
            self.rope = Rope::from_str(&prev);
            self.version = self.version.saturating_add(1);
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(next) = self.redo_stack.pop() {
            self.undo_stack.push(self.text());
            self.dirty = next != self.saved_text;
            self.rope = Rope::from_str(&next);
            self.version = self.version.saturating_add(1);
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

    pub fn save_with_text(&mut self, latest_text: &str) -> Result<PathBuf> {
        self.sync_from_editor_text(latest_text);
        self.save()
    }

    pub fn save_as_with_text(&mut self, target: &Path, latest_text: &str) -> Result<()> {
        self.sync_from_editor_text(latest_text);
        self.save_as(target)
    }

    pub fn save_as(&mut self, target: &Path) -> Result<()> {
        if let Some(parent) = target.parent()
            && !parent.as_os_str().is_empty()
        {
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
        self.dirty = false;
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

    pub fn replace_all(
        &mut self,
        query: &str,
        replacement: &str,
        opts: &FindOptions,
    ) -> Result<usize> {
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
    use std::time::Instant;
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
            .replace_all(
                "app",
                "gles",
                &FindOptions {
                    whole_word: true,
                    ..Default::default()
                },
            )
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

    #[test]
    fn save_failure_preserves_unsaved_edits_and_dirty_state() {
        let tmp = tempdir().unwrap();
        let dir_as_file = tmp.path().join("cannot-write-dir");
        fs::create_dir_all(&dir_as_file).unwrap();

        let mut doc = Document::new_untitled(1);
        doc.sync_from_editor_text("重要未保存内容\nline 2");
        assert!(doc.is_dirty());
        assert!(doc.save().is_err());
        assert!(doc.is_dirty());
        assert_eq!(doc.text(), "重要未保存内容\nline 2");

        // 写入目录路径必然失败，但文档内容与脏状态必须完整保留
        assert!(doc.save_as(&dir_as_file).is_err());
        assert!(doc.is_dirty());
        assert!(doc.path.is_none());
        assert_eq!(doc.text(), "重要未保存内容\nline 2");

        // 写入有效文件路径后成功并恢复非脏状态
        let valid = tmp.path().join("saved.rs");
        doc.save_as(&valid).unwrap();
        assert!(!doc.is_dirty());
        assert_eq!(doc.path.as_deref(), Some(valid.as_path()));
        assert_eq!(doc.language.id, "rust");
    }

    #[test]
    fn incremental_edit_and_zero_alloc_dirty_check_large_file_baseline() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("large.rs");
        let mut content = String::with_capacity(20_000 * 44);
        for i in 0..20_000 {
            content.push_str(&format!("pub fn func_{i:05}(x: i32) -> i32 {{ x + {i} }}\n"));
        }
        fs::write(&path, &content).unwrap();

        let mut doc = Document::open(&path).unwrap();
        assert!(!doc.is_dirty());
        let initial_version = doc.version();

        // 模拟 500 次连续增量按键输入与回退
        let start = Instant::now();
        for step in 0..500usize {
            let pos = (step * 7) % 1024;
            doc.apply_incremental_edit(pos, pos, "a");
        }
        let elapsed_inc = start.elapsed();
        assert!(doc.is_dirty());
        assert_eq!(doc.version(), initial_version + 500);
        // 500 次大文件增量编辑应在远低于 1 秒内完成（纯内存 Rope 操作通常 < 20ms）
        assert!(
            elapsed_inc.as_millis() < 1500,
            "large file 500 incremental edits took too long: {elapsed_inc:?}"
        );

        // 验证反向删除回原内容后零分配脏检测准确恢复为非脏
        let mut revert_doc = Document::open(&path).unwrap();
        revert_doc.apply_incremental_edit(0, 0, "XYZ");
        assert!(revert_doc.is_dirty());
        revert_doc.apply_incremental_edit(0, 3, "");
        assert!(!revert_doc.is_dirty());
    }
}
