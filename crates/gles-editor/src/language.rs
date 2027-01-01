use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageInfo {
    /// 与 gpui-component Tree-sitter 语言标识对齐的名称。
    pub id: &'static str,
    pub display_name: &'static str,
    pub line_comment: Option<&'static str>,
}

impl LanguageInfo {
    pub const fn plain_text() -> Self {
        Self {
            id: "text",
            display_name: "纯文本",
            line_comment: None,
        }
    }
}

pub fn detect_language(path: &Path) -> LanguageInfo {
    if let Some(file_name) = path.file_name().and_then(|n| n.to_str()) {
        let lower = file_name.to_ascii_lowercase();
        if lower == "makefile" || lower == "gnumakefile" {
            return LanguageInfo {
                id: "make",
                display_name: "Makefile",
                line_comment: Some("#"),
            };
        }
        if lower == "cmakelists.txt" {
            return LanguageInfo {
                id: "cmake",
                display_name: "CMake",
                line_comment: Some("#"),
            };
        }
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "rs" => LanguageInfo {
            id: "rust",
            display_name: "Rust",
            line_comment: Some("//"),
        },
        "ts" | "mts" | "cts" => LanguageInfo {
            id: "typescript",
            display_name: "TypeScript",
            line_comment: Some("//"),
        },
        "tsx" => LanguageInfo {
            id: "tsx",
            display_name: "TypeScript JSX",
            line_comment: Some("//"),
        },
        "js" | "mjs" | "cjs" | "jsx" => LanguageInfo {
            id: "javascript",
            display_name: "JavaScript",
            line_comment: Some("//"),
        },
        "go" => LanguageInfo {
            id: "go",
            display_name: "Go",
            line_comment: Some("//"),
        },
        "py" | "pyi" => LanguageInfo {
            id: "python",
            display_name: "Python",
            line_comment: Some("#"),
        },
        "json" | "jsonc" => LanguageInfo {
            id: "json",
            display_name: "JSON",
            line_comment: Some("//"),
        },
        "toml" => LanguageInfo {
            id: "toml",
            display_name: "TOML",
            line_comment: Some("#"),
        },
        "yaml" | "yml" => LanguageInfo {
            id: "yaml",
            display_name: "YAML",
            line_comment: Some("#"),
        },
        "md" | "markdown" => LanguageInfo {
            id: "markdown",
            display_name: "Markdown",
            line_comment: None,
        },
        "html" | "htm" | "xml" | "svg" => LanguageInfo {
            id: "html",
            display_name: "HTML/XML",
            line_comment: None,
        },
        "css" | "scss" => LanguageInfo {
            id: "css",
            display_name: "CSS",
            line_comment: None,
        },
        "c" | "h" => LanguageInfo {
            id: "c",
            display_name: "C",
            line_comment: Some("//"),
        },
        "cpp" | "cc" | "cxx" | "hpp" | "hxx" => LanguageInfo {
            id: "cpp",
            display_name: "C++",
            line_comment: Some("//"),
        },
        "cs" => LanguageInfo {
            id: "csharp",
            display_name: "C#",
            line_comment: Some("//"),
        },
        "java" => LanguageInfo {
            id: "java",
            display_name: "Java",
            line_comment: Some("//"),
        },
        "sh" | "bash" | "zsh" => LanguageInfo {
            id: "bash",
            display_name: "Shell",
            line_comment: Some("#"),
        },
        "sql" => LanguageInfo {
            id: "sql",
            display_name: "SQL",
            line_comment: Some("--"),
        },
        "lua" => LanguageInfo {
            id: "lua",
            display_name: "Lua",
            line_comment: Some("--"),
        },
        "diff" | "patch" => LanguageInfo {
            id: "diff",
            display_name: "Diff",
            line_comment: None,
        },
        "cmake" => LanguageInfo {
            id: "cmake",
            display_name: "CMake",
            line_comment: Some("#"),
        },
        "mk" => LanguageInfo {
            id: "make",
            display_name: "Makefile",
            line_comment: Some("#"),
        },
        "ps1" | "psm1" | "psd1" => basic("PowerShell", "#"),
        "rb" | "rake" => basic("Ruby", "#"),
        "kt" | "kts" => basic("Kotlin", "//"),
        "swift" => basic("Swift", "//"),
        "php" => basic("PHP", "//"),
        "dart" => basic("Dart", "//"),
        "r" | "jl" | "pl" | "pm" | "ex" | "exs" | "nim" | "cr" | "coffee" | "tf" | "env"
        | "conf" | "properties" => basic("代码", "#"),
        "hs" | "elm" | "ada" | "adb" => basic("代码", "--"),
        "clj" | "lisp" | "scm" | "asm" | "ini" => basic("代码", ";"),
        "txt" | "log" | "csv" | "tsv" | "rst" => LanguageInfo::plain_text(),
        "" if !matches!(
            path.file_name().and_then(|p| p.to_str()),
            Some("Dockerfile" | "Containerfile" | "Gemfile" | "Rakefile" | ".env")
        ) =>
        {
            LanguageInfo::plain_text()
        }
        "" => basic("脚本", "#"),
        _ => basic("代码", "//"),
    }
}

fn basic(display_name: &'static str, comment: &'static str) -> LanguageInfo {
    LanguageInfo {
        id: "basic",
        display_name,
        line_comment: Some(comment),
    }
}
