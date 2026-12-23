//! Errors that are caught and then hidden.

use anyhow::Result;
use guardlint_core::ast::visitor::{Visitor, walk_expr, walk_stmt};
use guardlint_core::ast::{ExceptHandler, ExceptHandlerExceptHandler, Expr, Stmt};
use guardlint_core::{
    FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, Target, TextRange, Use,
};

use crate::describe;

pub struct Exceptions;

impl Plugin for Exceptions {
    fn name(&self) -> &str {
        "exceptions"
    }

    fn rules(&self, _: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        Ok(vec![
            Box::new(Swallowed::new()),
            Box::new(SilentFallback::new()),
        ])
    }
}

struct Swallowed {
    info: RuleInfo,
    targets: Vec<Target>,
}

impl Swallowed {
    fn new() -> Self {
        Self {
            info: describe(
                "no-swallowed-errors",
                "Bans catching an error and doing nothing.",
                "Let the error propagate, or handle it. If it is expected, prevent it with a check \
                 before the call.",
                &[
                    "try:\n    a()\nexcept Exception:\n    pass",
                    "try:\n    a()\nexcept ValueError:\n    ...",
                    "for x in y:\n    try:\n        a()\n    except (OSError, ValueError) as error:\n        continue",
                    "try:\n    a()\nexcept* ValueError:\n    'why not'",
                    "from contextlib import suppress\nwith suppress(OSError):\n    a()",
                ],
                &[
                    "try:\n    a()\nexcept Exception:\n    raise",
                    "try:\n    a()\nexcept Exception as error:\n    log(error)",
                    "try:\n    a()\nfinally:\n    pass",
                    "for x in y:\n    continue",
                ],
            ),
            targets: vec![Target::new("contextlib.suppress")],
        }
    }
}

impl Rule for Swallowed {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn on_use(&self, _: &FileContext, found: &Use, report: &mut Reporter) {
        report.report(found.range, "`contextlib.suppress` hides the error");
    }

    fn wants_stmts(&self) -> bool {
        true
    }

    fn on_stmt(&self, file: &FileContext, stmt: &Stmt, report: &mut Reporter) {
        for handler in handlers(stmt) {
            if does_nothing(&handler.body) {
                let caught = caught(file, handler);
                report.report(
                    header(file, handler),
                    format!("{caught} is caught and ignored"),
                );
            }
        }
    }
}

struct SilentFallback {
    info: RuleInfo,
}

impl SilentFallback {
    fn new() -> Self {
        Self {
            info: describe(
                "no-silent-fallback",
                "Bans catching an error and carrying on with a made-up value.",
                "Let the error propagate. If the fallback is right, record the error where someone \
                 will see it, and say in the function's documentation when it is used.",
                &[
                    "def f():\n    try:\n        return a()\n    except Exception:\n        return None",
                    "def f():\n    try:\n        return a()\n    except KeyError:\n        return",
                    "try:\n    x = a()\nexcept Exception:\n    x = []",
                    "try:\n    x = a()\nexcept Exception as error:\n    x = {}\n    ok = False",
                    "while True:\n    try:\n        a()\n    except OSError:\n        break",
                ],
                &[
                    "try:\n    x = a()\nexcept Exception as error:\n    log(error)\n    x = []",
                    "try:\n    x = a()\nexcept Exception as error:\n    x = error",
                    "def f():\n    try:\n        return a()\n    except KeyError as error:\n        raise ValueError from error",
                    "try:\n    a()\nexcept Exception:\n    pass",
                ],
            ),
        }
    }
}

impl Rule for SilentFallback {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn wants_stmts(&self) -> bool {
        true
    }

    fn on_stmt(&self, file: &FileContext, stmt: &Stmt, report: &mut Reporter) {
        for handler in handlers(stmt) {
            // Doing nothing at all is the other rule.
            if does_nothing(&handler.body) {
                continue;
            }
            let mut reader = Reaction {
                error: handler.name.as_ref().map(|name| name.as_str()),
                found: false,
            };
            reader.visit_body(&handler.body);
            if !reader.found {
                let caught = caught(file, handler);
                report.report(
                    header(file, handler),
                    format!("{caught} is replaced by a fallback, and nothing records it"),
                );
            }
        }
    }
}

/// Looks for a sign that the error goes somewhere: a raise, a call, or a use of the error.
struct Reaction<'a> {
    error: Option<&'a str>,
    found: bool,
}

impl<'a> Visitor<'a> for Reaction<'_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        self.found |= stmt.is_raise_stmt();
        walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        self.found |= match expr {
            Expr::Call(_) => true,
            Expr::Name(name) => name.ctx.is_load() && self.error == Some(name.id.as_str()),
            _ => false,
        };
        walk_expr(self, expr);
    }
}

fn handlers(stmt: &Stmt) -> impl Iterator<Item = &ExceptHandlerExceptHandler> {
    stmt.as_try_stmt()
        .into_iter()
        .flat_map(|stmt| &stmt.handlers)
        .map(|ExceptHandler::ExceptHandler(handler)| handler)
}

fn does_nothing(body: &[Stmt]) -> bool {
    body.iter().all(|stmt| match stmt {
        Stmt::Pass(_) | Stmt::Continue(_) => true,
        Stmt::Expr(expr) => expr.value.is_literal_expr(),
        _ => false,
    })
}

fn caught(file: &FileContext, handler: &ExceptHandlerExceptHandler) -> String {
    match &handler.type_ {
        Some(kind) => format!("`{}`", file.text(&**kind)),
        None => "every error".to_string(),
    }
}

/// The `except` line, so that a long body does not move the finding.
fn header(file: &FileContext, handler: &ExceptHandlerExceptHandler) -> TextRange {
    let start = handler.start();
    let text = file.text(handler);
    let named_end = handler
        .name
        .as_ref()
        .map(Ranged::end)
        .or_else(|| handler.type_.as_ref().map(|kind| kind.end()));
    let end = named_end.unwrap_or_else(|| {
        let length = text.find(':').unwrap_or(text.len());
        start + crate::local::size(length)
    });
    TextRange::new(start, end)
}
