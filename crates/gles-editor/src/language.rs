use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageInfo {
    /// 与 gpui-component Tree-sitter 语法高亮标识对齐的名称。
    pub id: &'static str,
    /// 标准 LSP textDocument.languageId 标识。
    pub lsp_id: &'static str,
    /// 对应的语言服务器配置分组键（如 "rust" / "python" / "typescript" / "clangd"）。
    pub lsp_server_group: Option<&'static str>,
    pub display_name: &'static str,
    pub line_comment: Option<&'static str>,
}

impl LanguageInfo {
    pub const fn plain_text() -> Self {
        Self {
            id: "text",
            lsp_id: "plaintext",
            lsp_server_group: None,
            display_name: "纯文本",
            line_comment: None,
        }
    }
}

pub const fn c_language() -> LanguageInfo {
    LanguageInfo {
        id: "c",
        lsp_id: "c",
        lsp_server_group: Some("c_cpp"),
        display_name: "C",
        line_comment: Some("//"),
    }
}

pub const fn cpp_language() -> LanguageInfo {
    LanguageInfo {
        id: "cpp",
        lsp_id: "cpp",
        lsp_server_group: Some("c_cpp"),
        display_name: "C++",
        line_comment: Some("//"),
    }
}

pub fn is_header_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("h"))
}

pub fn detect_language(path: &Path) -> LanguageInfo {
    detect_language_with_header(path, false)
}

