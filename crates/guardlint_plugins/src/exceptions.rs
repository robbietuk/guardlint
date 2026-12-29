//! Errors that are caught and then hidden.

mod promises;

use std::collections::HashSet;

use anyhow::{Result, bail};
use guardlint_core::ast::comparable::ComparableExpr;
use guardlint_core::ast::helpers::{Truthiness, any_over_stmt, map_callable};
use guardlint_core::ast::name::UnqualifiedName;
use guardlint_core::ast::visitor::{Visitor, walk_except_handler, walk_expr, walk_stmt};
use guardlint_core::ast::{
    BoolOp, CmpOp, ExceptHandler, ExceptHandlerExceptHandler, Expr, ExprCall, ExprDict, ExprLambda,
    InterpolatedStringElement, Number, Operator, Stmt, StmtFunctionDef, StmtTry, UnaryOp,
};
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
            Box::new(HidingHelper::new()),
            Box::new(ErrorAsResult::new()),
            Box::new(promises::BrokenPromise::new()),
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
                    "def f():\n    for x in y:\n        try:\n            return a()\n        except OSError:\n            continue\n    return None",
                    "def f():\n    for x in y:\n        try:\n            return a()\n        except Exception:\n            continue\n    raise ValueError",
                    "def f():\n    for x in y:\n        try:\n            a()\n        except OSError:\n            pass\n        if b:\n            return x\n    raise ValueError",
                ],
                &[
                    "try:\n    a()\nexcept Exception:\n    raise",
                    "try:\n    a()\nexcept Exception as error:\n    log(error)",
                    "try:\n    a()\nfinally:\n    pass",
                    "for x in y:\n    continue",
                    "def f():\n    for x in y:\n        try:\n            return a()\n        except OSError:\n            continue\n    raise ValueError",
                    "for x in y:\n    try:\n        z = a()\n        break\n    except OSError:\n        pass\nelse:\n    raise ValueError",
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

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        if !file.mentions("except") {
            return;
        }
        let quiet = QuietHandlers::of(file);
        for handler in quiet.found {
            if !quiet.retried.contains(&handler.range()) {
                let caught = caught(file, handler);
                report.report(
                    header(file, handler),
                    format!("{caught} is caught and ignored"),
                );
            }
        }
    }
}

/// The handlers of a file that do nothing, and which of them only lead to another attempt.
struct QuietHandlers<'a, 'f> {
    file: &'f FileContext<'a>,
    found: Vec<&'a ExceptHandlerExceptHandler>,
    /// Those in a loop that tries again and raises when no attempt worked.
    retried: HashSet<TextRange>,
    /// Inside a `with` or a `try`, which may drop a raise.
    may_drop: bool,
}

impl<'a, 'f> QuietHandlers<'a, 'f> {
    fn of(file: &'f FileContext<'a>) -> Self {
        let mut quiet = Self {
            file,
            found: Vec::new(),
            retried: HashSet::new(),
            may_drop: false,
        };
        quiet.visit_body(&file.module().body);
        quiet
    }
}

impl<'a> Visitor<'a> for QuietHandlers<'a, '_> {
    fn visit_body(&mut self, body: &'a [Stmt]) {
        for (index, stmt) in body.iter().enumerate() {
            let (each, otherwise) = match stmt {
                Stmt::For(each) => (&each.body, &each.orelse),
                // `while True:` never gives up.
                Stmt::While(each) if !is_always_true(&each.test) => (&each.body, &each.orelse),
                _ => {
                    self.visit_stmt(stmt);
                    continue;
                }
            };
            let mut retried = Vec::new();
            if !self.may_drop {
                add_retried(each, Rest::NONE, &mut retried);
            }
            if !retried.is_empty()
                && (raises_next(self.file, otherwise)
                    || (otherwise.is_empty() && raises_next(self.file, &body[index + 1..])))
            {
                let named = retried.into_iter().filter(|handler| {
                    let kind = handler.type_.as_deref();
                    kind.is_some_and(|kind| !self.file.catches_every_error(kind))
                });
                self.retried.extend(named.map(Ranged::range));
            }
            self.visit_stmt(stmt);
        }
    }

    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        let quiet = handlers(stmt).filter(|handler| does_nothing(&handler.body));
        self.found.extend(quiet);
        let outer = self.may_drop;
        self.may_drop = may_drop_inside(stmt, outer);
        walk_stmt(self, stmt);
        self.may_drop = outer;
    }

    // No statement is inside an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

/// How a round of a loop goes on when nothing goes wrong.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Round {
    /// It always ends the loop.
    Ends,
    /// It may get to what comes next.
    GoesOn,
    /// It may start the next round although it did something already, so the rounds are not attempts at one thing.
    StartsNext,
}

/// What comes after a statement in the same round.
#[derive(Clone, Copy)]
struct Rest {
    round: Round,
    may_leave: bool,
}

impl Rest {
    const NONE: Self = Self {
        round: Round::GoesOn,
        may_leave: false,
    };

    /// The same, seen from before these statements.
    fn after(self, body: &[Stmt]) -> Self {
        Self {
            round: match round_of(body, &mut true) {
                Round::GoesOn => self.round,
                round => round,
            },
            may_leave: self.may_leave || leaves_loop(body),
        }
    }
}

/// Adds the handlers in the body of a loop that do nothing but start the next round, if a round in which
/// nothing goes wrong always ends the loop. Otherwise the raise after the loop says nothing about the error.
fn add_retried<'a>(
    body: &'a [Stmt],
    mut rest: Rest,
    retried: &mut Vec<&'a ExceptHandlerExceptHandler>,
) {
    // Backwards, to know what comes after each statement.
    for stmt in body.iter().rev() {
        let mut add = |body: &'a [Stmt]| add_retried(body, rest, retried);
        match stmt {
            // Then the round ends the same way whatever goes wrong.
            Stmt::Try(attempt) if leaves_loop(&attempt.finalbody) => {}
            Stmt::Try(attempt) => {
                add_retried(&attempt.body, rest.after(&attempt.orelse), retried);
                let mut add = |body: &'a [Stmt]| add_retried(body, rest, retried);
                add(&attempt.orelse);
                for handler in handlers_of(attempt) {
                    add(&handler.body);
                }
                let inside = match round_of(&attempt.body, &mut false) {
                    Round::GoesOn => round_of(&attempt.orelse, &mut true),
                    round => round,
                };
                let quiet = handlers_of(attempt).filter(|handler| does_nothing(&handler.body));
                retried.extend(quiet.filter(|handler| {
                    if handler.body.iter().any(Stmt::is_continue_stmt) {
                        inside == Round::Ends
                            || (inside == Round::GoesOn && rest.round == Round::Ends)
                    } else {
                        // The rest of the round runs after the error, so it must not end the loop.
                        inside == Round::Ends && !rest.may_leave
                    }
                }));
            }
            Stmt::With(block) => add(&block.body),
            Stmt::If(branches) => {
                add(&branches.body);
                for clause in &branches.elif_else_clauses {
                    add(&clause.body);
                }
            }
            Stmt::Match(choice) => {
                for case in &choice.cases {
                    add(&case.body);
                }
            }
            // `continue` in another loop is about something else.
            _ => {}
        }
        rest = rest.after(std::slice::from_ref(stmt));
    }
}

