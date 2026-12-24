//! The imports of a file, going by their text.

use crate::ast::visitor::{Visitor, walk_stmt};
use crate::ast::{Expr, ModModule, Stmt, StmtImport, StmtImportFrom};

#[derive(Default)]
pub(crate) struct ImportFinder<'a> {
    pub plain: Vec<&'a StmtImport>,
    pub from: Vec<&'a StmtImportFrom>,
}

impl<'a> Visitor<'a> for ImportFinder<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Import(import) => self.plain.push(import),
            Stmt::ImportFrom(import) => self.from.push(import),
            _ => walk_stmt(self, stmt),
        }
    }

    // Imports are statements, so there is nothing to find inside an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

/// The full names that `expr` can stand for, going by the imports anywhere in the file.
pub(crate) fn imported_names(module: &ModModule, expr: &Expr) -> Vec<String> {
    let mut rest = String::new();
    let mut root = expr;
    while let Expr::Attribute(attribute) = root {
        rest = format!(".{}{rest}", attribute.attr);
        root = &attribute.value;
    }
    let Expr::Name(root) = root else {
        return Vec::new();
    };
    let mut finder = ImportFinder::default();
    finder.visit_body(&module.body);
    let mut found = Vec::new();
    for alias in finder.plain.iter().flat_map(|import| &import.names) {
        let full = alias.name.as_str();
        // `import a.b` binds `a`, and `import a.b as c` binds `a.b`.
        let (bound, stands_for) = alias.asname.as_ref().map_or_else(
            || {
                let first = full.split('.').next().unwrap_or(full);
                (first, first)
            },
            |name| (name.as_str(), full),
        );
        if bound == root.id.as_str() {
            found.push(format!("{stands_for}{rest}"));
        }
    }
    for import in finder.from.iter().filter(|import| import.level == 0) {
        let Some(module) = &import.module else {
            continue;
        };
        for alias in &import.names {
            if alias.asname.as_ref().unwrap_or(&alias.name).as_str() == root.id.as_str() {
                found.push(format!("{module}.{}{rest}", alias.name));
            }
        }
    }
    found
}
