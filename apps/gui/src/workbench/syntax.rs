use super::*;
use gpui::HighlightStyle;
use gpui_component::input::{FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, Rope};
use std::ops::Range;

pub(super) fn install(state: &mut EditorState, doc: &Document, cx: &mut Context<EditorState>) {
    if doc.language.id == "basic" {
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
        let mut out = Vec::new();
        let mut pos = range.start;
        for (span, kind) in tokens(&slice.to_string(), self.comment) {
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
            ("a.cs", "class Demo { string x = \"demo\"; }"),
            ("a.sh", "echo \"demo\"\n"),
            ("a.sql", "SELECT 42 FROM users;"),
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
