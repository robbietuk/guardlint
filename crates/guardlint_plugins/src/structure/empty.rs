//! Functions that promise something in their docstring and do nothing.

use std::cell::LazyCell;
use std::collections::HashSet;
use std::sync::LazyLock;

use guardlint_core::ast::visitor::{Visitor, walk_expr};
use guardlint_core::ast::{Expr, Stmt, StmtFunctionDef};
use guardlint_core::{FileContext, Reporter, Rule, RuleInfo};
use regex::Regex;

use crate::{describe, off_by_default};

pub(super) struct EmptyFunction {
    info: RuleInfo,
}

impl EmptyFunction {
    pub(super) fn new() -> Self {
        Self {
            info: off_by_default(describe(
                "no-empty-function",
                "Bans a function with a docstring and nothing else.",
                "Write what the docstring promises, or delete the function and the calls to it. If it \
                 can't be written yet, let it `raise NotImplementedError`, so that no caller takes it \
                 for done. If doing nothing is right, say so in the docstring. Removing the `pass`, \
                 or returning a made-up value, is no fix.",
                &[
                    "def f(x: int) -> None:\n    \"\"\"Pay it back.\"\"\"",
                    "async def f(x):\n    \"\"\"Pay it back.\"\"\"\n    pass",
                    "def f(x) -> int:\n    \"\"\"Pay it back.\"\"\"\n    ...\n\nf(1)",
                    "def test_f():\n    \"\"\"It is paid back.\"\"\"",
                ],
                &[
                    "def f(x):\n    \"\"\"Pay it back.\"\"\"\n    raise NotImplementedError",
                    "def f(x):\n    \"\"\"Pay it back.\"\"\"\n    return None",
                    "def f(x):\n    pass",
                    "def f(x):\n    \"\"\"Do nothing, since cash is never paid back.\"\"\"",
                    "def f_noop(x):\n    \"\"\"Pay it back.\"\"\"",
                    "def f(x):\n    \"\"\"Called when it is done.\"\"\"\n\ng(f)",
                    "import click\n@click.group()\ndef f():\n    \"\"\"Pay bills.\"\"\"",
                    "class A:\n    def f(self):\n        \"\"\"Pay it back.\"\"\"",
                    "def f():\n    def g(x):\n        \"\"\"Pay it back.\"\"\"\n    return 1",
                    "def pytest_configure(config):\n    \"\"\"Set it up.\"\"\"",
                    "def p_empty(p):\n    \"\"\"empty :\"\"\"",
                    "def test_f():\n    \"\"\"\n    >>> f(1)\n    2\n    \"\"\"",
                    "def teardown_module():\n    \"\"\"Clean up.\"\"\"",
                    "def downgrade() -> None:\n    \"\"\"Downgrade schema.\"\"\"\n    pass",
                ],
            )),
        }
    }
}

impl Rule for EmptyFunction {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    /// Only functions that stand at the top of the file. A method may be there for others to override, and a function
    /// in an `if` or `try` may stand in for one that is missing.
    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let is_stub = file
            .path()
            .rsplit_once('.')
            .is_some_and(|(_, extension)| extension == "pyi");
        if is_stub {
            return;
        }
        let passed_on = LazyCell::new(|| {
            let mut found = PassedOn(HashSet::new());
            found.visit_body(&file.module().body);
            found.0
        });
        let functions = file.module().body.iter();
        for function in functions.filter_map(Stmt::as_function_def_stmt) {
            let name = function.name.as_str();
            if promises_only(function) && !is_called_by_a_tool(name) && !passed_on.contains(name) {
                report.report(
                    &function.name,
                    format!("`{name}` has only a docstring, so calling it does nothing"),
                );
            }
        }
    }
}

/// Whether the body is a docstring that doesn't say that nothing happens.
fn promises_only(function: &StmtFunctionDef) -> bool {
    /// Words that say that nothing is meant to happen, also in a name such as `_noop_handler`.
    static NOTHING: LazyLock<Regex> = LazyLock::new(|| {
        let words =
            r"(?i)nothing|no\s+effect|dummy|intentionally|(\b|_)no[-_\s]?op(erations?|s)?(\b|_)";
        Regex::new(words).expect("the expression is valid")
    });
    let [Stmt::Expr(first), rest @ ..] = &*function.body else {
        return false;
    };
    let Expr::StringLiteral(docstring) = &*first.value else {
        return false;
    };
    let is_nothing = |stmt: &Stmt| match stmt {
        Stmt::Pass(_) => true,
        Stmt::Expr(stmt) => stmt.value.is_ellipsis_literal_expr(),
        _ => false,
    };
    function.decorator_list.is_empty()
        && rest.iter().all(is_nothing)
        && !NOTHING.is_match(&function.name)
        && !NOTHING.is_match(docstring.value.to_str())
        // A doctest does run. `In [1]:` starts one in IPython.
        && ![">>>", "In ["].iter().any(|prompt| docstring.value.to_str().contains(prompt))
}

/// Whether pytest, Alembic or PLY looks for a function of this name, which may well have nothing to do. For PLY, the
/// docstring is a rule of a grammar.
fn is_called_by_a_tool(name: &str) -> bool {
    ["pytest_", "p_", "t_"]
        .iter()
        .any(|start| name.starts_with(start))
        || matches!(
            name,
            "upgrade"
                | "downgrade"
                | "setup_module"
                | "teardown_module"
                | "setup_function"
                | "teardown_function"
        )
}

/// The names that are used for something else than a call, as a callback is.
struct PassedOn<'a>(HashSet<&'a str>);

impl<'a> Visitor<'a> for PassedOn<'a> {
    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Name(name) => {
                self.0.insert(name.id.as_str());
            }
            Expr::Call(call) if call.func.is_name_expr() => self.visit_arguments(&call.arguments),
            _ => walk_expr(self, expr),
        }
    }
}
