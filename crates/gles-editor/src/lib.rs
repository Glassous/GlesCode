pub mod document;
pub mod language;
pub mod lsp;

pub use document::{Document, FindMatch, FindOptions, LineEnding};
pub use language::{LanguageInfo, detect_language};
pub use lsp::{LspClient, LspServerConfig};
