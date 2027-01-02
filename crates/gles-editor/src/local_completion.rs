use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalItemKind {
    Keyword,
    Word,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalCompletionItem {
    pub label: String,
    pub kind: LocalItemKind,
    pub detail: &'static str,
}

fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

/// 提取光标前的标识符前缀及其起始 UTF-8 字节位置。
pub fn word_prefix_before(text: &str, cursor_byte: usize) -> (&str, usize) {
    let clamped = cursor_byte.min(text.len());
    let mut start = clamped;
    while start > 0 {
        let Some(prev) = text[..start].chars().next_back() else {
            break;
        };
        if is_ident_char(prev) {
            start -= prev.len_utf8();
        } else {
            break;
        }
    }
    (&text[start..clamped], start)
}

fn keywords_for_language(language_id: &str) -> &'static [&'static str] {
    match language_id {
        "rust" => &[
            "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
            "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod",
            "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super",
            "trait", "true", "type", "unsafe", "use", "where", "while", "Option", "Result", "Some",
            "None", "Ok", "Err", "String", "Vec", "HashMap",
        ],
        "python" => &[
            "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
            "elif", "else", "except", "False", "finally", "for", "from", "global", "if", "import",
            "in", "is", "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return",
            "True", "try", "while", "with", "yield", "self", "dict", "list", "str", "int", "float",
        ],
        "javascript" | "javascriptreact" | "typescript" | "typescriptreact" | "tsx" => &[
            "async", "await", "break", "case", "catch", "class", "const", "continue", "default",
            "delete", "else", "enum", "export", "extends", "false", "finally", "for", "from",
            "function", "if", "implements", "import", "in", "instanceof", "interface", "let",
            "new", "null", "private", "protected", "public", "readonly", "return", "static",
            "super", "switch", "this", "throw", "true", "try", "type", "typeof", "undefined",
            "var", "void", "while", "yield", "Promise", "Record", "Array", "string", "number",
            "boolean",
        ],
        "c" | "cpp" => &[
            "auto", "bool", "break", "case", "catch", "char", "class", "const", "constexpr",
            "continue", "default", "delete", "do", "double", "else", "enum", "explicit", "extern",
            "false", "float", "for", "if", "include", "inline", "int", "long", "namespace", "new",
            "nullptr", "override", "private", "protected", "public", "return", "short", "signed",
            "sizeof", "static", "struct", "switch", "template", "this", "throw", "true", "try",
            "typedef", "typename", "union", "unsigned", "using", "virtual", "void", "volatile",
            "while", "size_t", "uint32_t", "int64_t", "std",
        ],
        _ => &[],
    }
}

/// 零依赖本地词语补全：当 LSP 未配置、尚在索引、启动失败或项目受限时兜底生效。
/// 大文件时优先扫描光标附近窗口以保持按键低延迟。
pub fn collect_local_completions(
    current_text: &str,
    cursor_byte: usize,
    language_id: &str,
    extra_texts: &[&str],
    limit: usize,
) -> Vec<LocalCompletionItem> {
    let (prefix, prefix_start) = word_prefix_before(current_text, cursor_byte);
    let prefix_lower = prefix.to_ascii_lowercase();

    let mut scores: HashMap<String, (u8, usize, LocalItemKind)> = HashMap::new();

    let mut consider = |word: &str, distance: usize, kind: LocalItemKind| {
        if word.len() < 2 || word == prefix || word.chars().all(|c| c.is_ascii_digit()) {
            return;
        }
        let rank = if prefix.is_empty() {
            2u8
        } else if word.starts_with(prefix) {
            0u8
        } else if word.to_ascii_lowercase().starts_with(&prefix_lower) {
            1u8
        } else if prefix.len() >= 2 && word.to_ascii_lowercase().contains(&prefix_lower) {
            2u8
        } else {
            return;
        };
        let entry = scores
            .entry(word.to_string())
            .or_insert((rank, distance, kind.clone()));
        if rank < entry.0 || (rank == entry.0 && distance < entry.1) {
            *entry = (rank, distance, kind);
        }
    };

    for &kw in keywords_for_language(language_id) {
        consider(kw, 50_000, LocalItemKind::Keyword);
    }

    // 对超大文件裁剪到光标周围 128KB 窗口，避免单次补全阻塞输入线程
    const MAX_SCAN_HALF: usize = 64 * 1024;
    let clamped_cursor = cursor_byte.min(current_text.len());
    let mut scan_start = clamped_cursor.saturating_sub(MAX_SCAN_HALF);
    while scan_start > 0 && !current_text.is_char_boundary(scan_start) {
        scan_start -= 1;
    }
    let mut scan_end = (clamped_cursor + MAX_SCAN_HALF).min(current_text.len());
    while scan_end < current_text.len() && !current_text.is_char_boundary(scan_end) {
        scan_end += 1;
    }
    let window_slice = &current_text[scan_start..scan_end];
    scan_identifiers(window_slice, |start, end, token| {
        let abs_start = scan_start + start;
        let abs_end = scan_start + end;
        // 排除光标处正在输入的半截词本身
        if abs_start == prefix_start && abs_end == clamped_cursor {
            return;
        }
        let dist = abs_start.abs_diff(prefix_start);
        consider(token, dist, LocalItemKind::Word);
    });

    // 补充同语言其他已打开标签的标识符（每个最多扫描前 32KB）
    for extra in extra_texts.iter().take(6) {
        let mut cap = extra.len().min(32 * 1024);
        while cap > 0 && !extra.is_char_boundary(cap) {
            cap -= 1;
        }
        scan_identifiers(&extra[..cap], |_, _, token| {
            consider(token, 100_000, LocalItemKind::Word);
        });
    }

    let mut ranked: Vec<(String, u8, usize, LocalItemKind)> = scores
        .into_iter()
        .map(|(label, (rank, dist, kind))| (label, rank, dist, kind))
        .collect();
    ranked.sort_by(|a, b| {
        a.1.cmp(&b.1)
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.0.len().cmp(&b.0.len()))
            .then_with(|| a.0.cmp(&b.0))
    });
    ranked.truncate(limit);
    ranked
        .into_iter()
        .map(|(label, _, _, kind)| {
            let detail = match kind {
                LocalItemKind::Keyword => "关键字",
                LocalItemKind::Word => "本地词语",
            };
            LocalCompletionItem {
                label,
                kind,
                detail,
            }
        })
        .collect()
}

fn scan_identifiers(text: &str, mut on_token: impl FnMut(usize, usize, &str)) {
    let mut start: Option<usize> = None;
    for (idx, ch) in text.char_indices() {
        if is_ident_char(ch) {
            if start.is_none() {
                start = Some(idx);
            }
        } else if let Some(s) = start.take() {
            on_token(s, idx, &text[s..idx]);
        }
    }
    if let Some(s) = start {
        on_token(s, text.len(), &text[s..]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_prefix_ranked_words_and_keywords_including_unicode() {
        let code = "struct Theme { accent: u32, accent_text: u32 }\nlet 中文变量 = 1;\nfn demo() { let x = ac }";
        let cursor = code.rfind("ac").unwrap() + 2;
        let items = collect_local_completions(code, cursor, "rust", &[], 20);
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"accent"));
        assert!(labels.contains(&"accent_text"));
        // 精确前缀匹配应排在首位附近
        assert!(labels[0] == "accent" || labels[0] == "accent_text");

        let cn_code = "let 中文变量 = 1;\nlet y = 中文";
        let cn_items = collect_local_completions(cn_code, cn_code.len(), "rust", &[], 10);
        assert_eq!(cn_items[0].label, "中文变量");
    }
}
