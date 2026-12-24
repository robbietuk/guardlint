//! Inline exceptions: `# guardlint: ignore[plugin/rule] why this one is fine`.

use std::sync::LazyLock;

use regex::Regex;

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
    /// Where a comment can't go, as inside a long string, the exception above or after the whole
    /// run of lines counts.
    pub(crate) fn covers(&self, rule: &str, span: &Span, runs: &[Run]) -> bool {
        if !self.rules.iter().any(|name| name == rule) {
            return false;
        }
        let covers =
            |line: usize| line == self.line || line == self.span.line || Some(line) == self.comment;
        let whole_file = (span.line, span.column, span.end_line, span.end_column) == (1, 1, 1, 1);
        covers(span.line)
            || covers(span.end_line)
            || (whole_file && self.at_top)
            || runs
                .iter()
                .any(|run| run.has_no_other_place(span) && (covers(run.first) || covers(run.last)))
    }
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
        let from_last = TextRange::new(before, token.end());
        before = token.end();
        let is_joined =
            !(is_line_end && open.is_empty()) && source[from_last].contains(['\n', '\r']);
        if is_joined {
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
        let line_start = source[..start].rfind('\n').map_or(0, |at| at + 1);
        let before = &source[line_start..start];
        let alone = before.trim_start_matches('\u{feff}').trim().is_empty();
        found.push(Ignore {
            rules,
            reason: if directives::gives_reason(reason) {
                reason.to_string()
            } else {
                String::new()
            },
            line: if alone {
                next_line(source, span.line, |text| !text.starts_with('#')).unwrap_or(span.line)
            } else {
                span.line
            },
            comment: if alone {
                next_line(source, span.line, |text| {
                    COMMENT.find(text).is_none_or(|found| found.start() > 0)
                })
            } else {
                None
            },
            span,
            at_top,
        });
    }
    found
}

/// The next line after `line` that is not blank and that `wanted` accepts.
fn next_line(source: &str, line: usize, wanted: impl Fn(&str) -> bool) -> Option<usize> {
    source
        .lines()
        .enumerate()
        .skip(line)
        .map(|(index, text)| (index + 1, text.trim()))
        .find(|(_, text)| !text.is_empty() && wanted(text))
        .map(|(line, _)| line)
}