/// How the round goes on from these statements. `has_acted` says whether something but a test ran before.
fn round_of(body: &[Stmt], has_acted: &mut bool) -> Round {
    let one_of =
        |bodies: &mut dyn Iterator<Item = &[Stmt]>, is_complete: bool, has_acted: &mut bool| {
            let before = *has_acted;
            let mut found = if is_complete {
                Round::Ends
            } else {
                Round::GoesOn
            };
            for body in bodies {
                let mut acted = before;
                match round_of(body, &mut acted) {
                    Round::StartsNext => return Round::StartsNext,
                    Round::GoesOn => found = Round::GoesOn,
                    Round::Ends => {}
                }
                *has_acted |= acted;
            }
            found
        };
    for stmt in body {
        let round = match stmt {
            Stmt::Continue(_) if *has_acted => Round::StartsNext,
            // Otherwise `continue` only passes over something, before anything was done with it.
            Stmt::Return(_) | Stmt::Break(_) | Stmt::Raise(_) | Stmt::Continue(_) => Round::Ends,
            Stmt::If(branches) => {
                let others = &branches.elif_else_clauses;
                let is_complete = others.last().is_some_and(|last| last.test.is_none());
                let others = others.iter().map(|clause| &*clause.body);
                let mut all = std::iter::once(&*branches.body).chain(others);
                one_of(&mut all, is_complete, has_acted)
            }
            Stmt::Match(choice) => {
                let last = choice.cases.last();
                let is_complete =
                    last.is_some_and(|case| case.guard.is_none() && case.pattern.is_irrefutable());
                one_of(
                    &mut choice.cases.iter().map(|case| &*case.body),
                    is_complete,
                    has_acted,
                )
            }
            Stmt::With(block) => round_of(&block.body, has_acted),
            Stmt::Try(attempt) => match round_of(&attempt.body, has_acted) {
                Round::GoesOn => round_of(&attempt.orelse, has_acted),
                round => round,
            },
            Stmt::Pass(_) => Round::GoesOn,
            _ => {
                *has_acted = true;
                Round::GoesOn
            }
        };
        if round != Round::GoesOn {
            return round;
        }
    }
    Round::GoesOn
}

