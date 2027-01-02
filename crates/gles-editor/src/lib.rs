pub mod document;
pub mod language;
pub mod local_completion;
pub mod lsp;

pub use document::{Document, FindMatch, FindOptions, LineEnding};
pub use language::{
    LanguageInfo, c_language, cpp_language, detect_language, detect_language_with_header,
    is_header_file,
};
pub use local_completion::{
    LocalCompletionItem, LocalItemKind, collect_local_completions, word_prefix_before,
};
pub use lsp::{
    LspClient, LspEvent, LspServerConfig, LspSession, byte_offset_to_utf16_position,
    file_uri_to_path, normalize_definition_response, path_to_file_uri,
    utf16_position_to_byte_offset,
};
