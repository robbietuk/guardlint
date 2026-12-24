//! Inline exceptions: `# guardlint: ignore[plugin/rule] why this one is fine`.

use std::sync::LazyLock;

use regex::Regex;
use ruff_source_file::UniversalNewlines;

use crate::ast::token::{TokenKind, Tokens};
use crate::directives;
use crate::finding::Span;
use crate::{Ranged, TextRange, TextSize};

static COMMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"#\s*guardlint:\s*ignore(?:\[(?<rules>[^\]]*)\])?(?<reason>.*)")
        .expect("the pattern is valid")
});

#[derive(Debug, Clone)]
pub(crate) struct Ignore {
    pub rules: Vec<String>,
    /// Empty when none was given.
    pub reason: String,
    pub span: Span,
    /// The line of code the exception is about.
    pub line: usize,
    /// The comment right below an exception that has its own line.
    comment: Option<usize>,
    /// Whether no code comes before it, so that it can speak for the whole file.
    at_top: bool,
}

impl Ignore {
    /// An exception covers a finding that starts or ends on its line. One above the code also
    /// covers the comment right below it, which may have no other place for one.
    ///
    /// `places` are the lines where an exception for the finding can be.
    pub(crate) fn covers(&self, rule: &str, span: &Span, places: &[usize]) -> bool {
        if !self.rules.iter().any(|name| name == rule) {
            return false;
        }
        let whole_file = (span.line, span.column, span.end_line, span.end_column) == (1, 1, 1, 1);
        (whole_file && self.at_top)
            || places.iter().any(|&line| {
                line == self.line || line == self.span.line || Some(line) == self.comment
            })
    }
}

/// The lines that a finding is on. Where a comment can't go, as inside a long string, that
/// includes the first and last line of the whole run.
pub(crate) fn places(found: &Span, runs: &[Run]) -> Vec<usize> {
    let mut places = vec![found.line, found.end_line];
    // They are in order and do not overlap.
    let at = runs.partition_point(|run| run.last < found.line);
    if let Some(run) = runs.get(at)
        && run.has_no_other_place(found)
    {
        places.extend([run.first, run.last]);
    }
    places
}

/// Lines that belong together because each but the last ends inside a string or with a backslash,
/// so that only the last can end with a comment.
#[derive(Debug)]
pub(crate) struct Run {
    first: usize,
    last: usize,
    /// Each string in it that spans lines.
    strings: Vec<Span>,
}

impl Run {
    /// Whether a finding is on a line that can't have an exception, or in a long string. Code on
    /// the first or last line can be told apart, since each has its own place for one.
    fn has_no_other_place(&self, found: &Span) -> bool {
        let start = (found.line, found.column);
        (self.first < found.line && found.line < self.last)
            || self.strings.iter().any(|string| {
                (string.line, string.column) <= start
                    && start < (string.end_line, string.end_column)
            })
    }
}

pub(crate) fn runs(source: &str, tokens: &Tokens, span_of: impl Fn(TextRange) -> Span) -> Vec<Run> {
    let mut found: Vec<Run> = Vec::new();
    // An f-string is many tokens, and can hold another.
    let mut open = Vec::new();
    let mut before = TextSize::default();
    for token in tokens {
        let string = match token.kind() {
            TokenKind::String => Some(token.range()),
            TokenKind::FStringStart | TokenKind::TStringStart => {
                open.push(token.start());
                None
            }
            TokenKind::FStringEnd | TokenKind::TStringEnd => {
                open.pop().map(|start| TextRange::new(start, token.end()))
            }
            _ => None,
        };
        let is_line_end = matches!(
            token.kind(),
            TokenKind::Newline | TokenKind::NonLogicalNewline
        );
        // What comes between two tokens is spaces, and backslashes at the ends of lines.
        let end = if is_line_end && open.is_empty() {
            token.start()
        } else {
            token.end()
        };
        let from_last = TextRange::new(before, end);
        before = token.end();
        if source[from_last].contains(['\n', '\r']) {
            let span = span_of(from_last);
            match found.last_mut() {
                Some(run) if run.last == span.line => run.last = span.end_line,
                _ => found.push(Run {
                    first: span.line,
                    last: span.end_line,
                    strings: Vec::new(),
                }),
            }
        }
        if let Some(string) = string.map(&span_of)
            && string.line != string.end_line
            && let Some(run) = found.last_mut()
        {
            run.strings.push(string);
        }
    }
    found
}

pub(crate) fn find(
    source: &str,
    tokens: &Tokens,
    span_of: impl Fn(TextRange) -> Span,
) -> Vec<Ignore> {
    if !source.contains("guardlint:") {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut at_top = true;
    let below_each_line = below_each_line(source);
    for token in tokens {
        if token.kind() != TokenKind::Comment {
            // A docstring is not code yet.
            at_top &= matches!(
                token.kind(),
                TokenKind::String | TokenKind::Newline | TokenKind::NonLogicalNewline
            );
            continue;
        }
        let Some(captures) = COMMENT.captures(&source[token.range()]) else {
            continue;
        };
        let rules = captures
            .name("rules")
            .map_or("", |rules| rules.as_str())
            .split(',')
            .map(str::trim)
            .filter(|rule| !rule.is_empty())
            .map(ToString::to_string)
            .collect();
        let reason =
            captures["reason"].trim_matches(|c: char| c.is_whitespace() || "-:,".contains(c));
        let span = span_of(token.range());
        let start = usize::from(token.range().start());
        let line_start = source[..start].rfind(['\n', '\r']).map_or(0, |at| at + 1);
        let before = &source[line_start..start];
        let alone = before.trim_start_matches('\u{feff}').trim().is_empty();
        let below = alone.then(|| below_each_line[span.line]);
        found.push(Ignore {
            rules,
            reason: if directives::gives_reason(reason) {
                reason.to_string()
            } else {
                String::new()
            },
            line: below.map_or(span.line, |below| below.code.unwrap_or(span.line)),
            comment: below.and_then(|below| below.comment),
            span,
            at_top,
        });
    }
    found
}

/// What an exception on its own line can be about.
#[derive(Clone, Copy, Default)]
struct Below {
    /// The next line of code.
    code: Option<usize>,
    /// The next line that is not blank and not another exception.
    comment: Option<usize>,
}

/// What is below each line, counted from 1.
fn below_each_line(source: &str) -> Vec<Below> {
    let lines: Vec<&str> = source
        .universal_newlines()
        .map(|line| line.as_str())
        .collect();
    let mut found = vec![Below::default(); lines.len() + 1];
    for line in (1..lines.len()).rev() {
        let mut below = found[line + 1];
        let text = lines[line].trim();
        if !text.is_empty() {
            if !text.starts_with('#') {
                below.code = Some(line + 1);
            }
            if COMMENT.find(text).is_none_or(|found| found.start() > 0) {
                below.comment = Some(line + 1);
            }
        }
        found[line] = below;
    }
    found
}