/// Whether these statements may end the loop that they are in, with `break` or `return`.
fn leaves_loop(body: &[Stmt]) -> bool {
    #[derive(Default)]
    struct Exits {
        in_other_loop: bool,
        found: bool,
    }
    impl<'a> Visitor<'a> for Exits {
        fn visit_stmt(&mut self, stmt: &'a Stmt) {
            let outer = self.in_other_loop;
            match stmt {
                Stmt::FunctionDef(_) | Stmt::ClassDef(_) => return,
                Stmt::Return(_) => self.found = true,
                Stmt::Break(_) => self.found |= !outer,
                Stmt::For(_) | Stmt::While(_) => self.in_other_loop = true,
                _ => {}
            }
            walk_stmt(self, stmt);
            self.in_other_loop = outer;
        }

        // No statement is inside an expression.
        fn visit_expr(&mut self, _: &'a Expr) {}
    }
    let mut exits = Exits::default();
    exits.visit_body(body);
    exits.found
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
            "Let the error reach the caller. For a missing value, use a call that takes a default, \
             such as `d.get(key)` or `next(items, None)`. A fallback is right only when the \
             function's documentation promises that value and its callers expect it. Then record \
             the error too, where someone will see it. Catching fewer errors, logging or printing is \
             no fix while the caller still gets a made-up value, and neither is a helper that hides \
             the error.",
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
                "def f():\n    try:\n        return a()\n    except OSError as error:\n        _: object = error\n        return None",
                "def f():\n    try:\n        return a()\n    except OSError as error:\n        _ = error, 1\n        return None",
                "def f():\n    try:\n        return a()\n    except OSError as error:\n        error.args\n        return None",
                "def f():\n    try:\n        return a()\n    except KeyError as error:\n        return lambda: error",
                "def f():\n    try:\n        return a()\n    except KeyError as error:\n        return g(lambda error: error)",
                "def f(strict):\n    try:\n        return a()\n    except OSError:\n        if strict:\n            raise\n        return None",
                "try:\n    a()\nexcept OSError:\n    if strict:\n        pass",
                "failed = False\ntry:\n    a()\nexcept OSError:\n    failed = True\nif failed and strict:\n    raise RuntimeError",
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
                "def f():\n    try:\n        return a()\n    except OSError:\n        return self.fail('x')",
                "try:\n    a()\nexcept OSError:\n    if not missing_ok:\n        raise",
                "try:\n    x = a()\nexcept OSError:\n    if b:\n        raise\n    elif c:\n        raise ValueError\n    else:\n        raise KeyError",
                "try:\n    x = a()\nexcept OSError:\n    if b:\n        x = 1\n    raise",
                "try:\n    x = a()\nexcept KeyError:\n    assert False, 'never'",
                "failed = False\ntry:\n    x = a()\nexcept KeyError:\n    failed = True\nif failed:\n    raise RuntimeError",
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

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        if !file.mentions("except") {
            return;
        }
        let mut attempts = Attempts::default();
        attempts.visit_body(&file.module().body);
        let handlers = attempts.found.iter().flat_map(|(attempt, next)| {
            let handlers = handlers_of(attempt);
            handlers.map(move |handler| (handler, *next))
        });
        for (handler, next) in handlers {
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
            let mut reader = Reaction::to(handler);
            reader.visit_body(&handler.body);
            let is_raised_next = || next.is_some_and(|next| fails_next(file, handler, next));
            if !reader.found && !reader.raises && !is_raised_next() {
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

/// Every `try` of a file, each with the statement that surely runs right after one of its handlers ends,
/// if there is one from which a raise surely gets out.
#[derive(Default)]
struct Attempts<'a> {
    found: Vec<(&'a StmtTry, Option<&'a Stmt>)>,
    /// Inside a `with` or another `try`, which may drop a raise.
    may_drop: bool,
}

impl<'a> Visitor<'a> for Attempts<'a> {
    fn visit_body(&mut self, body: &'a [Stmt]) {
        for (index, stmt) in body.iter().enumerate() {
            if let Stmt::Try(attempt) = stmt {
                // A `finally` runs in between, and so may the other handlers of an `except*`.
                let is_direct = attempt.finalbody.is_empty() && !attempt.is_star;
                let next = body.get(index + 1);
                let next = next.filter(|_| is_direct && !self.may_drop);
                self.found.push((attempt, next));
            }
            self.visit_stmt(stmt);
        }
    }

    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        let outer = self.may_drop;
        self.may_drop = may_drop_inside(stmt, outer);
        walk_stmt(self, stmt);
        self.may_drop = outer;
    }

    // No statement is inside an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

/// Whether something around the statements in `stmt` may drop a raise: a `with` or a `try`.
fn may_drop_inside(stmt: &Stmt, outer: bool) -> bool {
    match stmt {
        Stmt::With(_) | Stmt::Try(_) => true,
        // This runs when it is called, somewhere else.
        Stmt::FunctionDef(_) => false,
        _ => outer,
    }
}

/// Whether a handler only sets names, and the statement after the `try` surely fails because of one of
/// them, as in `failed = True` and then `if failed: raise`. Nothing further on is looked at.
fn fails_next(file: &FileContext, handler: &ExceptHandlerExceptHandler, next: &Stmt) -> bool {
    let Stmt::If(check) = next else {
        return false;
    };
    let Some(mut flags) = flags_of(&handler.body) else {
        return false;
    };
    // Python deletes the name of the error when the handler ends.
    flags.retain(|(name, _)| handler.name.as_deref() != Some(*name));
    holds(&check.test, &flags) == Some(true) && surely_fails(file, &check.body)
}

/// What an assignment gives a value, and the value, with or without a type.
fn assignment(stmt: &Stmt) -> Option<(&[Expr], &Expr)> {
    match stmt {
        Stmt::Assign(assign) => Some((&assign.targets, &assign.value)),
        Stmt::AnnAssign(assign) => {
            let target = std::slice::from_ref(&*assign.target);
            Some((target, assign.value.as_deref()?))
        }
        _ => None,
    }
}

/// The names that these statements set to `True`, `False` or `None`, or `None` if they do anything but set
/// names to something plain. Any other value, such as `port = 80`, is a fallback and no flag.
fn flags_of(body: &[Stmt]) -> Option<Vec<(&str, &Expr)>> {
    let mut flags = Vec::new();
    for stmt in body {
        let (targets, value) = assignment(stmt)?;
        let is_empty_dict = value.as_dict_expr().is_some_and(ExprDict::is_empty);
        if !(only_mentions(value) || is_nothing(value) || is_empty_dict) {
            return None;
        }
        for target in targets {
            let name = target.as_name_expr()?.id.as_str();
            flags.retain(|(known, _)| *known != name);
            flags.extend(is_singleton(value).then_some((name, value)));
        }
    }
    Some(flags)
}

/// `True`, `False` and `None`.
fn is_singleton(value: &Expr) -> bool {
    value.is_none_literal_expr() || value.is_boolean_literal_expr()
}

/// Whether a condition is true with these flags, or `None` when something else has a say in it.
fn holds(test: &Expr, flags: &[(&str, &Expr)]) -> Option<bool> {
    let flag = |expr: &Expr| {
        let name = expr.as_name_expr()?.id.as_str();
        let (_, value) = flags.iter().find(|(flag, _)| *flag == name)?;
        Some(*value)
    };
    match test {
        Expr::UnaryOp(not) if not.op == UnaryOp::Not => Some(!holds(&not.operand, flags)?),
        // When the first part is true, Python doesn't look at the others.
        Expr::BoolOp(joined) if joined.op == BoolOp::Or => {
            holds(joined.values.first()?, flags).filter(|holds| *holds)
        }
        Expr::Compare(compare) => {
            let ([op], [left, right]) = (&*compare.ops, &*compare.operands) else {
                return None;
            };
            if !is_singleton(right) {
                return None;
            }
            let is_equal = ComparableExpr::from(flag(left)?) == ComparableExpr::from(right);
            match op {
                CmpOp::Is | CmpOp::Eq => Some(is_equal),
                CmpOp::IsNot | CmpOp::NotEq => Some(!is_equal),
                _ => None,
            }
        }
        _ => {
            let value = flag(test)?.as_boolean_literal_expr();
            Some(value.is_some_and(|literal| literal.value))
        }
    }
}

/// Whether a block raises or ends the program with an error, with only simple statements before that.
fn surely_fails(file: &FileContext, body: &[Stmt]) -> bool {
    for stmt in body {
        let call = match stmt {
            Stmt::Raise(raise) => {
                let Some(error) = raise.exc.as_deref() else {
                    return true;
                };
                let class = map_callable(error);
                // Nobody gives a quiet end such a name, and asking for the full one is slow in a huge file.
                if last_name(class).is_some_and(|name| name.ends_with("Error")) {
                    return true;
                }
                let names = file.full_names(class);
                let known = names.iter().filter_map(|name| name.rsplit('.').next());
                return known.chain(last_name(class)).all(|name| match name {
                    // Loops and generators take these for a normal end.
                    "StopIteration" | "StopAsyncIteration" | "GeneratorExit" => false,
                    // typer and click have an `Exit`, which means success unless it gets a number.
                    // `raise sys.exit(0)` ends the program before it raises anything.
                    "SystemExit" | "Exit" | "exit" | "_exit" | "quit" => {
                        error.as_call_expr().is_some_and(exits_with_error)
                    }
                    _ => true,
                });
            }
            _ if always_raises(stmt) => return true,
            Stmt::Expr(stmt) => stmt.value.as_call_expr(),
            Stmt::Assign(_) | Stmt::AnnAssign(_) | Stmt::AugAssign(_) => None,
            _ => return false,
        };
        if let Some(call) = call {
            let names = file.full_names(&call.func);
            let mut known = names.iter().filter_map(|name| name.rsplit('.').next());
            let is_exit = |name: &str| matches!(name, "exit" | "_exit" | "quit");
            if known.any(is_exit) || last_name(&call.func).is_some_and(is_exit) {
                return names == ["sys.exit"] && exits_with_error(call);
            }
        }
        // Whoever runs a generator may stop there.
        if any_over_stmt(stmt, |expr| {
            expr.is_yield_expr() || expr.is_yield_from_expr()
        }) {
            return false;
        }
    }
    false
}

/// Whether a block surely fails with a raise. This is quick for a block that has none.
fn raises_next(file: &FileContext, body: &[Stmt]) -> bool {
    let is_simple = |stmt: &&Stmt| {
        matches!(
            stmt,
            Stmt::Expr(_) | Stmt::Assign(_) | Stmt::AnnAssign(_) | Stmt::AugAssign(_)
        )
    };
    let next = body.iter().find(|stmt| !is_simple(stmt));
    next.is_some_and(always_raises) && surely_fails(file, body)
}

/// Whether `sys.exit(...)`, `SystemExit(...)` or `Exit(code=...)` surely says that something went wrong: with
/// a text, or a number that is not 0. Systems keep only the last byte of the number.
fn exits_with_error(call: &ExprCall) -> bool {
    let code = match (&*call.arguments.args, &*call.arguments.keywords) {
        ([code], []) => code,
        ([], [keyword]) if keyword.arg.as_deref() == Some("code") => &keyword.value,
        _ => return false,
    };
    match code {
        Expr::StringLiteral(_) | Expr::FString(_) => true,
        Expr::NumberLiteral(number) => match &number.value {
            Number::Int(code) => code.as_u8().is_some_and(|code| code != 0),
            _ => false,
        },
        _ => false,
    }
}

/// Whether a condition is a constant that is true, as in `while True:`.
fn is_always_true(test: &Expr) -> bool {
    Truthiness::from_expr(test, |_| false).into_bool() == Some(true)
}

/// Whether a statement can do nothing but raise. People write `assert False` for that, too.
fn always_raises(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Raise(_) => true,
        Stmt::Assert(assert) => {
            assert.test.is_literal_expr()
                && Truthiness::from_expr(&assert.test, |_| false).into_bool() == Some(false)
        }
        _ => false,
    }
}

/// Handlers that return what the error says, in the place of a result.
struct ErrorAsResult {
    info: RuleInfo,
}

impl ErrorAsResult {
    fn new() -> Self {
        Self {
            info: describe(
                "no-error-as-result",
                "Bans returning the text of an error where a result is expected.",
                "Let the error propagate, or raise one of your own `from` it, and catch it where \
                 the user is told. Every caller has to notice this value, and nothing reminds it \
                 to. If callers must get a value, return a class of its own for a failure, so \
                 that a type checker asks them to handle it. Another key or a flag beside the \
                 text is no fix.",
                &[
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        return f'Error: {error}'",
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        return str(error)",
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        return 'Error: ' + str(error)",
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        return 'Error: %s' % error",
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        return 'Error: {}'.format(error)",
                    "def f():\n    try:\n        return {'ok': True, 'data': a()}\n    except Exception as error:\n        log(error)\n        return {'ok': False, 'error': str(error)}",
                    "async def f():\n    try:\n        return a(), None\n    except OSError as error:\n        return None, f'failed: {error}'",
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        text = f'Error: {error}'\n        log(text)\n        return text",
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        return dict(ok=False, error=str(error))",
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        text = str(error)\n        text = text[:200]\n        return text",
                    "import json\ndef f():\n    try:\n        return a()\n    except OSError as error:\n        return json.dumps({'error': str(error)})",
                    "import functools\ndef d(fn):\n    @functools.wraps(fn)\n    def g():\n        try:\n            return fn()\n        except OSError as error:\n            return f'{error}'\n    return g",
                    "class A:\n    @staticmethod\n    def f():\n        try:\n            return a()\n        except OSError as error:\n            if b:\n                return {'errors': [repr(error)]}\n            raise",
                ],
                &[
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        raise ValueError(f'Error: {error}') from error",
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        return Failure(str(error))",
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        log(f'failed: {error}')\n        return None",
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        return error.errno",
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        return error, None",
                    // It says what is wrong, so the text is the result.
                    "def problem_in(x):\n    try:\n        check(x)\n    except ValueError as error:\n        return str(error)\n    return None",
                    "def problems(x):\n    try:\n        check(x)\n    except ValueError as error:\n        return [f'bad: {error}']\n    return []",
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        text = str(error)\n        log(text)\n        text = 'busy'\n        return text",
                    // What a framework calls has to answer in the way that it wants.
                    "@app.get('/')\ndef f():\n    try:\n        return a()\n    except OSError as error:\n        return {'error': str(error)}",
                    "class A:\n    def __repr__(self):\n        try:\n            return a()\n        except Exception as error:\n            return f'<A: {error}>'",
                    "def f():\n    try:\n        return a()\n    except OSError as error:\n        def g():\n            return str(error)\n        raise",
                ],
            ),
        }
    }
}

impl Rule for ErrorAsResult {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn wants_stmts(&self) -> bool {
        true
    }

    fn on_stmt(&self, _: &FileContext, stmt: &Stmt, report: &mut Reporter) {
        let Stmt::FunctionDef(function) = stmt else {
            return;
        };
        let is_plain = |decorator: &Expr| {
            matches!(
                last_name(map_callable(decorator)),
                Some(
                    "staticmethod"
                        | "classmethod"
                        | "property"
                        | "cached_property"
                        | "override"
                        | "wraps"
                        | "cache"
                        | "lru_cache"
                )
            )
        };
        let mut decorators = function.decorator_list.iter();
        if matches!(function.name.as_str(), "__repr__" | "__str__")
            || !decorators.all(|decorator| is_plain(&decorator.expression))
        {
            return;
        }
        let mut returns = ErrorReturns {
            error: None,
            texts: Vec::new(),
            has_result: false,
            found: Vec::new(),
        };
        returns.visit_body(&function.body);
        for (value, error) in returns.found {
            // A function that otherwise gives nothing is there to say what is wrong.
            let is_container = value.is_dict_expr() || value.is_tuple_expr();
            if !returns.has_result && !is_container {
                continue;
            }
            report.report(
                value,
                format!("`{error}` is returned as if it were a result"),
            );
        }
    }
}

/// Where a function returns the text of the error that it is handling.
struct ErrorReturns<'a> {
    error: Option<&'a str>,
    /// The names that the handler gave such a text.
    texts: Vec<&'a str>,
    /// Whether anything but `None` and an empty text or list is returned outside of a handler.
    has_result: bool,
    found: Vec<(&'a Expr, &'a str)>,
}

