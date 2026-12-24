//! Names the place of a finding in a way that survives edits elsewhere in the file.

use ruff_source_file::UniversalNewlines;

use crate::ast::visitor::{Visitor, walk_except_handler, walk_stmt};
use crate::ast::{ExceptHandler, Expr, Pattern, Stmt};
use crate::context::FileContext;
use crate::finding::Span;
use crate::{Ranged, TextRange};

/// The code of one file, kept until its findings are final.
pub(crate) struct Places {
    source: Vec<String>,
    scopes: Vec<Scope>,
    /// The first and last line of each piece of code that spans several, outer ones first.
    pieces: Vec<(usize, usize)>,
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

impl Places {
    pub(crate) fn of(file: &FileContext) -> Self {
        let source: Vec<String> = file
            .source()
            .trim_start_matches('\u{feff}')
            .universal_newlines()
            .map(|line| line.as_str().to_string())
            .collect();
        let mut finder = Finder {
            file,
            around: Vec::new(),
            scopes: Vec::new(),
            pieces: Vec::new(),
        };
        finder.visit_body(&file.module().body);
        let mut scopes = finder.scopes;
        for scope in &mut scopes {
            scope.last += comments_after(&source, scope);
        }
        Self {
            source,
            scopes,
            pieces: finder.pieces,
        }
    }

    /// The function or class around a finding, and its lines of code. A rule may point at just the
    /// `run` of a long call, so these are the lines of the whole statement or handler.
    pub(crate) fn describe(&self, span: &Span) -> String {
        let (first, last) = self.lines_of(span);
        let mut code = self
            .source
            .iter()
            .take(last)
            .skip(first.saturating_sub(1))
            .flat_map(|line| line.split_whitespace())
            .collect::<Vec<_>>()
            .join(" ");
        if let Some((end, _)) = code.char_indices().nth(SHOWN) {
            let hash = fnv1a(code.as_bytes());
            code.truncate(end);
            code = format!("{code}... #{hash:016x}");
        }
        if code.is_empty() {
            code.push_str("(blank line)");
        }
        // Outer scopes come before the ones inside them.
        let scope = self
            .scopes
            .iter()
            .rfind(|scope| (scope.first..=scope.last).contains(&span.line));
        match scope {
            Some(scope) => format!("{}: {code}", scope.name),
            None => code,
        }
    }

    fn lines_of(&self, span: &Span) -> (usize, usize) {
        let first = span.line;
        // A finding that includes a line break ends before the first character of the next line.
        let ends_before = span.end_column == 1 && span.end_line > first;
        let last = span.end_line - usize::from(ends_before);
        let line = self.source.get(first.saturating_sub(1));
        // A comment on its own line has nothing to do with the code around it.
        if line.is_some_and(|line| line.trim_start().starts_with('#')) {
            return (first, last);
        }
        let around = self
            .pieces
            .iter()
            .rfind(|(from, to)| (*from..=*to).contains(&first));
        around.map_or((first, last), |&(from, to)| (from, last.max(to)))
    }
}

/// How many lines after the last statement of `scope` still belong to it, because they hold
/// comments that are indented like its body.
fn comments_after(source: &[String], scope: &Scope) -> usize {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let own = source.get(scope.first - 1).map_or(0, |line| indent(line));
    source
        .iter()
        .skip(scope.last)
        .take_while(|line| {
            let text = line.trim_start();
            text.is_empty() || (text.starts_with('#') && indent(line) > own)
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
    pieces: Vec<(usize, usize)>,
}

impl Finder<'_> {
    fn add_piece(&mut self, range: TextRange) {
        let span = self.file.span(range);
        if span.line != span.end_line {
            self.pieces.push((span.line, span.end_line));
        }
    }
}

impl<'a> Visitor<'a> for Finder<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        let (name, range) = match stmt {
            Stmt::FunctionDef(function) => (&function.name, function.range),
            Stmt::ClassDef(class) => (&class.name, class.range),
            Stmt::If(_)
            | Stmt::For(_)
            | Stmt::While(_)
            | Stmt::With(_)
            | Stmt::Match(_)
            | Stmt::Try(_) => return walk_stmt(self, stmt),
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
        walk_stmt(self, stmt);
        self.around.pop();
    }

    /// An expression in the first lines of a block, such as the test of an `if`.
    fn visit_expr(&mut self, expr: &'a Expr) {
        self.add_piece(expr.range());
    }

    fn visit_pattern(&mut self, pattern: &'a Pattern) {
        self.add_piece(pattern.range());
    }

    fn visit_except_handler(&mut self, handler: &'a ExceptHandler) {
        self.add_piece(handler.range());
        walk_except_handler(self, handler);
    }
}
