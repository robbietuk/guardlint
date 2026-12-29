//! Inline exceptions: `# guardlint: ignore[plugin/rule] why this one is fine`.

use std::sync::LazyLock;

use regex::{Captures, Regex};
use ruff_source_file::UniversalNewlines;

use crate::ast::token::{Token, TokenKind, Tokens};
use crate::directives;
use crate::finding::Span;
use crate::{Ranged, TextRange, TextSize};

/// Where another exception starts in the reason of the first.
static ANOTHER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"#\s*guardlint:\s*ignore\b").expect("the pattern is valid"));

static COMMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"#\s*guardlint:\s*ignore(?:\s*\[(?<rules>[^\]]*)\])?(?<reason>.*)")
        .expect("the pattern is valid")
});

#[derive(Debug, Clone)]
pub(crate) struct Ignore {
    pub rules: Vec<String>,
    /// Empty when none was given.
    pub reason: String,
    pub span: Span,
    /// Whether the comment has another exception, which does nothing.
    pub has_another: bool,
    /// The line of code the exception is about, or the first of several.
    pub line: usize,
    /// The first line that it covers: where the brackets opened that its own line closes.
    first_line: usize,
    /// The last line of the statement below an exception that has a line to itself.
    last_line: usize,
    /// The comment right below an exception that has its own line.
    comment: Option<usize>,
    /// The column where it starts, if it has a line to itself but stands behind something else in its
    /// comment.
    behind: Option<usize>,
    /// Whether no code comes before it, so that it can speak for the whole file.
    at_top: bool,
}

impl Ignore {
    /// The lines of code that it is about.
    pub(crate) fn code(&self) -> Span {
        Span {
            line: self.line,
            column: 1,
            end_line: self.last_line,
            end_column: 2,
        }
    }

    /// An exception covers a finding that starts or ends on its line. One above the code covers
    /// what starts in the statement below it, and the comment right below it, which may have no
    /// other place for one.
    ///
    /// `places` are the lines where an exception for the finding can be.
    pub(crate) fn covers(&self, rule: &str, span: &Span, places: &[usize]) -> bool {
        if !self.rules.iter().any(|name| name == rule) {
            return false;
        }
        (span.is_whole_file() && self.at_top)
            || (self.first_line..=self.last_line).contains(&span.line)
            // Not the whole statement, since what surrounds it may end where it does.
            || places.iter().any(|&line| {
                line == self.line || line == self.span.line || Some(line) == self.comment
            })
    }

    /// Whether a finding is in what the exception stands behind. Then the exception is about that,
    /// and says nothing about what is below. The exception itself may have the banned word too, in
    /// the name of the rule or in the reason, which doesn't tell what it is about.
    pub(crate) fn is_about(&self, span: &Span) -> bool {
        self.is_in_comment(span) && self.behind.is_some_and(|start| span.column < start)
    }

    /// Whether a finding is in the same comment.
    pub(crate) fn is_in_comment(&self, span: &Span) -> bool {
        self.span.line == span.line && self.span.column <= span.column
    }

    /// Whether an exception that covers both findings is about a statement in the block `outer`, and
    /// not about the block, which only ends on the same line. `ends` are the lines where statements end.
    pub(crate) fn is_only_about(&self, inner: &Span, outer: &Span, ends: &[usize]) -> bool {
        let first_end = ends[ends.partition_point(|&end| end < outer.line)..].first();
        !(self.first_line..=self.last_line).contains(&outer.line)
            && inner.end_line <= outer.end_line
            && first_end.is_some_and(|&end| end < inner.line)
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
        // A rule in Python can give a line without saying what on it.
        let is_line = found.column == 1 && start == (found.end_line, found.end_column);
        (self.first < found.line && found.line < self.last)
            || self.strings.iter().any(|string| {
                if is_line {
                    return (string.line..=string.end_line).contains(&found.line);
                }
                (string.line, string.column) <= start
                    && start < (string.end_line, string.end_column)
            })
    }
}

/// The lines where a statement ends, or the header of one with a body.
pub(crate) fn statement_ends(tokens: &Tokens, span_of: impl Fn(TextRange) -> Span) -> Vec<usize> {
    tokens
        .iter()
        .filter(|token| token.kind() == TokenKind::Newline)
        .map(|token| span_of(token.range()).line)
        .collect()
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

fn rules_in<'t>(exception: &Captures<'t>) -> impl Iterator<Item = &'t str> {
    exception
        .name("rules")
        .map_or("", |rules| rules.as_str())
        .split(',')
        .map(str::trim)
        .filter(|rule| !rule.is_empty())
}

