//! Inline exceptions: `# guardlint: ignore[plugin/rule] why this one is fine`.

use std::sync::LazyLock;

use regex::Regex;

use crate::ast::token::{TokenKind, Tokens};
use crate::directives;
use crate::finding::Span;
use crate::{Ranged, TextRange};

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
    /// Whether no code comes before it, so that it can speak for the whole file.
    at_top: bool,
}

impl Ignore {
    /// An exception covers a finding that starts or ends on its line. One above the code also
    /// covers the comments between it and the code, which have no other place for it.
    ///
    /// `strings` holds the lines of each string that spans several. A comment can't go inside
    /// one, so what is found there counts as being on its first and last line too.
    pub(crate) fn covers(&self, rule: &str, span: &Span, strings: &[(usize, usize)]) -> bool {
        if !self.rules.iter().any(|name| name == rule) {
            return false;
        }
        let own_line = self.span.line.min(self.line);
        let covered = own_line..=self.line;
        let whole_file = (span.line, span.column, span.end_line, span.end_column) == (1, 1, 1, 1);
        covered.contains(&span.line)
            || covered.contains(&span.end_line)
            || (whole_file && self.at_top)
            || strings.iter().any(|(first, last)| {
                (*first..=*last).contains(&span.line)
                    && (covered.contains(first) || covered.contains(last))
            })
    }
}

/// The first and last line of each string that spans several lines. An f-string is many tokens,
/// and can hold another.
pub(crate) fn long_strings(
    tokens: &Tokens,
    span_of: impl Fn(TextRange) -> Span,
) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut open = Vec::new();
    for token in tokens {
        let range = match token.kind() {
            TokenKind::String => token.range(),
            TokenKind::FStringStart | TokenKind::TStringStart => {
                open.push(token.start());
                continue;
            }
            TokenKind::FStringEnd | TokenKind::TStringEnd => {
                let Some(start) = open.pop() else { continue };
                TextRange::new(start, token.end())
            }
            _ => continue,
        };
        let span = span_of(range);
        if span.line != span.end_line {
            found.push((span.line, span.end_line));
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
        let rules = captures.name("rules").map_or_else(Vec::new, |rules| {
            rules
                .as_str()
                .split(',')
                .map(|rule| rule.trim().to_string())
                .filter(|rule| !rule.is_empty())
                .collect()
        });
        let reason = captures["reason"]
            .trim_matches(|c: char| c.is_whitespace() || "-:,".contains(c))
            .to_string();
        let reason = if directives::gives_reason(&reason) {
            reason
        } else {
            String::new()
        };
        let span = span_of(token.range());
        let start = usize::from(token.range().start());
        let line_start = source[..start].rfind('\n').map_or(0, |at| at + 1);
        let alone = source[line_start..start].trim().is_empty();
        found.push(Ignore {
            rules,
            reason,
            line: if alone {
                next_code_line(source, span.line)
            } else {
                span.line
            },
            span,
            at_top,
        });
    }
    found
}

/// A comment on its own line covers the next line that holds code.
fn next_code_line(source: &str, comment_line: usize) -> usize {
    source
        .lines()
        .enumerate()
        .skip(comment_line)
        .find(|(_, text)| {
            let text = text.trim();
            !text.is_empty() && !text.starts_with('#')
        })
        .map_or(comment_line, |(index, _)| index + 1)
}
