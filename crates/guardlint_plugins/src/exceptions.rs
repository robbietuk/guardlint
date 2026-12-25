//! Errors that are caught and then hidden.

use anyhow::{Result, bail};
use guardlint_core::ast::name::UnqualifiedName;
use guardlint_core::ast::visitor::{Visitor, walk_expr, walk_stmt};
use guardlint_core::ast::{ExceptHandler, ExceptHandlerExceptHandler, Expr, ExprLambda, Stmt};
use guardlint_core::{
    FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, Target, TextRange, Use,
};

use crate::{describe, last_name, off_by_default, size};

pub(crate) struct Exceptions;

impl Plugin for Exceptions {
    fn name(&self) -> &'static str {
        "exceptions"
    }

    fn rules(&self, config: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        let allow = config.option("no-silent-fallback", "allow")?;
        Ok(vec![
            Box::new(Swallowed::new()),
            Box::new(SilentFallback::new(allow.unwrap_or_default())?),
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
            info: off_by_default(describe(
                "no-swallowed-errors",
                "Bans catching an error and doing nothing.",
                "Let the error propagate, or handle it. If it is expected, use a call that does \
                 not raise it, such as `path.unlink(missing_ok=True)` or `items.pop(key, None)`. \
                 Checking first whether a file exists is not enough, since that can change before \
                 the call. A helper that catches the error for you, or a statement that does \
                 nothing in place of `pass`, hides it just as well.",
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
            )),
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
    /// Errors that may have a fallback, spelled as in the code.
    allow: Vec<String>,
}

impl SilentFallback {
    fn new(allow: Vec<String>) -> Result<Self> {
        for name in &allow {
            if !name.split('.').all(is_identifier) {
                bail!(
                    "`allow` in [rules.\"exceptions/no-silent-fallback\"]: \"{name}\" is not the name of an error"
                );
            }
        }
        let mut info = describe(
            "no-silent-fallback",
            "Bans catching an error and carrying on with a made-up value.",
            "Let the error propagate. For a missing value, use a call that takes a default, such \
             as `d.get(key)` or `next(items, None)`. If the fallback is right, record the error \
             where someone will see it, and say in the function's documentation when it is used. \
             `contextlib.suppress`, or a helper that catches the error, hides it just as well.",
            &[
                "def f():\n    try:\n        return a()\n    except Exception:\n        return None",
                "def f():\n    try:\n        return a()\n    except KeyError:\n        return",
                "try:\n    x = a()\nexcept Exception:\n    x = []",
                "try:\n    x = a()\nexcept Exception as error:\n    x = {}\n    ok = False",
                "try:\n    x = a()\nexcept:\n    x = []",
                "while True:\n    try:\n        a()\n    except OSError:\n        break",
                "def f():\n    try:\n        return a()\n    except KeyError:\n        return dict()",
                "def f():\n    try:\n        return a()\n    except OSError:\n        if ready(1):\n            return None\n        return []",
                "def f():\n    try:\n        return a()\n    except OSError:\n        for x in range(1):\n            return x",
                "def f():\n    try:\n        return a()\n    except OSError:\n        with lock():\n            return None",
                "def f():\n    try:\n        yield a()\n    except OSError:\n        yield dict()",
                "def f():\n    try:\n        return a()\n    except OSError as error:\n        _ = error\n        return None",
                "def f():\n    try:\n        return a()\n    except OSError as error:\n        error\n        return None",
                "def f():\n    try:\n        return a()\n    except KeyError as error:\n        return lambda: error",
                "def f():\n    try:\n        return a()\n    except KeyError as error:\n        return g(lambda error: error)",
                "def f(strict):\n    try:\n        return a()\n    except OSError:\n        if strict:\n            raise\n        return None",
                "try:\n    a()\nexcept OSError:\n    if strict:\n        pass",
            ],
            &[
                "try:\n    x = a()\nexcept Exception as error:\n    log(error)\n    x = []",
                "try:\n    x = a()\nexcept Exception as error:\n    x = error",
                "try:\n    x = a()\nexcept Exception as error:\n    x = Failure(error)",
                "import traceback\ntry:\n    x = a()\nexcept Exception:\n    x = traceback.format_exc()",
                "def f():\n    try:\n        return a()\n    except KeyError as error:\n        raise ValueError from error",
                "def f():\n    try:\n        return a()\n    except KeyError as error:\n        return lambda error=error: error",
                "def f():\n    try:\n        return a()\n    except KeyError as error:\n        return g(lambda: error)",
                "def f():\n    try:\n        return a()\n    except KeyError as error:\n        return g(lambda: (lambda error=error: error))",
                "try:\n    a()\nexcept Exception:\n    pass",
                "try:\n    a()\nexcept OSError:\n    if not missing_ok:\n        raise",
                "try:\n    x = a()\nexcept OSError:\n    if b:\n        raise\n    elif c:\n        raise ValueError\n    else:\n        raise KeyError",
                "try:\n    x = a()\nexcept OSError:\n    if b:\n        x = 1\n    raise",
                "try:\n    x = a()\nexcept Exception as error:\n    if is_expected(error):\n        x = []",
                "async def f():\n    try:\n        x = a()\n    except Exception:\n        if verbose():\n            await log('failed')\n        x = []",
            ],
        );
        // An allowed error is no longer a bad example.
        info.bad.retain(|snippet| {
            !allow.iter().any(|name| {
                [":", " as "]
                    .iter()
                    .any(|after| snippet.contains(&format!("except {name}{after}")))
            })
        });
        Ok(Self { info, allow })
    }

    /// Whether this can only catch errors that are allowed.
    fn allows(&self, caught: &Expr) -> bool {
        match caught {
            Expr::Tuple(errors) => {
                !errors.is_empty() && errors.iter().all(|error| self.allows(error))
            }
            _ => UnqualifiedName::from_expr(caught)
                .is_some_and(|name| self.allow.contains(&name.to_string())),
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
            if does_nothing(&handler.body)
                || only_raises(&handler.body)
                || handler
                    .type_
                    .as_deref()
                    .is_some_and(|kind| self.allows(kind))
            {
                continue;
            }
            let mut reader = Reaction {
                error: handler.name.as_deref(),
                in_value: false,
                in_call: false,
                found: false,
                raises: false,
            };
            reader.visit_body(&handler.body);
            if !reader.found && !reader.raises {
                let caught = caught(file, handler);
                let result = if handler.body.last().is_some_and(Stmt::is_break_stmt) {
                    "ends the loop"
                } else {
                    "may be replaced by a fallback"
                };
                report.report(
                    header(file, handler),
                    format!("{caught} {result}, and nothing records it"),
                );
            }
        }
    }
}

/// Looks for a sign that the error goes somewhere: a raise, a use of the error, or a call that
/// is a statement of its own. Other calls build the fallback or choose between fallbacks.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a separate fact about the place or the handler"
)]
struct Reaction<'a> {
    error: Option<&'a str>,
    /// Inside anything but a statement that only makes a call.
    in_value: bool,
    /// Inside the arguments of a call.
    in_call: bool,
    found: bool,
    /// Whether every way through what was read so far raises something.
    raises: bool,
}

