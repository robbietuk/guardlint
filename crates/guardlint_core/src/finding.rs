use serde::{Deserialize, Serialize};

/// Where something is in a file. Lines and columns start at 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Span {
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
}

/// One broken rule, in one place.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Finding {
    /// Relative to the project root, with forward slashes on every platform.
    pub path: String,
    #[serde(flatten)]
    pub span: Span,
    /// `plugin/rule`.
    pub rule: String,
    /// What is wrong here.
    pub message: String,
    /// What to do instead.
    pub help: String,
}
