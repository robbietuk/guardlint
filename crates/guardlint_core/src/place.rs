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

impl Places {
    pub(crate) fn of(file: &FileContext) -> Self {
        let mut finder = Finder {
            file,
            around: Vec::new(),
            scopes: Vec::new(),
        };
        finder.visit_body(&file.module().body);
        Self {
            source: file
                .source()
                .universal_newlines()
                .map(|line| line.as_str().to_string())
                .collect(),
            scopes: finder.scopes,
        }
    }

    /// The function or class around a finding, and its line of code.
    pub(crate) fn describe(&self, span: &Span) -> String {
        if span.is_whole_file() {
            return "the whole file".to_string();
        }
        let line = self
            .source
            .get(span.line - 1)
            .map_or("", String::as_str)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        // Outer scopes come before the ones inside them.
        let scope = self
            .scopes
            .iter()
            .rfind(|scope| (scope.first..=scope.last).contains(&span.line));
        match scope {
            Some(scope) => format!("{}: {line}", scope.name),
            None => line,
        }
    }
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
