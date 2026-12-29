//! Names the place of a finding in a way that survives edits elsewhere in the file.

use ruff_source_file::UniversalNewlines;

use crate::ast::token::TokenKind;
use crate::ast::visitor::{Visitor, walk_stmt};
use crate::ast::{ExceptHandler, Stmt};
use crate::context::FileContext;
use crate::finding::Span;
use crate::ignores;
use crate::{Ranged, TextRange};

/// The code of one file, kept until its findings are final.
pub(crate) struct Places {
    lines: Vec<Line>,
    /// Outer ones first, as in `pieces`.
    scopes: Vec<Scope>,
    pieces: Vec<Piece>,
    /// The last piece of code that was put together, since many findings can be in one.
    latest: Option<((usize, usize), String)>,
}

struct Line {
    text: String,
    /// Where the comment starts, in bytes and as a column.
    comment: Option<(usize, usize)>,
}

/// Which comments are part of a place.
#[derive(Clone, Copy)]
enum Comments {
    None,
    All,
    /// All but guardlint's own exceptions.
    NoExceptions,
}

/// Code that spans several lines and is recorded as a whole.
struct Piece {
    first: usize,
    last: usize,
    /// Only findings that start on one of the lines up to this one are about the whole.
    head: usize,
}

/// A function or class.
struct Scope {
    /// With the scopes around it, as in `Repo.load`.
    name: String,
    first: usize,
    last: usize,
}

/// Longer code is cut here in the record.
const SHOWN: usize = 200;
/// Comes before the hash of the whole code when it is cut.
const CUT: &str = "... #";

impl Places {
    pub(crate) fn of(file: &FileContext) -> Self {
        let mut lines: Vec<Line> = file
            .source()
            .trim_start_matches('\u{feff}')
            .universal_newlines()
            .map(|line| Line {
                text: line.as_str().to_string(),
                comment: None,
            })
            .collect();
        for token in file.tokens() {
            if token.kind() == TokenKind::Comment {
                let span = file.span(token.range());
                if let Some(line) = lines.get_mut(span.line - 1) {
                    // A comment always ends its line.
                    let start = line.text.len().saturating_sub(file.text(token).len());
                    line.comment = Some((start, span.column));
                }
            }
        }
        let mut finder = Finder {
            file,
            around: Vec::new(),
            scopes: Vec::new(),
            pieces: Vec::new(),
        };
        finder.visit_body(&file.module().body);
        let mut scopes = finder.scopes;
        for scope in &mut scopes {
            scope.last += comments_after(&lines, scope);
        }
        Self {
            lines,
            scopes,
            pieces: finder.pieces,
            latest: None,
        }
    }

    /// The function or class around a finding, and its code. A rule may point at just the `run`
    /// of a long call, so that is the code of the whole statement or handler.
    pub(crate) fn describe(&mut self, span: &Span) -> String {
        self.describe_with(span, Comments::All)
    }

    /// The same, but in a comment, the text of an exception does not count. Otherwise another reason would
    /// make it another place.
    pub(crate) fn describe_silenced(&mut self, span: &Span) -> String {
        self.describe_with(span, Comments::NoExceptions)
    }

    /// `comments` is for a finding in a comment. For others, there are none.
    fn describe_with(&mut self, span: &Span, comments: Comments) -> String {
        let lines = lines_of(span);
        let code = if self.is_in_comment(span) {
            self.read(lines, comments)
        } else {
            let lines = self.widen(lines);
            match &self.latest {
                Some((read, code)) if *read == lines => code.clone(),
                _ => {
                    let code = self.read(lines, Comments::None);
                    self.latest = Some((lines, code.clone()));
                    code
                }
            }
        };
        let scope = self
            .scopes
            .iter()
            .rfind(|scope| (scope.first..=scope.last).contains(&span.line));
        match scope {
            Some(scope) => format!("{}: {code}", scope.name),
            None => code,
        }
    }

    /// See [`Finding::code`](crate::Finding::code).
    pub(crate) fn first_line(&self, span: &Span) -> String {
        let line = self.lines.get(span.line.saturating_sub(1));
        line.map_or_else(String::new, |line| excerpt(&line.text, span.column))
    }

    fn is_in_comment(&self, span: &Span) -> bool {
        let Some(line) = self.lines.get(span.line.saturating_sub(1)) else {
            return false;
        };
        line.comment.is_some_and(|(start, column)| {
            span.column >= column
                || (span.end_line == span.line && span.end_column > column)
                || line.text[..start].trim().is_empty()
        })
    }

    fn widen(&self, (first, last): (usize, usize)) -> (usize, usize) {
        self.pieces
            .iter()
            .rfind(|piece| (piece.first..=piece.head).contains(&first))
            .map_or((first, last), |piece| (piece.first, last.max(piece.last)))
    }