impl<'a> Visitor<'a> for ErrorReturns<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(_) | Stmt::ClassDef(_) => return,
            Stmt::Return(end) => {
                if let Some(value) = end.value.as_deref() {
                    match self.error {
                        Some(error) if self.holds_text_of(value, error) => {
                            self.found.push((value, error));
                        }
                        Some(_) => {}
                        None => self.has_result |= !is_nothing(value),
                    }
                }
            }
            Stmt::Assign(assign) => {
                if let (Some(error), [Expr::Name(target)]) = (self.error, &*assign.targets) {
                    let holds = self.holds_text_of(&assign.value, error);
                    self.texts.retain(|name| *name != target.id.as_str());
                    if holds {
                        self.texts.push(target.id.as_str());
                    }
                }
            }
            _ => {}
        }
        walk_stmt(self, stmt);
    }

    fn visit_except_handler(&mut self, handler: &'a ExceptHandler) {
        let ExceptHandler::ExceptHandler(inner) = handler;
        let outer = self.error;
        let known = self.texts.len();
        self.error = inner.name.as_deref().or(outer);
        walk_except_handler(self, handler);
        self.error = outer;
        self.texts.truncate(known);
    }

    // No statement is inside an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

impl ErrorReturns<'_> {
    /// Whether a value is the text of an error, or a plain container with it. Most calls make something
    /// of their own from the text, such as an answer to a request.
    fn holds_text_of(&self, value: &Expr, error: &str) -> bool {
        let holds = |value: &Expr| self.holds_text_of(value, error);
        let is_error = |value: &Expr| {
            value
                .as_name_expr()
                .is_some_and(|name| name.id.as_str() == error)
        };
        match value {
            Expr::Name(name) => self.texts.contains(&name.id.as_str()),
            // `text[:200]`
            Expr::Subscript(part) => part.slice.is_slice_expr() && holds(&part.value),
            Expr::Dict(dict) => dict.items.iter().any(|item| holds(&item.value)),
            Expr::Tuple(tuple) => tuple.iter().any(holds),
            Expr::List(list) => list.iter().any(holds),
            Expr::FString(text) => text.value.elements().any(|element| match element {
                InterpolatedStringElement::Interpolation(part) => {
                    is_error(&part.expression) || holds(&part.expression)
                }
                InterpolatedStringElement::Literal(_) => false,
            }),
            Expr::BinOp(joined) => match joined.op {
                Operator::Add => holds(&joined.left) || holds(&joined.right),
                Operator::Mod => {
                    joined.left.is_string_literal_expr()
                        && (is_error(&joined.right)
                            || holds(&joined.right)
                            || joined
                                .right
                                .as_tuple_expr()
                                .is_some_and(|parts| parts.iter().any(is_error)))
                }
                _ => false,
            },
            Expr::Call(call) => match &*call.func {
                Expr::Name(name) if matches!(name.id.as_str(), "str" | "repr") => {
                    call.arguments.args.iter().any(is_error)
                }
                Expr::Name(name) if name.id == "dict" => call
                    .arguments
                    .keywords
                    .iter()
                    .any(|each| holds(&each.value)),
                Expr::Attribute(method) if method.attr.as_str() == "dumps" => {
                    call.arguments.args.iter().any(holds)
                }
                Expr::Attribute(method) => {
                    method.attr.as_str() == "format"
                        && method.value.is_string_literal_expr()
                        && call
                            .arguments
                            .args
                            .iter()
                            .any(|part| is_error(part) || holds(part))
                }
                _ => false,
            },
            _ => false,
        }
    }
}

