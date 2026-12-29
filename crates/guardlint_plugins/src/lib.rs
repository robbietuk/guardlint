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

use guardlint_core::ast::Expr;
use guardlint_core::{Plugin, RuleInfo, TextRange, TextSize};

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

/// Where in the file something is that was found in the text of `place`.
fn range_in(place: TextRange, found: regex::Match) -> TextRange {
    TextRange::new(size(found.start()), size(found.end())) + place.start()
}

fn size(offset: usize) -> TextSize {
    TextSize::try_from(offset).expect("Ruff only reads files under 4 GB")
}
