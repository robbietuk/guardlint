use std::hash::{DefaultHasher, Hash, Hasher};

use serde::{Deserialize, Serialize};

use crate::place;

/// Where something is in a file. Lines and columns start at 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Span {
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
}

impl Span {
    /// Rules point at an empty range at the start for what is true of the whole file.
    pub(crate) fn is_whole_file(&self) -> bool {
        (self.line, self.column, self.end_line, self.end_column) == (1, 1, 1, 1)
    }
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
    /// False when this only may be what the rule is about, because a type is not known.
    pub certain: bool,
    /// What to do instead.
    pub help: String,
    /// The function or class around it, and the code of its statement. This is what gets recorded, since
    /// line numbers change with every edit. For a problem with an exception, the line of that
    /// exception too. Empty for a file that could not be checked.
    #[serde(skip)]
    pub place: String,
    /// The line of code where it starts, or a part of that when it is very long. Empty for what is about a
    /// whole file or one that could not be read.
    #[serde(skip)]
    pub code: String,
    /// Whether a comment can make an exception for it. `help` says so when it can't.
    #[serde(skip)]
    pub can_except: bool,
}

impl Finding {
    /// A number for its rule and [`place`](Self::place), which stays the same when lines move or a formatter runs.
    /// Not to be kept for long, since another version of guardlint may give another one.
    pub fn id(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        (&self.rule, place::key(&self.place)).hash(&mut hasher);
        hasher.finish()
    }
}