/// `None`, `""` and `[]`.
fn is_nothing(value: &Expr) -> bool {
    value.is_none_literal_expr()
        || value
            .as_list_expr()
            .is_some_and(|list| list.elts.is_empty())
        || value
            .as_string_literal_expr()
            .is_some_and(|text| text.value.is_empty())
}

/// Calls to a helper that takes a function, runs it, and hides whatever goes wrong in it.
struct HidingHelper {
    info: RuleInfo,
}

impl HidingHelper {
    fn new() -> Self {
        Self {
            info: describe(
                "no-error-hiding-helper",
                "Bans calling a helper that runs a function and hides every error in it.",
                "Catch the one error you expect, at this call, and say what a failure means here. \
                 If a method may be missing, catch AttributeError around that call only. Another \
                 helper of the same kind is no fix.",
                &[
                    "def _try(fn):\n    try:\n        return fn()\n    except Exception:\n        return None\nx = _try(lambda: a.b())",
                    "def _try(fn, default=None):\n    try:\n        return fn()\n    except:\n        return default\nx = _try(a.b)",
                    "def quiet(fn, *args):\n    try:\n        fn(*args)\n    except BaseException:\n        pass\nquiet(a, 1)",
                    "def quiet(fn):\n    try:\n        fn()\n    except Exception:\n        if DEBUG:\n            assert False\nquiet(a)",
                    "async def quiet(fn):\n    result = None\n    try:\n        result = await fn()\n    except (ValueError, Exception):\n        result = 0\n    return result\nasync def f():\n    await quiet(a)",
                    "class A:\n    def _try(self, fn):\n        try:\n            return fn()\n        except Exception:\n            return None\n    def f(self):\n        return self._try(a.b)",
                    "from contextlib import suppress\ndef quiet(fn):\n    with suppress(Exception):\n        fn()\nquiet(a)",
                    "class A:\n    @staticmethod\n    def _try(fn):\n        try:\n            return fn()\n        except Exception:\n            return dict()\nx = A._try(a)",
                    "def quiet(fn, name):\n    try:\n        value = fn()\n    except Exception:\n        value = None\n    if name == 'x':\n        raise ValueError(name)\n    return value\nquiet(a, 'b')",
                    "def run(fn):\n    try:\n        value = fn()\n    except Exception:\n        return None\n    if not isinstance(value, str):\n        raise TypeError\n    return value\nrun(a)",
                    "def run(fn, x):\n    try:\n        value = fn()\n    except Exception:\n        if x:\n            return None\n        else:\n            return 0\n    if not isinstance(value, str):\n        raise TypeError\n    return value\nrun(a, b)",
                    "def two(fn, other):\n    try:\n        x = fn()\n    except Exception:\n        x = None\n    try:\n        y = other()\n    except Exception:\n        raise RuntimeError\n    return x, y\ntwo(a, b)",
                ],
                &[
                    "def _try(fn):\n    try:\n        return fn()\n    except KeyError:\n        return None\nx = _try(a)",
                    "def _try(fn):\n    try:\n        return fn()\n    except Exception as error:\n        log(error)\n        return None\nx = _try(a)",
                    "def retry(fn):\n    try:\n        return fn()\n    except Exception:\n        return fn()\nx = retry(a)",
                    "def run(fn):\n    try:\n        return fn()\n    except Exception:\n        x = None\n        assert False, 'never'\nrun(a)",
                    "def load(path):\n    try:\n        return read(path)\n    except Exception:\n        return None\nx = load(a)",
                    // Only its definition is here, and that is for the other rules.
                    "def _try(fn):\n    try:\n        return fn()\n    except Exception:\n        return None",
                    "def retry(fn):\n    for left in (2, 1, 0):\n        try:\n            return fn()\n        except Exception:\n            if left == 0:\n                raise\nretry(a)",
                    "def retry(fn):\n    for _ in range(3):\n        try:\n            return fn()\n        except Exception:\n            continue\n    raise RuntimeError\nretry(a)",
                    "def raises(fn):\n    try:\n        fn()\n    except Exception:\n        return True\n    raise AssertionError\nraises(a)",
                    "from contextlib import suppress\ndef quiet(fn):\n    with suppress(KeyError):\n        fn()\nquiet(a)",
                    "def wait(fn, deadline):\n    while True:\n        if now() > deadline:\n            raise TimeoutError\n        try:\n            return fn()\n        except Exception:\n            continue\nwait(a, 1)",
                    "def retry(fn):\n    for _ in range(2):\n        try:\n            return fn()\n        except Exception:\n            pass\n    return fn()\nretry(a)",
                    "def check(fn):\n    failed = False\n    try:\n        fn()\n    except Exception:\n        failed = True\n    if failed:\n        raise RuntimeError\ncheck(a)",
                    "def run(fn):\n    result = None\n    try:\n        result = fn()\n    except Exception:\n        pass\n    if result is None:\n        raise RuntimeError\n    return result\nrun(a)",
                    "def run(fn):\n    result = None\n    try:\n        with lock:\n            result = fn()\n    except Exception:\n        pass\n    if result is None:\n        raise RuntimeError\n    return result\nrun(a)",
                    "def run(fn):\n    result = None\n    try:\n        log(result := fn())\n    except Exception:\n        pass\n    if result is None:\n        raise RuntimeError\n    return result\nrun(a)",
                    "def run(all, fn):\n    errors = 0\n    for each in all:\n        try:\n            fn(each)\n        except Exception:\n            errors += 1\n    if errors:\n        raise RuntimeError\nrun(a, b)",
                    "def raises(fn):\n    try:\n        fn()\n    except Exception:\n        pass\n    else:\n        raise AssertionError\nraises(a)",
                    "class A:\n    @classmethod\n    def parse(cls, text):\n        try:\n            return cls(text)\n        except Exception:\n            return None\nA.parse('x')",
                    "def parse(text, kind=int):\n    try:\n        return kind(text)\n    except Exception:\n        return None\nparse('1')",
                    "class A:\n    def _try(self, fn):\n        try:\n            return fn()\n        except Exception:\n            return None\ndef _try(fn):\n    return fn()\nx = _try(a)",
                ],
            ),
        }
    }
}