    /// Comments are left out of code, so that a reason added for one finding does not make its
    /// neighbours new.
    fn read(&self, (first, last): (usize, usize), comments: Comments) -> String {
        let mut code = self
            .lines
            .iter()
            .take(last)
            .skip(first.saturating_sub(1))
            .flat_map(|line| {
                let text = match (line.comment, comments) {
                    (Some((start, _)), Comments::None) => &line.text[..start],
                    (Some((start, _)), Comments::NoExceptions) => {
                        let comment = ignores::without_any_exception(&line.text[start..]);
                        &line.text[..start + comment.len()]
                    }
                    _ => &line.text,
                };
                text.split_whitespace()
            })
            .collect::<Vec<_>>()
            .join(" ");
        if code.is_empty() {
            return "(blank line)".to_string();
        }
        // What a formatter changes must not decide whether there is a hash, or what it is.
        let plain = without_layout(&code);
        if plain.chars().nth(SHOWN).is_some() {
            let hash = fnv1a(plain.as_bytes());
            let end = code
                .char_indices()
                .nth(SHOWN)
                .map_or(code.len(), |(end, _)| end);
            code.truncate(end);
            code = format!("{code}{CUT}{hash:016x}");
        }
        code
    }
}

/// At most this many characters of a line are shown.
const WIDTH: usize = 160;

/// Only so many bytes of a line are looked at. Otherwise many findings in one huge line would take time with the
/// square of its length.
const LOOKED_AT: usize = 4000;

/// A line without its indentation. Of a long one, this is the start, or what follows `column` if that is
/// further along but not very far.
pub(crate) fn excerpt(line: &str, column: usize) -> String {
    let whole = line.len();
    let line = &line[..line.floor_char_boundary(LOOKED_AT)];
    let code = line.trim_start();
    let is_long = line.len() < whole || code.trim_end().chars().nth(WIDTH).is_some();
    let indent = line[..line.len() - code.len()].chars().count();
    let at = column.saturating_sub(1 + indent);
    let is_far = is_long && at >= WIDTH / 2 && code.chars().nth(at).is_some();
    let from = if is_far { at } else { 0 };
    let mut rest = code.trim_end().chars().skip(from);
    let mut shown = String::from(if from > 0 { "..." } else { "" });
    shown.extend(rest.by_ref().take(WIDTH));
    if rest.next().is_some() || line.len() < whole {
        shown.push_str("...");
    }
    shown
}

/// What two places have in common when only a formatter has been at work between them. The record
/// holds the code as it was written, so that people can read it, and is compared by this.
pub(crate) fn key(place: &str) -> String {
    let is_hash = |text: &str| text.len() == 16 && text.bytes().all(|b| b.is_ascii_hexdigit());
    match place.rsplit_once(CUT) {
        // Where the code was cut depends on its layout, and the hash does not.
        Some((shown, hash)) if is_hash(hash) => {
            // Code outside of a function has no name in front, but can have a colon too, and a formatter
            // may move the spaces beside it.
            let is_name = |text: &&str| {
                text.chars()
                    .all(|it| it.is_alphanumeric() || "_.".contains(it))
            };
            let scope = shown
                .split_once(':')
                .map(|(scope, _)| scope.trim())
                .filter(is_name);
            format!("{}#{hash}", scope.unwrap_or_default())
        }
        _ => without_layout(place),
    }
}

/// Code without what a formatter may change: spaces, line breaks, brackets around a whole expression,
/// a comma before a closing bracket, and which quotes are used.
fn without_layout(code: &str) -> String {
    let mut plain = String::with_capacity(code.len());
    for letter in code.chars() {
        if matches!(letter, ')' | ']' | '}') && plain.ends_with(',') {
            plain.pop();
        }
        match letter {
            // A backslash joins lines, or stands before a quote.
            '(' | ')' | '\\' => {}
            _ if letter.is_whitespace() => {}
            '\'' => plain.push('"'),
            _ => plain.push(letter),
        }
    }
    plain
}

fn lines_of(span: &Span) -> (usize, usize) {
    // A finding that includes a line break ends before the first character of the next line.
    let ends_before = span.end_column == 1 && span.end_line > span.line;
    (span.line, span.end_line - usize::from(ends_before))
}

/// How many lines after the last statement of `scope` still belong to it, because they hold
/// comments that are indented like its body.
fn comments_after(lines: &[Line], scope: &Scope) -> usize {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let own = lines
        .get(scope.first - 1)
        .map_or(0, |line| indent(&line.text));
    lines
        .iter()
        .skip(scope.last)
        .take_while(|line| {
            let text = line.text.trim_start();
            text.is_empty() || (text.starts_with('#') && indent(&line.text) > own)
        })
        .count()
}

