//! Inline exceptions: `# guardlint: ignore[plugin/rule] why this one is fine`.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::ast::token::{Token, TokenKind, Tokens};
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
    /// The line of code the exception is about, or the first of several.
    pub line: usize,
    /// The last line of the statement below an exception that has a line to itself.
    last_line: usize,
    /// Whether no code comes before it, so that it can speak for the whole file.
    at_top: bool,
}

impl Ignore {
    /// An exception covers a finding that starts or ends on its line. One above the code covers
    /// what starts in the statement below it, and the comments in between, which have no other
    /// place for it.
    ///
    /// `strings` holds the lines of each string that spans several. A comment can't go inside
    /// one, so what is found there counts as being on its first and last line too.
    pub(crate) fn covers(&self, rule: &str, span: &Span, strings: &[(usize, usize)]) -> bool {
        if !self.rules.iter().any(|name| name == rule) {
            return false;
        }
        let own_line = self.span.line.min(self.line);
        let covered = own_line..=self.last_line;
        covered.contains(&span.line)
            // Not the whole statement, since what surrounds it may end where it does.
            || (own_line..=self.line).contains(&span.end_line)
            || (span.is_whole_file() && self.at_top)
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

fn rules_in<'t>(exception: &Captures<'t>) -> impl Iterator<Item = &'t str> {
    exception
        .name("rules")
        .map_or("", |rules| rules.as_str())
        .split(',')
        .map(str::trim)
        .filter(|rule| !rule.is_empty())
}

/// The comment without an exception for one of the `active` rules, and without its reason.
pub(crate) fn without_exception<'t>(comment: &'t str, active: &[&str]) -> &'t str {
    COMMENT
        .captures(comment)
        .filter(|found| rules_in(found).any(|rule| active.contains(&rule)))
        .and_then(|found| found.get(0))
        .map_or(comment, |exception| &comment[..exception.start()])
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
    let mut in_statement = false;
    for (index, token) in tokens.iter().enumerate() {
        if token.kind() != TokenKind::Comment {
            // A docstring is not code yet.
            at_top &= matches!(
                token.kind(),
                TokenKind::String | TokenKind::Newline | TokenKind::NonLogicalNewline
            );
            in_statement = token.kind() != TokenKind::Newline
                && (in_statement || !between_statements(token.kind()));
            continue;
        }
        let Some(captures) = COMMENT.captures(&source[token.range()]) else {
            continue;
        };
        let rules = rules_in(&captures).map(ToString::to_string).collect();
        let reason =
            captures["reason"].trim_matches(|c: char| c.is_whitespace() || "-:,".contains(c));
        let span = span_of(token.range());
        let start = usize::from(token.range().start());
        let line_start = source[..start].rfind('\n').map_or(0, |at| at + 1);
        let alone = source[line_start..start]
            .trim_start_matches('\u{feff}')
            .trim()
            .is_empty();
        let (line, last_line) = if !alone {
            (span.line, span.line)
        } else if in_statement {
            let line = next_code_line(source, span.line);
            (line, line)
        } else {
            next_statement(&tokens[index..], &span_of).unwrap_or((span.line, span.line))
        };
        found.push(Ignore {
            rules,
            reason: if directives::gives_reason(reason) {
                reason.to_string()
            } else {
                String::new()
            },
            line,
            last_line,
            span,
            at_top,
        });
    }
    found
}

fn between_statements(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Comment
            | TokenKind::NonLogicalNewline
            | TokenKind::Newline
            | TokenKind::Indent
            | TokenKind::Dedent
    )
}

/// The first and last line of the statement that `tokens` start with. That is the header of one
/// with a body, such as `if` or `def`, with the decorators above it.
fn next_statement(tokens: &[Token], span_of: impl Fn(TextRange) -> Span) -> Option<(usize, usize)> {
    let mut rest = tokens.iter();
    let mut first_line = None;
    loop {
        let start = rest.find(|token| !between_statements(token.kind()))?;
        if start.kind() == TokenKind::EndOfFile {
            return None;
        }
        let first_line = *first_line.get_or_insert_with(|| span_of(start.range()).line);
        let last = rest
            .by_ref()
            .take_while(|token| token.kind() != TokenKind::Newline)
            .last()
            .unwrap_or(start);
        if start.kind() != TokenKind::At {
            return Some((first_line, span_of(last.range()).end_line));
        }
    }
}

/// The next line that holds code. Used inside a statement, where a comment is about one line.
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
