//! Names the place of a finding in a way that survives edits elsewhere in the file.

use ruff_source_file::UniversalNewlines;

use crate::ast::Stmt;
use crate::ast::visitor::{Visitor, walk_stmt};
use crate::context::FileContext;
use crate::finding::Span;

/// The code of one file, kept until its findings are final.
pub(crate) struct Places {
    source: Vec<String>,
    scopes: Vec<Scope>,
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
        };
        finder.visit_body(&file.module().body);
        let mut scopes = finder.scopes;
        for scope in &mut scopes {
            scope.last += comments_after(&source, scope);
        }
        Self { source, scopes }
    }

    /// The function or class around a finding, and its lines of code.
    pub(crate) fn describe(&self, span: &Span) -> String {
        let first = span.line.saturating_sub(1);
        let mut code = self
            .source
            .iter()
            .take(span.end_line)
            .skip(first)
            .flat_map(|line| line.split_whitespace())
            .collect::<Vec<_>>()
            .join(" ");
        if let Some((end, _)) = code.char_indices().nth(SHOWN) {
            let hash = fnv1a(code.as_bytes());
            code.truncate(end);
            code = format!("{code}... #{hash:016x}");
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
}

impl<'a> Visitor<'a> for Finder<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        let (name, range) = match stmt {
            Stmt::FunctionDef(function) => (&function.name, function.range),
            Stmt::ClassDef(class) => (&class.name, class.range),
            _ => return walk_stmt(self, stmt),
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
}