impl Reaction<'_> {
    /// Reads blocks of which only one runs. `is_complete` says whether one of them always does.
    fn read_branches<'a>(&mut self, bodies: impl Iterator<Item = &'a [Stmt]>, is_complete: bool) {
        let before = self.raises;
        let mut all_raise = is_complete;
        for body in bodies {
            self.raises = false;
            self.visit_body(body);
            all_raise &= self.raises;
        }
        self.raises = before || all_raise;
    }
}

impl<'a> Visitor<'a> for Reaction<'_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        // This only defines something. Nothing in it runs here.
        if matches!(stmt, Stmt::FunctionDef(_) | Stmt::ClassDef(_)) || drops_a_name(stmt) {
            return;
        }
        self.raises |= stmt.is_raise_stmt();
        let outer = std::mem::replace(&mut self.in_value, true);
        match stmt {
            // `if strict: raise` leaves a way through that raises nothing.
            Stmt::If(branches) => {
                self.visit_expr(&branches.test);
                for clause in &branches.elif_else_clauses {
                    if let Some(test) = &clause.test {
                        self.visit_expr(test);
                    }
                }
                let has_else = branches.elif_else_clauses.last();
                let others = branches
                    .elif_else_clauses
                    .iter()
                    .map(|clause| &*clause.body);
                self.read_branches(
                    std::iter::once(&*branches.body).chain(others),
                    has_else.is_some_and(|clause| clause.test.is_none()),
                );
                self.in_value = outer;
                return;
            }
            Stmt::Match(choice) => {
                self.visit_expr(&choice.subject);
                for guard in choice.cases.iter().filter_map(|case| case.guard.as_deref()) {
                    self.visit_expr(guard);
                }
                let catches_all = choice
                    .cases
                    .last()
                    .is_some_and(|case| case.guard.is_none() && case.pattern.is_irrefutable());
                self.read_branches(choice.cases.iter().map(|case| &*case.body), catches_all);
                self.in_value = outer;
                return;
            }
            _ => self.in_value = outer,
        }
        let acts = stmt
            .as_expr_stmt()
            .is_some_and(|stmt| !stmt.value.is_yield_expr() && !stmt.value.is_yield_from_expr());
        let outer = std::mem::replace(&mut self.in_value, !acts);
        walk_stmt(self, stmt);
        self.in_value = outer;
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        self.found |= match expr {
            Expr::Lambda(lambda) => {
                // The defaults are worked out here. The body can only use the error when the lambda
                // is called before the handler ends, as in `retry(lambda: log(error))`: Python
                // deletes the name after that, so `return lambda: error` loses the error.
                if let Some(parameters) = &lambda.parameters {
                    self.visit_parameters(parameters);
                }
                self.found |= self.in_call && self.error.is_some_and(|name| uses(lambda, name));
                return;
            }
            Expr::Call(call) => !self.in_value || reads_current_error(&call.func),
            Expr::Name(name) => name.ctx.is_load() && self.error == Some(name.id.as_str()),
            _ => false,
        };
        let outside = self.in_call;
        self.in_call |= expr.is_call_expr();
        walk_expr(self, expr);
        self.in_call = outside;
    }
}