/// The FNV-1a hash. The standard library's may change between versions, and the record is kept.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

struct Finder<'a> {
    file: &'a FileContext<'a>,
    around: Vec<&'a str>,
    scopes: Vec<Scope>,
    pieces: Vec<Piece>,
}

impl Finder<'_> {
    fn add_piece(&mut self, range: TextRange) {
        let span = self.file.span(range);
        self.add_lines(span.line, span.end_line);
    }

    fn add_lines(&mut self, first: usize, last: usize) {
        if first < last {
            self.pieces.push(Piece {
                first,
                last,
                head: last,
            });
        }
    }

    /// Everything from the start of a block to the line before what is in it. A formatter may put
    /// brackets around a condition, so the condition alone would not stay the same.
    fn add_header(&mut self, start: impl Ranged, inside: Option<&impl Ranged>) {
        let first = self.file.span(start.range()).line;
        if let Some(inside) = inside {
            self.add_lines(first, self.file.span(inside.range()).line - 1);
        }
    }
}

impl<'a> Visitor<'a> for Finder<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        let (name, range, decorators, body) = match stmt {
            Stmt::FunctionDef(function) => (
                &function.name,
                function.range,
                &function.decorator_list,
                &function.body,
            ),
            Stmt::ClassDef(class) => (&class.name, class.range, &class.decorator_list, &class.body),
            Stmt::If(inner) => {
                self.add_header(stmt, inner.body.first());
                self.visit_body(&inner.body);
                for clause in &inner.elif_else_clauses {
                    self.add_header(clause, clause.body.first());
                    self.visit_body(&clause.body);
                }
                return;
            }
            Stmt::For(inner) => {
                self.add_header(stmt, inner.body.first());
                self.visit_body(&inner.body);
                return self.visit_body(&inner.orelse);
            }
            Stmt::While(inner) => {
                self.add_header(stmt, inner.body.first());
                self.visit_body(&inner.body);
                return self.visit_body(&inner.orelse);
            }
            Stmt::With(inner) => {
                self.add_header(stmt, inner.body.first());
                return self.visit_body(&inner.body);
            }
            Stmt::Match(inner) => {
                self.add_header(stmt, inner.cases.first());
                for case in &inner.cases {
                    self.add_header(case, case.body.first());
                    self.visit_body(&case.body);
                }
                return;
            }
            Stmt::Try(_) => return walk_stmt(self, stmt),
            // A docstring is prose, and a change in one line says nothing about the others.
            Stmt::Expr(alone) if alone.value.is_string_literal_expr() => return,
            _ => return self.add_piece(stmt.range()),
        };
        let span = self.file.span(range);
        self.around.push(name.as_str());
        self.scopes.push(Scope {
            name: self.around.join("."),
            first: span.line,
            last: span.end_line,
        });
        for decorator in decorators {
            self.add_piece(decorator.range());
        }
        self.add_header(name, body.first());
        self.visit_body(body);
        self.around.pop();
    }

    fn visit_except_handler(&mut self, handler: &'a ExceptHandler) {
        let ExceptHandler::ExceptHandler(inner) = handler;
        let span = self.file.span(inner.range);
        let body = inner
            .body
            .first()
            .map_or(span.end_line, |stmt| self.file.span(stmt.range()).line);
        self.pieces.push(Piece {
            first: span.line,
            last: span.end_line,
            head: span.line.max(body - 1),
        });
        // The type it catches is part of that already.
        self.visit_body(&inner.body);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_excerpt_of_a_long_line_has_the_finding_in_it() {
        assert_eq!(excerpt("\t  x = 1  ", 4), "x = 1");
        // One that fits is whole, wherever the finding is.
        let fits = format!("{}f(x)", "1, ".repeat(52));
        assert_eq!(fits.chars().count(), WIDTH);
        assert_eq!(excerpt(&format!("  {fits}  "), 159), fits);
        assert_eq!(excerpt(&format!("{fits}y"), 157), "...f(x)y");
        let long = format!("    x = [{}getattr(a, 'é')]", "1, ".repeat(100));
        let start = excerpt(&long, 5);
        assert!(start.starts_with("x = [1, 1") && start.ends_with("..."));
        assert_eq!(start.chars().count(), WIDTH + 3);
        assert_eq!(excerpt(&long, 310), "...getattr(a, 'é')]");
        assert_eq!(excerpt("x", 9), "x");
        let huge = "é".repeat(LOOKED_AT);
        for column in [1, LOOKED_AT / 2 + 1, LOOKED_AT] {
            assert_eq!(excerpt(&huge, column), format!("{}...", "é".repeat(WIDTH)));
        }
    }
}