impl Rule for HidingHelper {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        if !file.mentions("except") && !file.mentions("suppress") {
            return;
        }
        let mut helpers = Helpers(Vec::new());
        helpers.visit_body(&file.module().body);
        if helpers.0.is_empty() {
            return;
        }
        let mut calls = Calls(Vec::new());
        calls.visit_body(&file.module().body);
        for call in calls.0 {
            let (name, owner) = match &*call.func {
                Expr::Name(name) => (name.id.as_str(), None),
                Expr::Attribute(method) => (method.attr.as_str(), Some(&*method.value)),
                _ => continue,
            };
            if !helpers
                .0
                .iter()
                .any(|each| each.function.name.as_str() == name)
                || owner.is_some_and(|owner| file.may_be_unknown(owner))
            {
                continue;
            }
            // When only some of what this may run hides errors, it is not clear which one it is.
            let hides = |at: &Option<TextRange>| {
                at.is_some_and(|at| {
                    let mut helpers = helpers.0.iter();
                    helpers.any(|each| each.function.range() == at && each.hides_for(call))
                })
            };
            let defined = file.defined_at(&call.func);
            if !defined.is_empty() && defined.iter().all(hides) {
                report.report(
                    call,
                    format!(
                        "`{name}` hides errors in here that nobody expected, even a typing mistake"
                    ),
                );
            }
        }
    }
}

/// A function that calls one of its parameters, and turns whatever that raises into a value or nothing.
struct Helper<'a> {
    function: &'a StmtFunctionDef,
    /// The parameters whose errors it hides only when a call gives them, because they have a lambda
    /// as their default, as in `key=lambda row: row.id`. Empty when it always hides errors.
    if_given: Vec<&'a str>,
}

impl<'a> Helper<'a> {
    fn of(function: &'a StmtFunctionDef) -> Option<Self> {
        // `cls(text)` runs no function that was given to this one. Neither does a parameter such as
        // `kind=int`, unless the call says so.
        let given = |is_wanted: fn(Option<&Expr>) -> bool| -> Vec<&'a str> {
            let all = function.parameters.iter_non_variadic_params();
            all.filter(|parameter| is_wanted(parameter.default.as_deref()))
                .map(|parameter| parameter.name().as_str())
                .filter(|name| !matches!(*name, "self" | "cls"))
                .collect()
        };
        let hides = |functions| Runner { functions }.hides_in(&function.body, &[], false);
        if hides(given(|default| {
            default.is_none_or(Expr::is_none_literal_expr)
        })) {
            return Some(Self {
                function,
                if_given: Vec::new(),
            });
        }
        let mut if_given = given(|default| default.is_some_and(Expr::is_lambda_expr));
        if_given.retain(|name| hides(vec![name]));
        (!if_given.is_empty()).then_some(Self { function, if_given })
    }

    fn hides_for(&self, call: &ExprCall) -> bool {
        let parameters = &self.function.parameters;
        let by_position = parameters.posonlyargs.iter().chain(&parameters.args);
        // `self` is not among the arguments of `runner.safe(load)`.
        let has_owner = by_position.clone().next().is_some_and(|first| {
            call.func.is_attribute_expr() && matches!(first.name().as_str(), "self" | "cls")
        });
        self.if_given.is_empty()
            || self.if_given.iter().any(|name| {
                let position = by_position
                    .clone()
                    .skip(usize::from(has_owner))
                    .position(|each| each.name().as_str() == *name)
                    .unwrap_or(usize::MAX);
                call.arguments.find_argument_value(name, position).is_some()
            })
    }
}

