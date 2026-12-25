//! Code that a newer Python has a better way to write.
//!
//! These rules are off by default: whether to modernize is the project's choice. Each says which
//! Python its replacement needs, so none asks for something that the project can't run.

mod classes;
mod generics;
mod imports;
mod names;
mod statements;

use anyhow::Result;
use guardlint_core::ast::{PythonVersion, Stmt};
use guardlint_core::{FileContext, Plugin, PluginConfig, Reporter, Rule, RuleInfo};

use crate::{describe, off_by_default};

pub(crate) struct Modern;

impl Plugin for Modern {
    fn name(&self) -> &'static str {
        "modern"
    }

    fn rules(&self, config: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        let python = config.target_version();
        let mut rules: Vec<Box<dyn Rule>> = vec![Box::new(generics::OldGenerics::new(python))];
        rules.extend(imports::rules(python));
        rules.extend(names::rules());
        rules.extend(statements::rules());
        rules.extend(classes::rules());
        Ok(rules)
    }
}

/// Describes a rule whose replacement needs this Python.
fn newer(
    python: PythonVersion,
    name: &str,
    summary: &str,
    help: &str,
    bad: &[&str],
    good: &[&str],
) -> RuleInfo {
    RuleInfo {
        needs_python: Some(python),
        ..off_by_default(describe(name, summary, help, bad, good))
    }
}

/// A rule that looks at one statement at a time.
struct Statements {
    info: RuleInfo,
    check: fn(&FileContext, &Stmt, &mut Reporter),
}

impl Rule for Statements {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn wants_stmts(&self) -> bool {
        true
    }

    fn on_stmt(&self, file: &FileContext, stmt: &Stmt, report: &mut Reporter) {
        (self.check)(file, stmt, report);
    }
}

/// The body of a function, class or module without its docstring.
fn without_docstring(body: &[Stmt]) -> &[Stmt] {
    match body {
        [Stmt::Expr(first), rest @ ..] if first.value.is_string_literal_expr() => rest,
        _ => body,
    }
}