/// `error` on a line of its own, or `_ = error`. Both mention a name and do nothing with it.
fn drops_a_name(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Expr(stmt) => stmt.value.is_name_expr(),
        Stmt::Assign(stmt) => {
            let ignored = |target: &Expr| target.as_name_expr().is_some_and(|name| name.id == "_");
            stmt.value.is_name_expr() && stmt.targets.iter().all(ignored)
        }
        _ => false,
    }
}

fn is_identifier(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(char::is_numeric)
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// Whether the body of a lambda uses `name`, and not a parameter of its own that is called that.
fn uses(lambda: &ExprLambda, name: &str) -> bool {
    struct Finder<'n> {
        name: &'n str,
        found: bool,
    }
    impl<'a> Visitor<'a> for Finder<'_> {
        fn visit_expr(&mut self, expr: &'a Expr) {
            self.found |= match expr {
                Expr::Name(name) => name.ctx.is_load() && name.id.as_str() == self.name,
                Expr::Lambda(lambda) => {
                    if let Some(parameters) = &lambda.parameters {
                        self.visit_parameters(parameters);
                    }
                    self.found |= uses(lambda, self.name);
                    return;
                }
                _ => false,
            };
            walk_expr(self, expr);
        }
    }
    let is_own = lambda
        .parameters
        .as_ref()
        .is_some_and(|parameters| parameters.includes(name));
    let mut finder = Finder { name, found: false };
    finder.visit_expr(&lambda.body);
    finder.found && !is_own
}

/// `traceback.format_exc()` and `sys.exc_info()` use the error without naming it.
fn reads_current_error(function: &Expr) -> bool {
    matches!(last_name(function), Some("format_exc" | "exc_info"))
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

/// Whether nothing happens here apart from raising, as in `if not missing_ok: raise`. There is no fallback then.
fn only_raises(body: &[Stmt]) -> bool {
    let is_only = |body: &[Stmt]| only_raises(body) || does_nothing(body);
    let mut raises = false;
    for stmt in body {
        raises |= match stmt {
            Stmt::Raise(_) => true,
            Stmt::If(branches) => {
                let others = branches
                    .elif_else_clauses
                    .iter()
                    .map(|clause| &*clause.body);
                let bodies: Vec<&[Stmt]> = std::iter::once(&*branches.body).chain(others).collect();
                if !bodies.iter().all(|body| is_only(body)) {
                    return false;
                }
                bodies.iter().any(|body| only_raises(body))
            }
            Stmt::Match(choice) => {
                if !choice.cases.iter().all(|case| is_only(&case.body)) {
                    return false;
                }
                choice.cases.iter().any(|case| only_raises(&case.body))
            }
            _ if does_nothing(std::slice::from_ref(stmt)) => false,
            _ => return false,
        };
    }
    raises
}

fn caught(file: &FileContext, handler: &ExceptHandlerExceptHandler) -> String {
    match &handler.type_ {
        Some(kind) => {
            let words: Vec<&str> = file.text(&**kind).split_whitespace().collect();
            format!("`{}`", words.join(" "))
        }
        None => "every error".to_string(),
    }
}

/// The `except` line, so that a long body does not move the finding.
fn header(file: &FileContext, handler: &ExceptHandlerExceptHandler) -> TextRange {
    let named_end = handler
        .name
        .as_ref()
        .map(Ranged::end)
        .or_else(|| handler.type_.as_ref().map(|kind| kind.end()));
    let end = named_end.unwrap_or_else(|| {
        let text = file.text(handler);
        handler.start() + size(text.find(':').unwrap_or(text.len()))
    });
    TextRange::new(handler.start(), end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_allowed_error_removes_a_bad_example() {
        let bad = |allow: &str| {
            SilentFallback::new(vec![allow.to_string()])
                .expect("the name is valid")
                .info
                .bad
        };
        let all = bad("Unused");
        assert_eq!(bad("Key"), all);
        assert_eq!(bad("KeyError").len(), all.len() - 4);
        assert_eq!(bad("Exception").len(), all.len() - 3);
    }
}