/// The functions of a file that hide errors.
struct Helpers<'a>(Vec<Helper<'a>>);

impl<'a> Visitor<'a> for Helpers<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        self.0
            .extend(stmt.as_function_def_stmt().and_then(Helper::of));
        walk_stmt(self, stmt);
    }

    // No statement is inside an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

/// A function that is given others to run.
struct Runner<'a> {
    functions: Vec<&'a str>,
}

impl Runner<'_> {
    /// Whether something in a block hides every error of a function that was given. `after` has what
    /// runs after the block, and `is_retried` says whether a loop around it raises at some point.
    fn hides_in(&self, body: &[Stmt], after: &[&[Stmt]], is_retried: bool) -> bool {
        body.iter().enumerate().any(|(index, stmt)| {
            let mut after = after.to_vec();
            after.push(&body[index + 1..]);
            let hides_in = |body: &[Stmt]| self.hides_in(body, &after, is_retried);
            match stmt {
                Stmt::Try(attempt) => {
                    let is_hidden = |handler: &ExceptHandlerExceptHandler| {
                        // What comes after sees nothing of the `try` when the handler returns.
                        let tried = if always_returns(&handler.body) {
                            &[][..]
                        } else {
                            &*attempt.body
                        };
                        hides_everything(handler)
                            && !is_retried
                            && !raises(&attempt.orelse)
                            && !self.fails_in(&after, &[tried, &handler.body])
                    };
                    (self.runs_one(&attempt.body) && handlers(stmt).any(is_hidden))
                        || hides_in(&attempt.body)
                        || handlers(stmt).any(|handler| hides_in(&handler.body))
                        || hides_in(&attempt.orelse)
                        || hides_in(&attempt.finalbody)
                }
                Stmt::With(block) => {
                    let is_suppressed = block.items.iter().any(|item| {
                        item.context_expr.as_call_expr().is_some_and(|call| {
                            last_name(&call.func) == Some("suppress")
                                && call.arguments.args.iter().any(is_every_error)
                        })
                    });
                    (is_suppressed && self.runs_one(&block.body)) || hides_in(&block.body)
                }
                Stmt::If(branches) => {
                    let others = &branches.elif_else_clauses;
                    hides_in(&branches.body) || others.iter().any(|other| hides_in(&other.body))
                }
                Stmt::Match(choice) => choice.cases.iter().any(|case| hides_in(&case.body)),
                Stmt::For(each) => {
                    self.hides_in(&each.body, &after, is_retried || raises(&each.body))
                        || hides_in(&each.orelse)
                }
                Stmt::While(each) => {
                    self.hides_in(&each.body, &after, is_retried || raises(&each.body))
                        || hides_in(&each.orelse)
                }
                _ => false,
            }
        })
    }

    fn runs_one(&self, body: &[Stmt]) -> bool {
        let mut calls = Calls(Vec::new());
        calls.visit_body(body);
        calls.0.iter().any(|call| {
            let name = call.func.as_name_expr();
            name.is_some_and(|name| self.functions.contains(&name.id.as_str()))
        })
    }

    /// Whether a failure still gets out in what comes after a `try`: it raises, runs the function
    /// once more, or raises depending on what the `try` or its handler set, as in `if failed: raise`.
    fn fails_in(&self, after: &[&[Stmt]], attempt: &[&[Stmt]]) -> bool {
        let mut set = SetNames(HashSet::new());
        for body in attempt {
            set.visit_body(body);
        }
        after.iter().copied().flatten().any(|stmt| match stmt {
            Stmt::Raise(_) => true,
            Stmt::Return(_) | Stmt::Expr(_) | Stmt::Assign(_) => {
                self.runs_one(std::slice::from_ref(stmt))
            }
            Stmt::If(branches) => {
                let mut names = Names(Vec::new());
                names.visit_expr(&branches.test);
                names.0.iter().any(|name| set.0.contains(name)) && raises(&branches.body)
            }
            _ => false,
        })
    }
}

/// Every name that a block gives a value, also with `:=`.
struct SetNames<'a>(HashSet<&'a str>);

impl<'a> Visitor<'a> for SetNames<'a> {
    fn visit_expr(&mut self, expr: &'a Expr) {
        let name = expr.as_name_expr().filter(|name| name.ctx.is_store());
        self.0.extend(name.map(|name| name.id.as_str()));
        walk_expr(self, expr);
    }
}

/// Whether every way through a block ends with a `return`.
fn always_returns(body: &[Stmt]) -> bool {
    match body.last() {
        Some(Stmt::Return(_)) => true,
        Some(Stmt::If(branches)) => {
            let others = &branches.elif_else_clauses;
            others.last().is_some_and(|last| last.test.is_none())
                && always_returns(&branches.body)
                && others.iter().all(|other| always_returns(&other.body))
        }
        _ => false,
    }
}

/// Whether there is a `raise` anywhere in a block, apart from functions in it.
fn raises(body: &[Stmt]) -> bool {
    struct Finder(bool);
    impl<'a> Visitor<'a> for Finder {
        fn visit_stmt(&mut self, stmt: &'a Stmt) {
            if !stmt.is_function_def_stmt() {
                self.0 |= stmt.is_raise_stmt();
                walk_stmt(self, stmt);
            }
        }
    }
    let mut finder = Finder(false);
    finder.visit_body(body);
    finder.0
}

struct Names<'a>(Vec<&'a str>);

impl<'a> Visitor<'a> for Names<'a> {
    fn visit_expr(&mut self, expr: &'a Expr) {
        self.0
            .extend(expr.as_name_expr().map(|name| name.id.as_str()));
        walk_expr(self, expr);
    }
}

struct Calls<'a>(Vec<&'a ExprCall>);

impl<'a> Visitor<'a> for Calls<'a> {
    fn visit_expr(&mut self, expr: &'a Expr) {
        self.0.extend(expr.as_call_expr());
        walk_expr(self, expr);
    }
}

/// Whether a handler catches every error, never raises, and calls nothing that could record the error.
fn hides_everything(handler: &ExceptHandlerExceptHandler) -> bool {
    let catches_all = match handler.type_.as_deref() {
        None => true,
        Some(Expr::Tuple(kinds)) => kinds.iter().any(is_every_error),
        Some(kind) => is_every_error(kind),
    };
    let mut calls = Calls(Vec::new());
    calls.visit_body(&handler.body);
    let mut reader = Reaction::to(handler);
    reader.visit_body(&handler.body);
    catches_all
        && !raises(&handler.body)
        && !reader.raises
        && !reader.found
        && calls.0.iter().all(|call| makes_empty(call))
}

