//! Inline exceptions: `# guardlint: ignore[plugin/rule] why this one is fine`.

use std::sync::LazyLock;

use regex::Regex;

use crate::ast::token::{TokenKind, Tokens};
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
    /// The line the exception covers.
    pub line: usize,
}

impl Ignore {
    /// An exception covers a finding that starts or ends on its line.
    pub fn covers(&self, rule: &str, span: &Span) -> bool {
        (span.line == self.line || span.end_line == self.line)
            && self.rules.iter().any(|name| name == rule)
    }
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
    for token in tokens.iter().filter(|t| t.kind() == TokenKind::Comment) {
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
