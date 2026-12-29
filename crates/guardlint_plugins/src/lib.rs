//! The plugins that ship with guardlint.
//!
//! To add one, write a module with a type that implements [`Plugin`] and list it in [`all`].

mod attributes;
mod changes;
mod comments;
mod exceptions;
mod guesses;
mod local;
mod modern;
mod python;
mod structure;
mod testing;
mod typing;

use guardlint_core::ast::visitor::{Visitor, walk_stmt};
use guardlint_core::ast::{Expr, Stmt};
use guardlint_core::{FileContext, Plugin, Ranged, RuleInfo, TextRange, TextSize};

/// Every plugin, in the order their rules are listed.
pub fn all() -> Vec<Box<dyn Plugin>> {
    vec![
        Box::new(attributes::Attributes),
        Box::new(exceptions::Exceptions),
        Box::new(guesses::Guesses),
        Box::new(testing::Testing),
        Box::new(typing::Typing),
        Box::new(comments::Comments),
        Box::new(structure::Structure),
        Box::new(modern::Modern),
        Box::new(changes::Changes),
        Box::new(local::Local),
        Box::new(python::Python),
    ]
}

/// The sections of the settings that belong to any of them, as `Config` wants to know.
pub fn sections() -> Vec<&'static str> {
    let plugins = all();
    let sections = plugins.iter().flat_map(|plugin| plugin.sections());
    sections.copied().collect()
}

/// Turns a rule off by default: Ruff or Pyrefly already has it, its findings seldom lead to a
/// change, or it is a matter of choice. docs/configuration.md says which, and why.
fn off_by_default(info: RuleInfo) -> RuleInfo {
    RuleInfo {
        default: false,
        ..info
    }
}

/// Describes a built-in rule. It is on, unless [`off_by_default`] wraps it.
fn describe(name: &str, summary: &str, help: &str, bad: &[&str], good: &[&str]) -> RuleInfo {
    let owned = |snippets: &[&str]| snippets.iter().map(ToString::to_string).collect();
    RuleInfo {
        name: name.to_string(),
        summary: summary.to_string(),
        help: help.to_string(),
        default: true,
        needs_python: None,
        until_python: None,
        bad: owned(bad),
        good: owned(good),
    }
}

/// `field` for both `field` and `dataclasses.field`.
fn last_name(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Name(name) => Some(name.id.as_str()),
        Expr::Attribute(attribute) => Some(attribute.attr.as_str()),
        _ => None,
    }
}

/// The statements that a place in a file is in, from the outside in.
fn statements_around<'a>(file: &FileContext<'a>, range: TextRange) -> Vec<&'a Stmt> {
    struct Finder<'a> {
        range: TextRange,
        found: Vec<&'a Stmt>,
    }
    impl<'a> Visitor<'a> for Finder<'a> {
        fn visit_body(&mut self, body: &'a [Stmt]) {
            let at = body.partition_point(|stmt| stmt.end() < self.range.end());
            if let Some(stmt) = body.get(at)
                && stmt.range().contains_range(self.range)
            {
                self.found.push(stmt);
                walk_stmt(self, stmt);
            }
        }

        // No statement is inside an expression.
        fn visit_expr(&mut self, _: &'a Expr) {}
    }
    let mut finder = Finder {
        range,
        found: Vec::new(),
    };
    finder.visit_body(&file.module().body);
    finder.found
}

/// Where in the file something is that was found in the text of `place`.
fn range_in(place: TextRange, found: regex::Match) -> TextRange {
    TextRange::new(size(found.start()), size(found.end())) + place.start()
}

fn size(offset: usize) -> TextSize {
    TextSize::try_from(offset).expect("Ruff only reads files under 4 GB")
}
