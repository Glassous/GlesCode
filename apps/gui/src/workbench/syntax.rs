use super::*;
use gpui::HighlightStyle;
use gpui_component::input::{FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, Rope};
use std::ops::Range;

pub(super) fn install(state: &mut EditorState, doc: &Document, cx: &mut Context<EditorState>) {
    match doc.language.id {
        "sql" => {
            state.set_highlighter_factory(
                std::rc::Rc::new(|_| Some(Box::new(SqlHighlighter { text: Rope::new() }))),
                cx,
            );
        }
        "csharp" => {
            state.set_highlighter_factory(
                std::rc::Rc::new(|_| Some(Box::new(CSharpHighlighter { text: Rope::new() }))),
                cx,
            );
        }
        "basic" => {
            let comment = doc.language.line_comment.unwrap_or("//");
            state.set_highlighter_factory(
                std::rc::Rc::new(move |_| {
                    Some(Box::new(Basic {
                        comment,
                        text: Rope::new(),
                    }))
                }),
                cx,
            );
        }
        _ => {}
    }
}

fn apply_spans(
    range: &Range<usize>,
    spans: Vec<(Range<usize>, &'static str)>,
    theme: &dyn HighlightStyleResolver,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut out = Vec::with_capacity(spans.len() * 2 + 1);
    let mut pos = range.start;
    for (span, kind) in spans {
        let start = range.start + span.start;
        if pos < start {
            out.push((pos..start, HighlightStyle::default()));
        }
        pos = range.start + span.end;
        out.push((start..pos, theme.style(kind).unwrap_or_default()));
    }
    if pos < range.end {
        out.push((pos..range.end, HighlightStyle::default()));
    }
    out
}

/// 零外部解析表的高精度 SQL 词法高亮器（替代 13 MB 的 tree-sitter-sql 静态状态表）。
struct SqlHighlighter {
    text: Rope,
}

impl InputHighlighter for SqlHighlighter {
    fn language(&self) -> SharedString {
        "sql".into()
    }
    fn update(
        &mut self,
        _: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        self.text = text.clone();
    }
    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        vec![]
    }
    fn styles(
        &self,
        range: &Range<usize>,
        theme: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let Ok(slice) = self.text.try_slice(range.clone()) else {
            return vec![(range.clone(), HighlightStyle::default())];
        };
        apply_spans(range, sql_tokens(&slice.to_string()), theme)
    }
}

fn sql_tokens(text: &str) -> Vec<(Range<usize>, &'static str)> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let start = i;
        let rest = &text[i..];
        let first = rest.chars().next().unwrap();
        i += first.len_utf8();

        let color = if rest.starts_with("--") || first == '#' {
            i = start + rest.find('\n').unwrap_or(rest.len());
            "comment"
        } else if let Some(after_open) = rest.strip_prefix("/*") {
            i = start + after_open.find("*/").map_or(rest.len(), |n| n + 4);
            "comment"
        } else if first == '\'' {
            let mut chars = text[i..].char_indices().peekable();
            let mut closed = false;
            while let Some((off, ch)) = chars.next() {
                if ch == '\'' {
                    if chars.peek().is_some_and(|&(_, next)| next == '\'') {
                        chars.next();
                        continue;
                    }
                    i += off + 1;
                    closed = true;
                    break;
                }
            }
            if !closed {
                i = text.len();
            }
            "string"
        } else if matches!(first, '"' | '`') {
            for ch in text[i..].chars() {
                i += ch.len_utf8();
                if ch == first || ch == '\n' {
                    break;
                }
            }
            "property"
        } else if first.is_ascii_digit() {
            for ch in text[i..]
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_'))
            {
                i += ch.len_utf8();
            }
            "number"
        } else if first.is_alphabetic() || matches!(first, '_' | '@' | '$') {
            for ch in text[i..]
                .chars()
                .take_while(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$'))
            {
                i += ch.len_utf8();
            }
            let word = &text[start..i];
            if first == '@' || first == '$' {
                "variable"
            } else {
                let upper = word.to_ascii_uppercase();
                match upper.as_str() {
                    "SELECT" | "FROM" | "WHERE" | "INSERT" | "INTO" | "VALUES" | "UPDATE"
                    | "SET" | "DELETE" | "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "TABLE"
                    | "INDEX" | "VIEW" | "DATABASE" | "SCHEMA" | "TRIGGER" | "PROCEDURE"
                    | "FUNCTION" | "AS" | "DISTINCT" | "ALL" | "UNION" | "INTERSECT" | "EXCEPT"
                    | "JOIN" | "INNER" | "LEFT" | "RIGHT" | "FULL" | "OUTER" | "CROSS" | "ON"
                    | "USING" | "GROUP" | "ORDER" | "BY" | "ASC" | "DESC" | "HAVING" | "LIMIT"
                    | "OFFSET" | "FETCH" | "NEXT" | "ROWS" | "ONLY" | "AND" | "OR" | "NOT"
                    | "IN" | "IS" | "LIKE" | "ILIKE" | "BETWEEN" | "EXISTS" | "CASE" | "WHEN"
                    | "THEN" | "ELSE" | "END" | "PRIMARY" | "FOREIGN" | "KEY" | "REFERENCES"
                    | "UNIQUE" | "CHECK" | "DEFAULT" | "CONSTRAINT" | "NULL" | "TRUE" | "FALSE"
                    | "BEGIN" | "COMMIT" | "ROLLBACK" | "TRANSACTION" | "WITH" | "RECURSIVE"
                    | "RETURNING" | "OVER" | "PARTITION" | "WINDOW" | "EXPLAIN" | "ANALYZE"
                    | "GRANT" | "REVOKE" | "IF" | "REPLACE" | "CONFLICT" | "DO" | "NOTHING"
                    | "CASCADE" | "RESTRICT" | "AUTOINCREMENT" | "IDENTITY" | "TEMP"
                    | "TEMPORARY" => "keyword",
                    "INT" | "INTEGER" | "BIGINT" | "SMALLINT" | "TINYINT" | "SERIAL"
                    | "BIGSERIAL" | "FLOAT" | "DOUBLE" | "REAL" | "DECIMAL" | "NUMERIC"
                    | "BOOLEAN" | "BOOL" | "CHAR" | "VARCHAR" | "NVARCHAR" | "TEXT" | "CLOB"
                    | "BLOB" | "BYTEA" | "BINARY" | "VARBINARY" | "DATE" | "TIME" | "DATETIME"
                    | "TIMESTAMP" | "TIMESTAMPTZ" | "INTERVAL" | "UUID" | "JSON" | "JSONB"
                    | "XML" | "ARRAY" => "type",
                    _ if text[i..].trim_start().starts_with('(') => "function",
                    _ => continue,
                }
            }
        } else {
            continue;
        };
        spans.push((start..i, color));
    }
    spans
}