/// The text without the exception that it ends with, if any.
pub(crate) fn without_any_exception(text: &str) -> &str {
    COMMENT
        .find(text)
        .map_or(text, |exception| &text[..exception.start()])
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
    let below_each_line = below_each_line(source);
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
        let another = ANOTHER.find(&captures["reason"]);
        let end = another.map_or(captures["reason"].len(), |other| other.start());
        let reason = captures["reason"][..end]
            .trim_matches(|c: char| c.is_whitespace() || "-:,".contains(c));
        let span = span_of(token.range());
        let start = usize::from(token.range().start());
        let line_start = source[..start].rfind(['\n', '\r']).map_or(0, |at| at + 1);
        let before = &source[line_start..start];
        let alone = before.trim_start_matches('\u{feff}').trim().is_empty();
        let below = alone.then(|| below_each_line[span.line]);
        let own_line = (span.line, span.line);
        let (line, last_line) = match below {
            None => own_line,
            // Inside a statement, a comment is about one line.
            Some(below) if in_statement => below.code.map_or(own_line, |line| (line, line)),
            Some(_) => next_statement(&tokens[index..], &span_of).unwrap_or(own_line),
        };
        let first_line = match below {
            None => opened_on(&tokens[..index], &span_of)
                .or_else(|| wrapped_on(tokens, index, &span_of))
                .unwrap_or(line),
            Some(_) => line,
        };
        let own_start = start + captures.get(0).map_or(0, |own| own.start());
        let behind = (alone && own_start > start)
            .then(|| span.column + source[start..own_start].chars().count());
        found.push(Ignore {
            first_line,
            rules,
            reason: if directives::gives_reason(reason) {
                reason.to_string()
            } else {
                String::new()
            },
            has_another: another.is_some(),
            line,
            last_line,
            comment: below.and_then(|below| below.comment),
            span,
            behind,
            at_top,
        });
    }
    found
}

/// The line where the brackets opened that the last line of `before` starts by closing. A formatter
/// puts `)` on a line of its own when it splits a statement, and the comment stays behind it.
fn opened_on(before: &[Token], span_of: impl Fn(TextRange) -> Span) -> Option<usize> {
    let is_line_end = |token: &Token| {
        matches!(
            token.kind(),
            TokenKind::Newline | TokenKind::NonLogicalNewline
        )
    };
    let is_close = |kind| matches!(kind, TokenKind::Rpar | TokenKind::Rsqb | TokenKind::Rbrace);
    let is_open = |kind| matches!(kind, TokenKind::Lpar | TokenKind::Lsqb | TokenKind::Lbrace);
    let mut first = None;
    let mut end = before.len();
    // The line where one bracket opened can start by closing another, as in `) == second(`.
    while let Some(line_end) = before[..end].iter().rposition(is_line_end) {
        let start = line_end + 1;
        let closing = before[start..end]
            .iter()
            .take_while(|token| is_close(token.kind()))
            .count();
        if closing == 0 {
            break;
        }
        let mut depth = 0_usize;
        let bracket = before[..start + closing].iter().rposition(|token| {
            if is_close(token.kind()) {
                depth += 1;
            } else if is_open(token.kind()) {
                depth = depth.saturating_sub(1);
                return depth == 0;
            }
            false
        });
        let Some(bracket) = bracket else {
            break;
        };
        first = Some(span_of(before[bracket].range()).line);
        end = bracket;
    }
    first
}

/// The line where the brackets opened that hold nothing but the line of the comment at `index`. That
/// is what a formatter makes of `name: Type = None  # ...` when it is too long.
fn wrapped_on(
    tokens: &[Token],
    index: usize,
    span_of: impl Fn(TextRange) -> Span,
) -> Option<usize> {
    let is_line_end = |token: &Token| token.kind() == TokenKind::NonLogicalNewline;
    let after = tokens[index + 1..].iter().find(|token| !is_line_end(token));
    if after.is_none_or(|token| token.kind() != TokenKind::Rpar) {
        return None;
    }
    let bracket = tokens[..index]
        .iter()
        .rposition(is_line_end)
        .and_then(|line_end| line_end.checked_sub(1))?;
    // After a name or another bracket, it is a call, and what is called is not about the comment.
    let is_wrapper = tokens[bracket].kind() == TokenKind::Lpar
        && tokens[..bracket].last().is_some_and(|before| {
            let kind = before.kind();
            matches!(kind, TokenKind::Equal | TokenKind::Return)
                || kind.as_augmented_assign_operator().is_some()
        });
    is_wrapper.then(|| {
        opened_on(&tokens[..bracket], &span_of)
            .unwrap_or_else(|| span_of(tokens[bracket].range()).line)
    })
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
