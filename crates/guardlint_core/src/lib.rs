//! The guardlint engine.
//!
//! The core knows how to read Python, work out what a name refers to, and run rules.
//! It ships no rules of its own: every rule comes from a [`Plugin`].
//!
//! Only [`semantic`] talks to ty. Rules see Ruff's syntax tree, re-exported as [`ast`],
//! and ask questions about names and types through [`FileContext`].

mod baseline;
mod before;
mod changes;
mod config;
mod context;
pub mod directives;
mod engine;
mod examples;
mod files;
mod finding;
mod git;
mod ignores;
mod imports;
mod operators;
mod pattern;
mod place;
mod replaced;
mod rule;
mod semantic;
mod source;
mod standard_library;

pub use baseline::{Baseline, Compared, Older, replace};
pub use before::Commit;
pub use changes::{Changes, Repository, Standing, content};
pub use config::{
    Config, Discovered, Environment, Importable, Layer, PluginConfig, RuleOptions, uses_settings_in,
};
pub use context::{FileContext, Reporter};
pub use engine::{Engine, Exception, Report, RuleEntry};
pub use examples::{CHANGE, ExampleFailure, ExampleReport, before_and_after};
pub use files::{PathMatcher, is_python};
pub use finding::{Finding, Span};
pub use git::Trust;
pub use pattern::{Match, Pattern};
pub use rule::{
    Catch, Decision, Deferred, Plugin, Resolution, Rule, RuleInfo, Target, UnknownObject, Use,
};

pub use source::STACK_SIZE;

pub use ruff_python_ast as ast;
pub use ruff_python_ast::token::TokenKind;
pub use ruff_text_size::{Ranged, TextRange, TextSize};