/// 零外部解析表的高精度 C# 词法高亮与括号块折叠器（替代 5.2 MB 的 tree-sitter-c-sharp 静态状态表）。
struct CSharpHighlighter {
    text: Rope,
}

impl InputHighlighter for CSharpHighlighter {
    fn language(&self) -> SharedString {
        "csharp".into()
    }
    fn update(
        &mut self,
        _: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        self.text = text.clone();
    }
    fn fold_ranges(&self, text: &Rope) -> Vec<FoldRange> {
        brace_fold_ranges(&text.to_string())
    }
    fn styles(
        &self,
        range: &Range<usize>,
        theme: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let Ok(slice) = self.text.try_slice(range.clone()) else {
            return vec![(range.clone(), HighlightStyle::default())];
        };
        apply_spans(range, csharp_tokens(&slice.to_string()), theme)
    }
}

fn brace_fold_ranges(text: &str) -> Vec<FoldRange> {
    let mut stack: Vec<usize> = Vec::new();
    let mut ranges = Vec::new();
    let mut line = 0usize;
    let mut in_str = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    let mut escaped = false;
    let bytes = text.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            in_line_comment = false;
            in_str = false;
            escaped = false;
            i += 1;
            continue;
        }
        if in_line_comment {
            i += 1;
            continue;
        }
        if in_block_comment {
            if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if in_str {
            if !escaped && b == b'"' {
                in_str = false;
            }
            escaped = !escaped && b == b'\\';
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            in_line_comment = true;
            i += 2;
        } else if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            in_block_comment = true;
            i += 2;
        } else if b == b'"' {
            in_str = true;
            escaped = false;
            i += 1;
        } else if b == b'{' {
            stack.push(line);
            i += 1;
        } else if b == b'}' {
            if let Some(start_line) = stack.pop()
                && line > start_line
            {
                ranges.push(FoldRange {
                    start_line,
                    end_line: line,
                });
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    ranges
}

fn csharp_tokens(text: &str) -> Vec<(Range<usize>, &'static str)> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let start = i;
        let rest = &text[i..];
        let first = rest.chars().next().unwrap();
        i += first.len_utf8();

        let color = if rest.starts_with("//") {
            i = start + rest.find('\n').unwrap_or(rest.len());
            "comment"
        } else if let Some(after_open) = rest.strip_prefix("/*") {
            i = start + after_open.find("*/").map_or(rest.len(), |n| n + 4);
            "comment"
        } else if first == '#' {
            i = start + rest.find('\n').unwrap_or(rest.len());
            "preproc"
        } else if rest.starts_with("@\"") || rest.starts_with("$@\"") || rest.starts_with("@$\"") {
            let prefix_len = if rest.starts_with("@\"") { 2 } else { 3 };
            i = start + prefix_len;
            let mut chars = text[i..].char_indices().peekable();
            let mut closed = false;
            while let Some((off, ch)) = chars.next() {
                if ch == '"' {
                    if chars.peek().is_some_and(|&(_, next)| next == '"') {
                        chars.next();
                        continue;
                    }
                    i += off + 1;
                    closed = true;
                    break;
                }
            }
            if !closed {
                i = text.len();
            }
            "string"
        } else if first == '"' || (first == '$' && rest.starts_with("$\"")) || first == '\'' {
            let quote = if first == '\'' { '\'' } else { '"' };
            if first == '$' {
                i += 1;
            }
            let mut escaped = false;
            for ch in text[i..].chars() {
                i += ch.len_utf8();
                if !escaped && (ch == quote || ch == '\n') {
                    break;
                }
                escaped = !escaped && ch == '\\';
            }
            "string"
        } else if first.is_ascii_digit() {
            for ch in text[i..]
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_'))
            {
                i += ch.len_utf8();
            }
            "number"
        } else if first.is_alphabetic() || matches!(first, '_' | '@') {
            for ch in text[i..]
                .chars()
                .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            {
                i += ch.len_utf8();
            }
            let word = &text[start..i];
            match word {
                "abstract" | "as" | "async" | "await" | "base" | "break" | "case" | "catch"
                | "checked" | "class" | "const" | "continue" | "default" | "delegate" | "do"
                | "else" | "enum" | "event" | "explicit" | "extern" | "false" | "finally"
                | "fixed" | "for" | "foreach" | "from" | "get" | "global" | "goto" | "if"
                | "implicit" | "in" | "init" | "interface" | "internal" | "is" | "lock"
                | "nameof" | "namespace" | "new" | "notnull" | "null" | "operator" | "out"
                | "override" | "params" | "partial" | "private" | "protected" | "public"
                | "readonly" | "record" | "ref" | "required" | "return" | "sealed" | "select"
                | "set" | "sizeof" | "stackalloc" | "static" | "struct" | "switch" | "this"
                | "throw" | "true" | "try" | "typeof" | "unchecked" | "unsafe" | "using"
                | "var" | "virtual" | "volatile" | "when" | "where" | "while" | "with"
                | "yield" => "keyword",
                "bool" | "byte" | "sbyte" | "char" | "decimal" | "double" | "float" | "int"
                | "uint" | "nint" | "nuint" | "long" | "ulong" | "short" | "ushort" | "object"
                | "string" | "dynamic" | "void" => "type",
                _ if text[i..].starts_with('(') => "function",
                _ if first.is_ascii_uppercase() => "type",
                _ => continue,
            }
        } else {
            continue;
        };
        spans.push((start..i, color));
    }
    spans
}