pub(crate) fn is_every_error(kind: &Expr) -> bool {
    matches!(last_name(kind), Some("Exception" | "BaseException"))
}

/// `dict()`, which is `{}`.
fn makes_empty(call: &ExprCall) -> bool {
    call.arguments.is_empty()
        && call.func.as_name_expr().is_some_and(|name| {
            matches!(name.id.as_str(), "dict" | "list" | "set" | "tuple" | "str")
        })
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

impl<'a> Reaction<'a> {
    fn to(handler: &'a ExceptHandlerExceptHandler) -> Self {
        Self {
            error: handler.name.as_deref(),
            in_value: false,
            in_call: false,
            found: false,
            raises: false,
        }
    }

    /// Reads blocks of which only one runs. `is_complete` says whether one of them always does.
    fn read_branches<'b>(&mut self, bodies: impl Iterator<Item = &'b [Stmt]>, is_complete: bool) {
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
        self.raises |= always_raises(stmt);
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
        let acts = match stmt {
            Stmt::Expr(stmt) => !stmt.value.is_yield_expr() && !stmt.value.is_yield_from_expr(),
            Stmt::Return(end) => {
                let value = end.value.as_deref().map(|value| match value {
                    Expr::Await(awaited) => &*awaited.value,
                    _ => value,
                });
                let call = value.and_then(Expr::as_call_expr);
                call.is_some_and(|call| records(&call.func))
            }
            _ => false,
        };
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
            Expr::Call(call) => !self.in_value || reads_current_error(call),
            Expr::Name(name) => name.ctx.is_load() && self.error == Some(name.id.as_str()),
            _ => false,
        };
        let outside = self.in_call;
        self.in_call |= expr.is_call_expr();
        walk_expr(self, expr);
        self.in_call = outside;
    }
}

/// `error` or `error.args` on a line of its own, or `_ = error`. All mention a name and do nothing with it.
fn drops_a_name(stmt: &Stmt) -> bool {
    let is_ignored = |target: &Expr| target.as_name_expr().is_some_and(|name| name.id == "_");
    match stmt {
        Stmt::Expr(stmt) => only_mentions(&stmt.value),
        Stmt::Assign(stmt) => stmt.targets.iter().all(is_ignored) && only_mentions(&stmt.value),
        Stmt::AnnAssign(stmt) => {
            is_ignored(&stmt.target) && stmt.value.as_deref().is_none_or(only_mentions)
        }
        _ => false,
    }
}

/// Names, their attributes and plain values, also several of them. Reading those does nothing.
fn only_mentions(value: &Expr) -> bool {
    match value {
        Expr::Name(_) => true,
        Expr::Attribute(attribute) => only_mentions(&attribute.value),
        Expr::Tuple(tuple) => tuple.iter().all(only_mentions),
        _ => value.is_literal_expr(),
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

/// `traceback.format_exc()`, `sys.exc_info()` and `sys.exception()` use the error without naming it. So
/// does `ExceptionInfo`, a class that several packages have for the current error.
fn reads_current_error(call: &ExprCall) -> bool {
    let function = &*call.func;
    match last_name(function) {
        Some("format_exc" | "exc_info" | "ExceptionInfo") => true,
        Some("from_current") => owner_name(function) == Some("ExceptionInfo"),
        // Loggers and futures have a method of that name too.
        Some("exception") => {
            owner_name(function) == Some("sys")
                || (function.is_name_expr() && call.arguments.is_empty())
        }
        _ => false,
    }
}

/// `log.warning(...)`, `sys.exit(...)` and `self.fail(...)`, which say what went wrong also when they are returned.
fn records(function: &Expr) -> bool {
    match last_name(function) {
        Some("debug" | "info" | "warning" | "error" | "exception" | "critical" | "log") => {
            owner_name(function).is_some_and(|name| {
                let name = name.trim_matches('_').to_ascii_lowercase();
                matches!(&*name, "log" | "logging") || name.ends_with("logger")
                    // `logging.getLogger("x").warning(...)`
                    || matches!(&*name, "getlogger" | "get_logger")
            })
        }
        Some("fail") => true,
        Some("exit") => function.is_name_expr() || owner_name(function) == Some("sys"),
        _ => false,
    }
}

/// `log` in `log.warning` and `self.log.warning`, and `find_log` in `find_log().warning`.
fn owner_name(function: &Expr) -> Option<&str> {
    last_name(map_callable(&function.as_attribute_expr()?.value))
}

fn handlers(stmt: &Stmt) -> impl Iterator<Item = &ExceptHandlerExceptHandler> {
    stmt.as_try_stmt().into_iter().flat_map(handlers_of)
}

pub(crate) fn handlers_of(stmt: &StmtTry) -> impl Iterator<Item = &ExceptHandlerExceptHandler> {
    stmt.handlers
        .iter()
        .map(|ExceptHandler::ExceptHandler(handler)| handler)
}

pub(crate) fn does_nothing(body: &[Stmt]) -> bool {
    body.iter().all(|stmt| match stmt {
        Stmt::Pass(_) | Stmt::Continue(_) => true,
        Stmt::Expr(expr) => expr.value.is_literal_expr(),
        _ => false,
    })
}

/// Whether nothing happens here apart from raising, as in `if not missing_ok: raise`. There is no fallback then.
fn only_raises(body: &[Stmt]) -> bool {
    let mut raises = false;
    for stmt in body {
        let raises_here = match stmt {
            _ if always_raises(stmt) => Some(true),
            Stmt::If(branches) => {
                let others = branches.elif_else_clauses.iter();
                let others = others.map(|clause| &*clause.body);
                one_only_raises(std::iter::once(&*branches.body).chain(others))
            }
            Stmt::Match(choice) => one_only_raises(choice.cases.iter().map(|case| &*case.body)),
            _ => does_nothing(std::slice::from_ref(stmt)).then_some(false),
        };
        let Some(raises_here) = raises_here else {
            return false;
        };
        raises |= raises_here;
    }
    raises
}

/// Whether one of these branches only raises, or `None` when another does more than nothing.
/// It reads each branch once: twice would take twice as long with each level of nesting.
fn one_only_raises<'a>(branches: impl Iterator<Item = &'a [Stmt]>) -> Option<bool> {
    let mut raises = false;
    for branch in branches {
        if only_raises(branch) {
            raises = true;
        } else if !does_nothing(branch) {
            return None;
        }
    }
    Some(raises)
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
pub(crate) fn header(file: &FileContext, handler: &ExceptHandlerExceptHandler) -> TextRange {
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