pub fn detect_language_with_header(path: &Path, header_is_cpp: bool) -> LanguageInfo {
    if let Some(file_name) = path.file_name().and_then(|n| n.to_str()) {
        let lower = file_name.to_ascii_lowercase();
        if lower == "makefile" || lower == "gnumakefile" {
            return LanguageInfo {
                id: "make",
                lsp_id: "makefile",
                lsp_server_group: None,
                display_name: "Makefile",
                line_comment: Some("#"),
            };
        }
        if lower == "cmakelists.txt" {
            return LanguageInfo {
                id: "cmake",
                lsp_id: "cmake",
                lsp_server_group: None,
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
            lsp_id: "rust",
            lsp_server_group: Some("rust"),
            display_name: "Rust",
            line_comment: Some("//"),
        },
        "ts" | "mts" | "cts" => LanguageInfo {
            id: "typescript",
            lsp_id: "typescript",
            lsp_server_group: Some("js_ts"),
            display_name: "TypeScript",
            line_comment: Some("//"),
        },
        "tsx" => LanguageInfo {
            id: "tsx",
            lsp_id: "typescriptreact",
            lsp_server_group: Some("js_ts"),
            display_name: "TypeScript JSX",
            line_comment: Some("//"),
        },
        "js" | "mjs" | "cjs" => LanguageInfo {
            id: "javascript",
            lsp_id: "javascript",
            lsp_server_group: Some("js_ts"),
            display_name: "JavaScript",
            line_comment: Some("//"),
        },
        "jsx" => LanguageInfo {
            id: "javascript",
            lsp_id: "javascriptreact",
            lsp_server_group: Some("js_ts"),
            display_name: "JavaScript JSX",
            line_comment: Some("//"),
        },
        "go" => LanguageInfo {
            id: "go",
            lsp_id: "go",
            lsp_server_group: None,
            display_name: "Go",
            line_comment: Some("//"),
        },
        "py" | "pyi" => LanguageInfo {
            id: "python",
            lsp_id: "python",
            lsp_server_group: Some("python"),
            display_name: "Python",
            line_comment: Some("#"),
        },
        "json" | "jsonc" => LanguageInfo {
            id: "json",
            lsp_id: "json",
            lsp_server_group: None,
            display_name: "JSON",
            line_comment: Some("//"),
        },
        "toml" => LanguageInfo {
            id: "toml",
            lsp_id: "toml",
            lsp_server_group: None,
            display_name: "TOML",
            line_comment: Some("#"),
        },
        "yaml" | "yml" => LanguageInfo {
            id: "yaml",
            lsp_id: "yaml",
            lsp_server_group: None,
            display_name: "YAML",
            line_comment: Some("#"),
        },
        "md" | "markdown" => LanguageInfo {
            id: "markdown",
            lsp_id: "markdown",
            lsp_server_group: None,
            display_name: "Markdown",
            line_comment: None,
        },
        "html" | "htm" | "xml" | "svg" => LanguageInfo {
            id: "html",
            lsp_id: "html",
            lsp_server_group: None,
            display_name: "HTML/XML",
            line_comment: None,
        },
        "css" | "scss" => LanguageInfo {
            id: "css",
            lsp_id: "css",
            lsp_server_group: None,
            display_name: "CSS",
            line_comment: None,
        },
        "c" => c_language(),
        "h" => {
            if header_is_cpp {
                cpp_language()
            } else {
                c_language()
            }
        }
        "cpp" | "cc" | "cxx" | "hpp" | "hxx" | "hh" => cpp_language(),
        "cs" => LanguageInfo {
            id: "csharp",
            lsp_id: "csharp",
            lsp_server_group: None,
            display_name: "C#",
            line_comment: Some("//"),
        },
        "java" => LanguageInfo {
            id: "java",
            lsp_id: "java",
            lsp_server_group: None,
            display_name: "Java",
            line_comment: Some("//"),
        },
        "sh" | "bash" | "zsh" => LanguageInfo {
            id: "bash",
            lsp_id: "shellscript",
            lsp_server_group: None,
            display_name: "Shell",
            line_comment: Some("#"),
        },
        "sql" => LanguageInfo {
            id: "sql",
            lsp_id: "sql",
            lsp_server_group: None,
            display_name: "SQL",
            line_comment: Some("--"),
        },
        "lua" => LanguageInfo {
            id: "lua",
            lsp_id: "lua",
            lsp_server_group: None,
            display_name: "Lua",
            line_comment: Some("--"),
        },
        "diff" | "patch" => LanguageInfo {
            id: "diff",
            lsp_id: "diff",
            lsp_server_group: None,
            display_name: "Diff",
            line_comment: None,
        },
        "cmake" => LanguageInfo {
            id: "cmake",
            lsp_id: "cmake",
            lsp_server_group: None,
            display_name: "CMake",
            line_comment: Some("#"),
        },
        "mk" => LanguageInfo {
            id: "make",
            lsp_id: "makefile",
            lsp_server_group: None,
            display_name: "Makefile",
            line_comment: Some("#"),
        },
        "ps1" | "psm1" | "psd1" => basic("powershell", "PowerShell", "#"),
        "rb" | "rake" => basic("ruby", "Ruby", "#"),
        "kt" | "kts" => basic("kotlin", "Kotlin", "//"),
        "swift" => basic("swift", "Swift", "//"),
        "php" => basic("php", "PHP", "//"),
        "dart" => basic("dart", "Dart", "//"),
        "r" | "jl" | "pl" | "pm" | "ex" | "exs" | "nim" | "cr" | "coffee" | "tf" | "env"
        | "conf" | "properties" => basic("plaintext", "代码", "#"),
        "hs" | "elm" | "ada" | "adb" => basic("plaintext", "代码", "--"),
        "clj" | "lisp" | "scm" | "asm" | "ini" => basic("plaintext", "代码", ";"),
        "txt" | "log" | "csv" | "tsv" | "rst" => LanguageInfo::plain_text(),
        "" if !matches!(
            path.file_name().and_then(|p| p.to_str()),
            Some("Dockerfile" | "Containerfile" | "Gemfile" | "Rakefile" | ".env")
        ) =>
        {
            LanguageInfo::plain_text()
        }
        "" => basic("shellscript", "脚本", "#"),
        _ => basic("plaintext", "代码", "//"),
    }
}

fn basic(lsp_id: &'static str, display_name: &'static str, comment: &'static str) -> LanguageInfo {
    LanguageInfo {
        id: "basic",
        lsp_id,
        lsp_server_group: None,
        display_name,
        line_comment: Some(comment),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_focus_languages_and_header_override() {
        let cases = [
            ("lib.rs", false, "rust", "rust", Some("rust")),
            ("app.py", false, "python", "python", Some("python")),
            ("stub.pyi", false, "python", "python", Some("python")),
            ("index.js", false, "javascript", "javascript", Some("js_ts")),
            ("App.jsx", false, "javascript", "javascriptreact", Some("js_ts")),
            ("main.ts", false, "typescript", "typescript", Some("js_ts")),
            ("View.tsx", false, "tsx", "typescriptreact", Some("js_ts")),
            ("core.c", false, "c", "c", Some("c_cpp")),
            ("util.h", false, "c", "c", Some("c_cpp")),
            ("util.h", true, "cpp", "cpp", Some("c_cpp")),
            ("engine.cpp", false, "cpp", "cpp", Some("c_cpp")),
            ("engine.hpp", false, "cpp", "cpp", Some("c_cpp")),
        ];
        for (file, h_cpp, exp_id, exp_lsp, exp_group) in cases {
            let info = detect_language_with_header(Path::new(file), h_cpp);
            assert_eq!(info.id, exp_id, "id mismatch for {file}");
            assert_eq!(info.lsp_id, exp_lsp, "lsp_id mismatch for {file}");
            assert_eq!(info.lsp_server_group, exp_group, "group mismatch for {file}");
        }
        assert!(is_header_file(Path::new("foo/bar.H")));
        assert!(!is_header_file(Path::new("foo/bar.hpp")));
    }
}