struct Basic {
    comment: &'static str,
    text: Rope,
}
impl InputHighlighter for Basic {
    fn language(&self) -> SharedString {
        "basic".into()
    }
    fn update(
        &mut self,
        _: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        self.text = text.clone();
    }
    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        vec![]
    }
    fn styles(
        &self,
        range: &Range<usize>,
        theme: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let Ok(slice) = self.text.try_slice(range.clone()) else {
            return vec![(range.clone(), HighlightStyle::default())];
        };
        apply_spans(range, tokens(&slice.to_string(), self.comment), theme)
    }
}

fn tokens(text: &str, comment: &str) -> Vec<(Range<usize>, &'static str)> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let start = i;
        let rest = &text[i..];
        let first = rest.chars().next().unwrap();
        i += first.len_utf8();
        let color = if rest.starts_with(comment) {
            i = start + rest.find('\n').unwrap_or(rest.len());
            "comment"
        } else if rest.starts_with("/*") || rest.starts_with("<#") {
            let end = if first == '/' { "*/" } else { "#>" };
            i = start + rest[2..].find(end).map_or(rest.len(), |n| n + 4);
            "comment"
        } else if matches!(first, '"' | '\'' | '`') {
            let mut escaped = false;
            for ch in text[i..].chars() {
                i += ch.len_utf8();
                if !escaped && (ch == first || ch == '\n') {
                    break;
                }
                escaped = !escaped && ch == '\\';
            }
            "string"
        } else if first.is_ascii_digit() {
            for ch in text[i..]
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_'))
            {
                i += ch.len_utf8();
            }
            "number"
        } else if first.is_alphabetic() || matches!(first, '_' | '$') {
            for ch in text[i..]
                .chars()
                .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            {
                i += ch.len_utf8();
            }
            match &text[start..i] {
                "fun" | "func" | "function" | "def" | "val" | "var" | "let" | "const"
                | "static" | "public" | "private" | "class" | "enum" | "struct" | "interface"
                | "package" | "module" | "import" | "include" | "export" | "require"
                | "extends" | "new" | "return" | "if" | "when" | "then" | "else" | "elif"
                | "end" | "do" | "for" | "foreach" | "while" | "in" | "switch" | "case"
                | "break" | "continue" | "try" | "catch" | "throw" | "async" | "await"
                | "yield" | "true" | "false" | "null" | "nil" | "param" | "using" | "void" => {
                    "keyword"
                }
                _ if first == '$' || text[i..].starts_with('(') => "function",
                _ => continue,
            }
        } else {
            continue;
        };
        spans.push((start..i, color));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_component::{
        highlighter::{HighlightTheme, SyntaxHighlighter},
        input::Rope,
    };

    #[test]
    fn fallback_preserves_unicode_boundaries() {
        for (name, code) in [
            ("a.kt", "val 变量 = \"//中文\" // 注释"),
            ("a.rb", "def 示例() # 注释"),
            ("a.ps1", "$变量 = 123 # 注释"),
        ] {
            let lang = gles_editor::detect_language(Path::new(name));
            let spans = tokens(code, lang.line_comment.unwrap());
            assert_eq!(spans.len(), 3);
            assert!(spans.iter().all(|s| code.get(s.0.clone()).is_some()));
        }
    }

    #[test]
    fn sql_and_csharp_lexers_produce_rich_highlights_and_folds() {
        let sql = "SELECT id, COUNT(*) FROM users WHERE name = 'O''Brien' -- 中文注释\n";
        let sql_spans = sql_tokens(sql);
        assert!(sql_spans.iter().any(|(_, k)| *k == "keyword"));
        assert!(sql_spans.iter().any(|(_, k)| *k == "function"));
        assert!(sql_spans.iter().any(|(_, k)| *k == "string"));
        assert!(sql_spans.iter().any(|(_, k)| *k == "comment"));
        assert!(sql_spans.iter().all(|(r, _)| sql.get(r.clone()).is_some()));

        let cs = "public class Demo {\n    string msg = @\"你好\";\n    int n = 42;\n}\n";
        let cs_spans = csharp_tokens(cs);
        assert!(cs_spans.iter().any(|(_, k)| *k == "keyword"));
        assert!(cs_spans.iter().any(|(_, k)| *k == "type"));
        assert!(cs_spans.iter().any(|(_, k)| *k == "string"));
        assert!(cs_spans.iter().any(|(_, k)| *k == "number"));
        assert!(cs_spans.iter().all(|(r, _)| cs.get(r.clone()).is_some()));
        assert_eq!(brace_fold_ranges(cs).len(), 1);
    }

    #[test]
    fn bundled_grammars_produce_colors() {
        let samples = [
            ("a.rs", "fn main() { let x = 42; }"),
            ("a.ts", "const x: number = 42;"),
            ("a.js", "const x = 42;"),
            ("a.tsx", "const x = <div />;"),
            ("a.go", "package main\nfunc main() {}"),
            ("a.py", "def run():\n    return 1"),
            ("a.toml", "name = \"demo\""),
            ("a.yaml", "name: \"demo\""),
            ("a.md", "# Hello\n\n**Bold**\n"),
            ("a.html", "<div id=\"demo\">hi</div>"),
            ("a.css", "body {color: red;}"),
            ("a.c", "int main() {return 0;}"),
            ("a.cpp", "class Demo {};"),
            ("a.sh", "echo \"demo\"\n"),
            ("a.diff", "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new\n"),
            ("a.java", "public class Demo {}"),
            ("a.lua", "local x = 42"),
            ("Makefile", "all:\n\techo \"hi\"\n# comment\n"),
            ("CMakeLists.txt", "set(X \"demo\")\n# comment\n"),
        ];
        let mut failures = vec![];
        for (name, code) in samples {
            let lang = gles_editor::detect_language(Path::new(name));
            let mut syntax = SyntaxHighlighter::new(lang.id);
            syntax.update(None, &Rope::from_str(code), None);
            for theme in [
                HighlightTheme::default_dark(),
                HighlightTheme::default_light(),
            ] {
                if !syntax
                    .styles(&(0..code.len()), &*theme)
                    .iter()
                    .any(|(_, s)| s.color.is_some())
                {
                    failures.push(name);
                }
            }
        }
        assert!(failures.is_empty(), "{failures:?}");
    }
}
