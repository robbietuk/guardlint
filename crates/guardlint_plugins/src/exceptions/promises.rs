//! Handlers that swallow an error which the docstring promises to the caller.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use guardlint_core::ast::visitor::{Visitor, walk_stmt};
use guardlint_core::ast::{
    BoolOp, CmpOp, Expr, ExprStringLiteral, Number, Stmt, StmtFor, StmtFunctionDef, StmtIf,
    StmtTry, StmtWhile, StmtWith,
};
use guardlint_core::{Catch, FileContext, Ranged, Reporter, Rule, RuleInfo, TextRange, TextSize};
use regex::Regex;

use super::{
    Names, SetNames, always_raises, assignment, caught, handlers_of, header, holds, is_every_error,
    is_nothing, raises,
};
use crate::{describe, last_name, off_by_default};

pub(super) struct BrokenPromise {
    info: RuleInfo,
}

impl BrokenPromise {
    pub(super) fn new() -> Self {
        Self {
            info: off_by_default(describe(
                "no-broken-promise",
                "Bans catching an error that the docstring says the function raises, without raising it again.",
                "Let the error reach the caller: delete the handler, or end it with `raise`. The callers \
                 rely on the docstring. Logging the error, catching fewer errors, or deleting the \
                 promise from the docstring is no fix. If this handler is about something else than the \
                 promise, give that part a function of its own, or say why with an exception.",
                &[
                    "def f(x):\n    \"\"\"Read.\n\n    Raises:\n        ValueError: If it is no number.\n    \"\"\"\n    try:\n        return int(x)\n    except ValueError:\n        log.exception(\"bad\")\n        return 0",
                    "def f(x):\n    \"\"\"Read.\n\n    Raises\n    ------\n    KeyError, ValueError\n        If it is missing.\n    \"\"\"\n    try:\n        return y[x]\n    except Exception as error:\n        print(error)\n        return 0",
                    "import json\ndef f(x):\n    \"\"\"Read.\n\n    :raises ValueError: If it is no JSON.\n    \"\"\"\n    try:\n        return json.loads(x)\n    except json.JSONDecodeError:\n        return {}",
                    "def f(x):\n    \"\"\"Read. A missing key must raise KeyError.\"\"\"\n    try:\n        return y[x]\n    except LookupError:\n        pass",
                    "def f(x):\n    \"\"\"Send. Any other error, such as ValueError, must propagate.\"\"\"\n    try:\n        return send(x)\n    except:\n        return None",
                    "from contextlib import suppress\ndef f(x):\n    \"\"\"Read. A missing key must raise KeyError.\"\"\"\n    with suppress(KeyError):\n        return y[x]",
                    "class Closed(Exception): ...\nclass Locked(Closed): ...\ndef f(x):\n    \"\"\"Read; raise Closed if it is not open.\"\"\"\n    try:\n        return x.read()\n    except Locked:\n        return \"\"",
                    "def f(x):\n    \"\"\"Read.\n\n    Raises:\n        ValueError: If it is no number.\n    \"\"\"\n    try:\n        n = int(x)\n    except ValueError:\n        n = 0\n    if n < 0:\n        raise ValueError(n)\n    return n",
                ],
                &[
                    "def f(x):\n    \"\"\"Read.\n\n    Raises:\n        ValueError: If it is no number.\n    \"\"\"\n    return int(x)",
                    "def f(x):\n    \"\"\"Read.\n\n    Raises:\n        ValueError: If it is no number.\n    \"\"\"\n    try:\n        return int(x)\n    except ValueError as error:\n        log(error)\n        raise",
                    "def f(x):\n    \"\"\"Read.\n\n    Raises:\n        ValueError: If it is no number.\n    \"\"\"\n    try:\n        return int(x)\n    except TypeError:\n        return 0",
                    "def f(x):\n    \"\"\"Read.\n\n    Raises:\n        ValueError: If it is no number.\n    \"\"\"\n    try:\n        return int(x)\n    except ValueError:\n        if x:\n            raise\n        return 0",
                    "def f(x):\n    \"\"\"Read.\n\n    Raises:\n        ValueError: If it is no number.\n    \"\"\"\n    try:\n        return int(x)\n    except ValueError:\n        raise\n    except Exception:\n        return 0",
                    "def f(x):\n    \"\"\"Read.\n\n    Raises:\n        Exception: If anything fails.\n    \"\"\"\n    try:\n        return int(x)\n    except ValueError:\n        return 0",
                    "def f(x):\n    \"\"\"Read. Never raises ValueError.\"\"\"\n    try:\n        return int(x)\n    except ValueError:\n        return 0",
                    "def f(x):\n    \"\"\"Read.\n\n    Raises:\n        ValueError: If it is no number.\n    \"\"\"\n    for each in x:\n        try:\n            return int(each)\n        except ValueError:\n            pass\n    raise ValueError(x)",
                    "def f(x):\n    \"\"\"Read.\n\n    Raises:\n        ValueError: If it is no number.\n    \"\"\"\n    problem = None\n    try:\n        n = int(x)\n    except ValueError as error:\n        problem = error\n    if problem:\n        raise problem\n    return n",
                    "def f(x):\n    \"\"\"Read.\n\n    Raises:\n        ValueError: If it is no number.\n    \"\"\"\n    try:\n        return int(x)\n    finally:\n        try:\n            x.close()\n        except ValueError:\n            pass",
                ],
            )),
        }
    }
}

impl Rule for BrokenPromise {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        if !file.mentions("except") && !file.mentions("suppress") {
            return;
        }
        let mut functions = Functions { file, report };
        functions.visit_body(&file.module().body);
    }
}

struct Functions<'f, 'a> {
    file: &'f FileContext<'a>,
    report: &'f mut Reporter,
}

impl<'a> Visitor<'a> for Functions<'_, 'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if let Stmt::FunctionDef(function) = stmt {
            check(self.file, function, self.report);
        }
        walk_stmt(self, stmt);
    }

    // No statement is inside an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

fn check(file: &FileContext, function: &StmtFunctionDef, report: &mut Reporter) {
    let Some(docstring) = docstring_of(function) else {
        return;
    };
    let promises = promises_in(docstring.value.to_str());
    if promises.is_empty() {
        return;
    }
    let mut attempts = Attempts {
        found: Vec::new(),
        may_suppress: file.mentions("suppress"),
    };
    attempts.visit_body(&function.body);
    let raised = Raised::of(function);
    for attempt in attempts.found {
        let mut open = promises.clone();
        for handler in attempt.handlers(file) {
            let mut swallowed = Vec::new();
            open.retain(|name| {
                let catch = catches(file, &handler.kinds, name, docstring);
                if matches!(catch, Catch::Always | Catch::Sometimes) {
                    swallowed.push(format!("`{name}`"));
                }
                // Python runs only the first handler that fits.
                catch != Catch::Always
            });
            if swallowed.is_empty()
                || may_raise(file, handler.body)
                || raises_later(file, function, &raised, attempt, &handler)
            {
                continue;
            }
            report.report(
                handler.place,
                format!(
                    "{} is caught and not raised again, but the docstring of `{}` promises {}",
                    handler.caught,
                    function.name,
                    swallowed.join(" and "),
                ),
            );
        }
    }
}

/// Something that may catch what a block raises.
#[derive(Clone, Copy)]
enum Attempt<'a> {
    Try(&'a StmtTry),
    /// `with suppress(ValueError):`, if the call is that.
    With(&'a StmtWith),
}

/// An `except`, or a `suppress(...)`, which is one with nothing in it.
struct Handler<'a> {
    range: TextRange,
    place: TextRange,
    caught: String,
    /// `None` for a bare `except`.
    kinds: Vec<Option<&'a Expr>>,
    error: Option<&'a str>,
    body: &'a [Stmt],
}

impl<'a> Attempt<'a> {
    /// The body, and the `else`, which an error skips.
    fn success(self) -> Vec<TextRange> {
        let orelse = match self {
            Self::Try(attempt) => &*attempt.orelse,
            Self::With(_) => &[],
        };
        let blocks = [self.body(), orelse].into_iter();
        let ends = blocks.filter_map(|block| block.first().zip(block.last()));
        ends.map(|(first, last)| TextRange::new(first.start(), last.end()))
            .collect()
    }

    fn body(self) -> &'a [Stmt] {
        match self {
            Self::Try(attempt) => &attempt.body,
            Self::With(block) => &block.body,
        }
    }

    fn handlers(self, file: &FileContext) -> Vec<Handler<'a>> {
        match self {
            Self::Try(attempt) => handlers_of(attempt)
                .map(|handler| Handler {
                    range: handler.range(),
                    place: header(file, handler),
                    caught: caught(file, handler),
                    kinds: match handler.type_.as_deref() {
                        Some(Expr::Tuple(kinds)) => kinds.iter().map(Some).collect(),
                        kind => vec![kind],
                    },
                    error: handler.name.as_deref(),
                    body: &handler.body,
                })
                .collect(),
            Self::With(block) => {
                let calls = block.items.iter().rev();
                let calls = calls.filter_map(|item| item.context_expr.as_call_expr());
                calls
                    .filter(|call| {
                        let names = file.full_names(&call.func);
                        names.iter().any(|name| name == "contextlib.suppress")
                    })
                    .map(|call| Handler {
                        range: block.range(),
                        place: call.range(),
                        caught: {
                            let kinds = call.arguments.args.iter();
                            let kinds: Vec<_> = kinds.map(|kind| file.text(kind)).collect();
                            format!("`{}`", kinds.join(", "))
                        },
                        kinds: call.arguments.args.iter().map(Some).collect(),
                        error: None,
                        body: &[],
                    })
                    .collect()
            }
        }
    }
}

fn docstring_of(function: &StmtFunctionDef) -> Option<&ExprStringLiteral> {
    let first = function.body.first()?.as_expr_stmt()?;
    first.value.as_string_literal_expr()
}

/// Whether a handler of these errors catches what the docstring calls `name`.
fn catches(
    file: &FileContext,
    kinds: &[Option<&Expr>],
    name: &str,
    docstring: &ExprStringLiteral,
) -> Catch {
    let last = name.rsplit('.').next().unwrap_or(name);
    let one = |kind: Option<&Expr>| {
        let found = file.catches(kind, name, docstring);
        // An error from a package that is not installed, or that only a function called from here knows.
        let is_same = || match kind {
            Some(kind) if !is_every_error(kind) => last_name(kind) == Some(last),
            _ => last.ends_with("Error") || last.ends_with("Exception"),
        };
        if found == Catch::Unknown && is_same() {
            Catch::Always
        } else {
            found
        }
    };
    let found: Vec<_> = kinds.iter().map(|kind| one(*kind)).collect();
    let either = [Catch::Always, Catch::Sometimes, Catch::Unknown];
    let either = either.into_iter().find(|catch| found.contains(catch));
    either.unwrap_or(Catch::Never)
}

/// Every `try` of a function from which an error could get out to the caller.
struct Attempts<'a> {
    found: Vec<Attempt<'a>>,
    may_suppress: bool,
}

impl<'a> Visitor<'a> for Attempts<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            // This runs when it is called, somewhere else.
            Stmt::FunctionDef(_) | Stmt::ClassDef(_) => {}
            Stmt::Try(attempt) => {
                self.found.push(Attempt::Try(attempt));
                self.visit_body(&attempt.body);
                self.visit_body(&attempt.orelse);
                for handler in handlers_of(attempt) {
                    // What goes wrong while cleaning up is not what the caller has to hear of.
                    if !handler.body.last().is_some_and(always_raises) {
                        self.visit_body(&handler.body);
                    }
                }
            }
            Stmt::With(block) if self.may_suppress => {
                self.found.push(Attempt::With(block));
                self.visit_body(&block.body);
            }
            _ => walk_stmt(self, stmt),
        }
    }

    // No statement is inside an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

/// Whether a handler has a `raise` that can run, or calls something that never returns.
fn may_raise(file: &FileContext, body: &[Stmt]) -> bool {
    struct Raises<'f, 'a> {
        file: &'f FileContext<'a>,
        found: bool,
    }
    impl<'a> Visitor<'a> for Raises<'_, '_> {
        fn visit_body(&mut self, body: &'a [Stmt]) {
            for stmt in body {
                self.visit_stmt(stmt);
                // Nothing after this runs.
                if matches!(stmt, Stmt::Return(_) | Stmt::Continue(_) | Stmt::Break(_)) {
                    break;
                }
            }
        }

        fn visit_stmt(&mut self, stmt: &'a Stmt) {
            let is_end = |call: &Expr| never_returns(self.file, call);
            let is_quiet = stmt.as_raise_stmt().is_some_and(|raise| {
                let error = raise.exc.as_deref();
                error.is_some_and(|error| ends_quietly(self.file, error))
            });
            self.found |= (always_raises(stmt) && !is_quiet)
                || match stmt {
                    Stmt::FunctionDef(_) | Stmt::ClassDef(_) => return,
                    Stmt::Expr(stmt) => is_end(&stmt.value),
                    Stmt::Return(end) => end.value.as_deref().is_some_and(is_end),
                    _ => false,
                };
            walk_stmt(self, stmt);
        }

        // No statement is inside an expression.
        fn visit_expr(&mut self, _: &'a Expr) {}
    }
    let mut raises = Raises { file, found: false };
    raises.visit_body(body);
    raises.found
}

/// Whether this ends the program as if nothing went wrong: `sys.exit()`, `sys.exit(0)`, or the same with `SystemExit`.
fn ends_quietly(file: &FileContext, end: &Expr) -> bool {
    let (class, code) = match end {
        Expr::Call(call) => match (&*call.arguments.args, &*call.arguments.keywords) {
            ([], []) => (&*call.func, None),
            ([code], []) => (&*call.func, Some(code)),
            ([], [keyword]) => (&*call.func, Some(&keyword.value)),
            _ => return false,
        },
        _ => (end, None),
    };
    let is_good = code.is_none_or(|code| {
        let number = code.as_number_literal_expr();
        code.is_none_literal_expr()
            || number.is_some_and(|number| matches!(&number.value, Number::Int(code) if *code == 0))
    });
    is_good
        && file.full_names(class).iter().any(|name| {
            let last = name.rsplit('.').next();
            matches!(last, Some("SystemExit" | "exit" | "_exit" | "quit"))
        })
}

/// Whether the function goes on after a handler and raises in the end: always, as when every attempt failed, or
/// because of what the handler set, as in `problem = error` and then `raise problem`.
fn raises_later(
    file: &FileContext,
    function: &StmtFunctionDef,
    raised: &Raised,
    attempt: Attempt,
    handler: &Handler,
) -> bool {
    if leaves_function(handler.body) {
        return false;
    }
    let names_set = |body: &[Stmt]| -> HashSet<String> {
        let mut set = SetNames(HashSet::new());
        set.visit_body(body);
        set.0.into_iter().map(ToString::to_string).collect()
    };
    let set = names_set(handler.body);
    let end = handler.range.end();
    // `row = None`, and then the `try` that sets it.
    let start = attempt.body().first().map_or(end, Ranged::start);
    let set_by_attempt = names_set(attempt.body());
    let before: Vec<_> = set_by_attempt
        .iter()
        .filter(|name| !set.contains(*name))
        .filter_map(|name| {
            let values = raised.values.get(name.as_str())?;
            let before = values[..values.partition_point(|(at, _)| *at < start)].last()?;
            Some((name.as_str(), before.1?))
        })
        .collect();
    let mut known = values_after(handler.body);
    known.extend(before.iter().copied());
    let way = Way {
        file,
        raised,
        success: attempt.success(),
        handler,
        set: &set,
        known,
        in_loop: Cell::new(false),
    };
    if way.ends_in_raise(&function.body, true) {
        return true;
    }
    let is_later = |raised: &HashMap<&str, TextSize>, name: &str| {
        raised.get(name).is_some_and(|&at| at >= end)
    };
    let is_raised_for = |name: &str, value: &Expr| {
        let last = Plain::of(value).and_then(|kind| raised.last_holding.get(&(name, kind)));
        last.is_some_and(|&at| at >= end)
    };
    if set.iter().any(|name| is_later(&raised.alone, name)) {
        return true;
    }
    let has_error = |value: &Expr| {
        handler.error.is_some_and(|error| {
            let mut names = Names(Vec::new());
            names.visit_expr(value);
            names.0.contains(&error)
        })
    };
    let is_raised = |stmt: &Stmt| match stmt {
        Stmt::Assign(_) | Stmt::AnnAssign(_) => assignment(stmt).is_some_and(|(targets, value)| {
            targets.iter().any(|target| match target {
                Expr::Name(name) => {
                    (has_error(value) && is_later(&raised.mentioned, &name.id))
                        || is_raised_for(&name.id, value)
                }
                // `errors[name] = error`
                Expr::Subscript(item) => {
                    raised.is_checked(&item.value, end)
                        || (has_error(value) && raised.is_collected(&item.value, end))
                }
                _ => false,
            })
        }),
        // A loop may get to the check before it gets here again.
        Stmt::AugAssign(count) => count
            .target
            .as_name_expr()
            .is_some_and(|name| raised.checks.contains_key(name.id.as_str())),
        // `errors.append(error)`, or `failed.append(item)`
        Stmt::Expr(stmt) => stmt.value.as_call_expr().is_some_and(|call| {
            call.func.as_attribute_expr().is_some_and(|method| {
                matches!(
                    method.attr.as_str(),
                    "append" | "add" | "extend" | "appendleft"
                ) && (raised.is_checked(&method.value, end)
                    || (call.arguments.args.iter().any(has_error)
                        && raised.is_collected(&method.value, end)))
            })
        }),
        _ => false,
    };
    if handler.body.iter().any(is_raised) {
        return true;
    }
    // `if row is None: raise` after that.
    before
        .into_iter()
        .any(|(name, value)| is_raised_for(name, value))
}

/// The names that a handler surely leaves with a plain value, see [`is_plain`].
fn values_after(body: &[Stmt]) -> Vec<(&str, &Expr)> {
    let mut known: HashMap<&str, &Expr> = HashMap::new();
    for stmt in body {
        let mut set = SetNames(HashSet::new());
        set.visit_stmt(stmt);
        known.retain(|name, _| !set.0.contains(name));
        if let Some((targets, value)) = assignment(stmt)
            && is_plain(value)
        {
            let names = targets.iter().filter_map(Expr::as_name_expr);
            known.extend(names.map(|name| (name.id.as_str(), value)));
        }
    }
    known.into_iter().collect()
}

/// `True`, `False`, or a value that says "nothing". [`holds`] knows whether these are true.
fn is_plain(value: &Expr) -> bool {
    Plain::of(value).is_some()
}

/// The way that a function takes after a handler.
struct Way<'w, 'a> {
    file: &'w FileContext<'a>,
    raised: &'w Raised<'w>,
    /// Where the function is only when nothing went wrong.
    success: Vec<TextRange>,
    handler: &'w Handler<'w>,
    /// The names that the handler sets.
    set: &'w HashSet<String>,
    /// The values that are known after it.
    known: Vec<(&'w str, &'w Expr)>,
    /// Whether the innermost loop around the handler was looked at.
    in_loop: Cell<bool>,
}

impl Way<'_, '_> {
    /// Whether these statements, with the handler somewhere in them, raise after it. Without `is_last`, the
    /// handler may skip the end of them, as with `continue`.
    fn ends_in_raise(&self, body: &[Stmt], is_last: bool) -> bool {
        let handler = self.handler.range;
        let at = body.partition_point(|stmt| stmt.end() < handler.end());
        let Some(around) = body.get(at) else {
            return false;
        };
        if !around.range().contains_range(handler) {
            return false;
        }
        let is_inside = match around {
            Stmt::With(block) => {
                !suppresses(self.file, block) && self.ends_in_raise(&block.body, is_last)
            }
            Stmt::If(branches) => {
                let others = branches.elif_else_clauses.iter().map(|other| &*other.body);
                let mut all = std::iter::once(&*branches.body).chain(others);
                all.any(|body| self.ends_in_raise(body, is_last))
            }
            Stmt::Match(choice) => {
                let mut cases = choice.cases.iter();
                cases.any(|case| self.ends_in_raise(&case.body, is_last))
            }
            Stmt::Try(outer) => {
                let mut others = handlers_of(outer);
                (handlers_of(outer).all(|other| other.body.last().is_some_and(always_raises))
                    && self.ends_in_raise(&outer.body, is_last))
                    || others.any(|other| self.ends_in_raise(&other.body, is_last))
                    || self.ends_in_raise(&outer.orelse, is_last)
            }
            Stmt::For(StmtFor { body, orelse, .. })
            | Stmt::While(StmtWhile { body, orelse, .. }) => {
                self.ends_in_raise(body, false)
                    || self.ends_in_raise(orelse, is_last)
                    || (!self.may_skip_else(around)
                        && self.surely_raises(orelse)
                        && self.returns_nothing_made_up(around.end()))
            }
            _ => false,
        };
        let after = &body[at + 1..];
        let last = if self.surely_raises(after) {
            after.last()
        } else {
            after.iter().find(|stmt| self.is_last_attempt(stmt))
        };
        is_inside || (is_last && last.is_some_and(|last| self.returns_nothing_made_up(last.end())))
    }

    /// Whether these statements end in a raise, or in a last attempt that raises if it fails.
    fn surely_raises(&self, body: &[Stmt]) -> bool {
        body.last().is_some_and(|last| match last {
            Stmt::With(block) => !suppresses(self.file, block) && self.surely_raises(&block.body),
            Stmt::If(branches) => {
                let first = (Some(&*branches.test), &*branches.body);
                let others = branches.elif_else_clauses.iter();
                let others = others.map(|other| (other.test.as_ref(), &*other.body));
                for (test, body) in std::iter::once(first).chain(others) {
                    if test.is_some_and(|test| is_surely(test, false, &self.known)) {
                        continue;
                    }
                    if !self.surely_raises(body) {
                        return false;
                    }
                    if test.is_none_or(|test| is_surely(test, true, &self.known)) {
                        return true;
                    }
                }
                false
            }
            Stmt::Try(attempt) => {
                let mut others = handlers_of(attempt);
                others.all(|other| other.body.last().is_some_and(always_raises))
                    && (!attempt.handlers.is_empty() || self.surely_raises(&attempt.body))
            }
            Stmt::For(_) | Stmt::While(_) => self.is_last_attempt(last),
            Stmt::Expr(stmt) => never_returns(self.file, &stmt.value),
            _ => always_raises(last),
        })
    }

    /// Whether this is a loop that raises in its `else`, when none of its rounds worked.
    fn is_last_attempt(&self, stmt: &Stmt) -> bool {
        match stmt {
            Stmt::For(StmtFor { orelse, .. }) | Stmt::While(StmtWhile { orelse, .. }) => {
                self.surely_raises(orelse)
            }
            _ => false,
        }
    }

    /// Whether a `break` may end this loop although no attempt worked.
    fn may_skip_else(&self, around: &Stmt) -> bool {
        let is_innermost = !self.in_loop.replace(true);
        let last = self.handler.body.last();
        let goes_on = is_innermost && last.is_some_and(Stmt::is_continue_stmt);
        let end = self.handler.range.end();
        let breaks = self.raised.breaks.get(&around.start());
        breaks.into_iter().flatten().any(|place| {
            let is_skipped = goes_on && place.at >= end;
            !is_skipped && self.may_reach(place)
        })
    }

    /// Whether no `return` between the handler and `last` reads a name that the handler set.
    fn returns_nothing_made_up(&self, last: TextSize) -> bool {
        let end = self.handler.range.end();
        !self.set.iter().any(|name| {
            let places = self.raised.returned.get(name.as_str());
            let mut places = places.into_iter().flatten().rev();
            places.any(|place| place.at >= end && place.at < last && self.may_reach(place))
        })
    }

    /// Whether the function may get to a place after the error, with the values that the handler left.
    fn may_reach(&self, place: &Place) -> bool {
        if self.success.iter().any(|block| block.contains(place.at)) {
            return false;
        }
        let end = self.handler.range.end();
        let mut next = place.condition;
        while let Some(condition) = next.and_then(|index| self.raised.conditions.get(index)) {
            let test = condition.test;
            // An earlier one was looked at with other values.
            if test.start() >= end && is_surely(test, !condition.is_true, &self.known) {
                return false;
            }
            next = condition.outer;
        }
        true
    }
}

/// Whether a condition is always `wanted` with these values.
fn is_surely(test: &Expr, wanted: bool, known: &[(&str, &Expr)]) -> bool {
    match test {
        // `page and page.ok` is false when `page` is.
        Expr::BoolOp(joined) if joined.op == BoolOp::And && !wanted => {
            let mut parts = joined.values.iter();
            parts.any(|part| is_surely(part, false, known))
        }
        _ => holds(test, known) == Some(wanted),
    }
}

fn suppresses(file: &FileContext, block: &StmtWith) -> bool {
    file.mentions("suppress") && !Attempt::With(block).handlers(file).is_empty()
}

/// Whether this is a call that always raises, by its type, or ends the program with an error.
fn never_returns(file: &FileContext, call: &Expr) -> bool {
    call.is_call_expr()
        && file.type_name(call).as_deref() == Some("Never")
        && !ends_quietly(file, call)
}

/// What a function raises, by the names in it. A name has only its last place, so that no handler has to look
/// through the whole function.
#[derive(Default)]
struct Raised<'a> {
    /// `raise problem`, also `from problem`.
    alone: HashMap<&'a str, TextSize>,
    /// `return problem`, or with more around it.
    returned: HashMap<&'a str, Vec<Place>>,
    /// Each `break`, by the start of its loop, apart from those in a `try`, which end a round that worked.
    breaks: HashMap<TextSize, Vec<Place>>,
    /// Every condition that leads to a place, as chains from the inner to the outer one.
    conditions: Vec<Condition<'a>>,
    condition: Option<usize>,
    /// The loop that `break` ends here.
    in_loop: Option<TextSize>,
    /// `raise Failed(str(problem))` too.
    mentioned: HashMap<&'a str, TextSize>,
    /// `if failed:` with a raise in it.
    checks: HashMap<&'a str, Vec<&'a StmtIf>>,
    /// Where each name gets a value, and the value if it is plain, see [`is_plain`].
    values: HashMap<&'a str, Vec<(TextSize, Option<&'a Expr>)>>,
    /// The checks that hold when the name has this value, see [`Plain`].
    last_holding: HashMap<(&'a str, Plain), TextSize>,
}

struct Place {
    at: TextSize,
    /// The index of the innermost condition that leads here.
    condition: Option<usize>,
}

struct Condition<'a> {
    test: &'a Expr,
    /// Whether it has to be true or false to get there.
    is_true: bool,
    outer: Option<usize>,
}

/// Whether a test on a list is true when the list has something in it: `failed`, or `len(failed)` compared with more
/// than nothing. A test such as `not pages` is about a list that is empty.
fn says_filled(test: &Expr) -> bool {
    let is_length = |expr: &Expr| {
        expr.as_call_expr()
            .is_some_and(|call| last_name(&call.func) == Some("len"))
    };
    match test {
        Expr::Name(_) => true,
        Expr::Compare(compare) => {
            let is_zero = |expr: &Expr| {
                let number = expr.as_number_literal_expr();
                number.is_some_and(|number| matches!(&number.value, Number::Int(n) if *n == 0))
            };
            match (&*compare.ops, &*compare.operands) {
                ([CmpOp::Gt | CmpOp::GtE], [length, _]) => is_length(length),
                ([CmpOp::Eq], [length, other]) => is_length(length) && !is_zero(other),
                _ => false,
            }
        }
        _ => is_length(test),
    }
}

/// The kinds of plain values, see [`is_plain`]. [`holds`] gives the same for all of a kind.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Plain {
    None,
    Bool(bool),
    Empty,
}

impl Plain {
    fn of(value: &Expr) -> Option<Self> {
        if let Some(value) = value.as_boolean_literal_expr() {
            Some(Self::Bool(value.value))
        } else if value.is_none_literal_expr() {
            Some(Self::None)
        } else {
            is_nothing(value).then_some(Self::Empty)
        }
    }
}

impl<'a> Raised<'a> {
    fn of(function: &'a StmtFunctionDef) -> Self {
        let mut raised = Self::default();
        raised.visit_body(&function.body);
        for (&name, checks) in &raised.checks {
            let values = raised.values.get(name).into_iter().flatten();
            let values: HashMap<_, _> = values
                .filter_map(|(_, value)| Some((Plain::of((*value)?)?, (*value)?)))
                .collect();
            for (kind, value) in values {
                let mut last = checks.iter().rev();
                let last = last.find(|check| holds(&check.test, &[(name, value)]) == Some(true));
                let last = last.map(|check| ((name, kind), check.start()));
                raised.last_holding.extend(last);
            }
        }
        raised
    }

    /// Whether `if failed:` with a raise in it follows after `end`, for this list.
    fn is_checked(&self, list: &Expr, end: TextSize) -> bool {
        let name = list.as_name_expr().map(|name| name.id.as_str());
        let found = name.and_then(|name| self.checks.get(name)?.last());
        found.is_some_and(|check| check.start() >= end && says_filled(&check.test))
    }

    /// Whether something after `end` raises because of what is in this list or dictionary.
    fn is_collected(&self, list: &Expr, end: TextSize) -> bool {
        list.as_name_expr().is_some_and(|name| {
            let name = name.id.as_str();
            let last_check = self.checks.get(name).and_then(|checks| checks.last());
            self.mentioned.get(name).is_some_and(|&at| at >= end)
                || last_check.is_some_and(|check| check.start() >= end)
        })
    }
}

impl<'a> Raised<'a> {
    fn add_condition(&mut self, test: &'a Expr, is_true: bool) {
        self.conditions.push(Condition {
            test,
            is_true,
            outer: self.condition,
        });
        self.condition = Some(self.conditions.len() - 1);
    }

    fn place(&self, stmt: &Stmt) -> Place {
        Place {
            at: stmt.start(),
            condition: self.condition,
        }
    }

    fn visit_branches(&mut self, branches: &'a StmtIf) {
        let outer = self.condition;
        self.add_condition(&branches.test, true);
        self.visit_body(&branches.body);
        self.condition = outer;
        self.add_condition(&branches.test, false);
        for other in &branches.elif_else_clauses {
            let before = self.condition;
            if let Some(test) = &other.test {
                self.add_condition(test, true);
            }
            self.visit_body(&other.body);
            self.condition = before;
            if let Some(test) = &other.test {
                self.add_condition(test, false);
            }
        }
        // After `if page is None: continue`, the rest of the block runs only with a page.
        let leaves = matches!(
            branches.body.last(),
            Some(Stmt::Return(_) | Stmt::Raise(_) | Stmt::Continue(_) | Stmt::Break(_))
        );
        self.condition = outer;
        if leaves {
            self.add_condition(&branches.test, false);
        }
    }

    fn visit_loop(&mut self, start: TextSize, body: &'a [Stmt], orelse: &'a [Stmt]) {
        let outer = self.in_loop.replace(start);
        self.visit_body(body);
        self.in_loop = outer;
        self.visit_body(orelse);
    }
}

impl<'a> Visitor<'a> for Raised<'a> {
    fn visit_body(&mut self, body: &'a [Stmt]) {
        let outer = self.condition;
        for stmt in body {
            self.visit_stmt(stmt);
        }
        self.condition = outer;
    }

    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(_) | Stmt::ClassDef(_) => return,
            Stmt::Raise(raise) => {
                for part in [&raise.exc, &raise.cause].into_iter().flatten() {
                    if let Expr::Name(name) = &**part {
                        self.alone.insert(name.id.as_str(), stmt.start());
                    }
                    let mut names = Names(Vec::new());
                    names.visit_expr(part);
                    let names = names.0.into_iter();
                    self.mentioned
                        .extend(names.map(|name| (name, stmt.start())));
                }
            }
            Stmt::Return(end) => {
                let mut names = Names(Vec::new());
                if let Some(value) = &end.value {
                    names.visit_expr(value);
                }
                let names = names.0.into_iter();
                for name in names {
                    let place = self.place(stmt);
                    self.returned.entry(name).or_default().push(place);
                }
            }
            Stmt::Assign(_) | Stmt::AnnAssign(_) => {
                if let Some((targets, value)) = assignment(stmt) {
                    let value = Some(value).filter(|value| is_plain(value));
                    for name in targets.iter().filter_map(Expr::as_name_expr) {
                        let known = self.values.entry(name.id.as_str()).or_default();
                        known.push((stmt.start(), value));
                    }
                }
            }
            Stmt::Break(_) => {
                if let Some(in_loop) = self.in_loop {
                    let place = self.place(stmt);
                    self.breaks.entry(in_loop).or_default().push(place);
                }
            }
            Stmt::If(check) => {
                if raises(&check.body) {
                    let mut names = Names(Vec::new());
                    names.visit_expr(&check.test);
                    for name in names.0 {
                        self.checks.entry(name).or_default().push(check);
                    }
                }
                return self.visit_branches(check);
            }
            Stmt::For(StmtFor { body, orelse, .. })
            | Stmt::While(StmtWhile { body, orelse, .. }) => {
                return self.visit_loop(stmt.start(), body, orelse);
            }
            Stmt::Try(attempt) => {
                let in_loop = self.in_loop.take();
                self.visit_body(&attempt.body);
                self.visit_body(&attempt.orelse);
                self.in_loop = in_loop;
                for handler in handlers_of(attempt) {
                    self.visit_body(&handler.body);
                }
                return self.visit_body(&attempt.finalbody);
            }
            _ => {}
        }
        walk_stmt(self, stmt);
    }

    // No statement is inside an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

/// Whether there is a `return` in a block, apart from functions in it.
fn leaves_function(body: &[Stmt]) -> bool {
    struct Finder(bool);
    impl<'a> Visitor<'a> for Finder {
        fn visit_stmt(&mut self, stmt: &'a Stmt) {
            if !stmt.is_function_def_stmt() {
                self.0 |= stmt.is_return_stmt();
                walk_stmt(self, stmt);
            }
        }

        // No statement is inside an expression.
        fn visit_expr(&mut self, _: &'a Expr) {}
    }
    let mut finder = Finder(false);
    finder.visit_body(body);
    finder.0
}

/// An error as docstrings write it: `ValueError`, `shop.Closed`, or either in backticks, with a role of Sphinx.
const NAME: &str = r"(?::[\w:]+:)?[`*\[]*[~!]?((?:\w+\.)*_?[A-Z]\w*)[`*\]]*";

/// The pattern for one or more of these, as in "`KeyError`, `OSError` or `ValueError`".
fn several() -> String {
    let and = r"(?:,\s*or\b|,\s*and\b|,|/|\||\bor\b|\band\b)";
    format!(r"{NAME}(?:\s*{and}\s*{NAME})*")
}

static LISTS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&several()).expect("the pattern is valid"));
static NAMES: LazyLock<Regex> = LazyLock::new(|| Regex::new(NAME).expect("the pattern is valid"));
/// One or more errors with nothing, a colon or a condition behind them.
static ENTRY: LazyLock<Regex> = LazyLock::new(|| {
    let list = several();
    Regex::new(&format!(
        r"^\s*(?:[-*]\s+)?({list})\s*(?::|$|\b(?:if|when|for|unless)\b)"
    ))
    .expect("the pattern is valid")
});
static FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*:(?:raises?|except|exception)(?::\s*|\s+)").expect("the pattern is valid")
});
static RAISE: LazyLock<Regex> = LazyLock::new(|| {
    let list = several();
    Regex::new(&format!(r"\b[Rr]aises?\s+(?:an?\s+)?({list})")).expect("the pattern is valid")
});
static MUST_PROPAGATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bmust\s+(?:propagate|be\s+raised)\b").expect("the pattern is valid")
});

/// What follows a list of errors. Otherwise its last names may belong to something else, as in "raise `KeyError`, and
/// `ValueError` is ignored".
static LIST_END: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:$|[.;:)]|(?:if|when|for|unless|on)\b)|^\s*\n\s*\n")
        .expect("the pattern is valid")
});

/// "Any error except `ValueError` must propagate" promises the opposite.
static EXCEPTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:except|excluding|others?|otherwise|else|but|besides|apart|rest|not)\b")
        .expect("the pattern is valid")
});

/// "Any other error, such as `KeyError`, must propagate" does promise that one.
static OTHERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bother\s+\w+\s*,?\s*\(?(?:such as|for example|e\.g\.|like|including),?\s")
        .expect("the pattern is valid")
});

/// The errors that a docstring says the function raises: in a section with or without a line below its heading, in
/// fields of Sphinx, and in sentences such as "must raise `ValueError`" and "`KeyError` must propagate".
fn promises_in(docstring: &str) -> Vec<String> {
    let mut found: Vec<&str> = Vec::new();
    let lines: Vec<&str> = docstring.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        if let Some(field) = FIELD.find(line) {
            found.extend(entry(&line[field.end()..]));
        } else if matches!(line.trim(), "Raises" | "Raises:") {
            found.extend(section(line, &lines[index + 1..]));
        } else if let Some(rest) = line.trim_start().strip_prefix("Raises:") {
            found.extend(entry(rest));
        }
    }
    let is_duty = |word: &str| {
        let duties = ["must", "will", "should"];
        duties.iter().any(|duty| word.eq_ignore_ascii_case(duty))
    };
    for phrase in RAISE.captures_iter(docstring) {
        // "Comparing arrays raises a TypeError" is about something else.
        let before = phrase
            .get(0)
            .map_or(docstring, |all| &docstring[..all.start()]);
        let before = before.trim_end();
        let is_start = before.is_empty() || before.ends_with(['.', ';']);
        let last_word = before.rsplit(char::is_whitespace).next();
        if is_start || last_word.is_some_and(is_duty) {
            let list = phrase.get(1);
            let names = list.map_or(Vec::new(), |list| names_in(list.as_str()));
            let is_whole = list.is_some_and(|list| LIST_END.is_match(&docstring[list.end()..]));
            let count = if is_whole { names.len() } else { 1 };
            found.extend(names.into_iter().take(count));
        }
    }
    let mut last_end = 0;
    for phrase in MUST_PROPAGATE.find_iter(docstring) {
        // Not back to the start each time, which would be slow for a long text without a full stop.
        let before = &docstring[last_end..phrase.start()];
        last_end = phrase.end();
        let ends = [". ", ".\n", ";", "\n\n"].iter().filter_map(|end| {
            let all = before.match_indices(end).map(|(at, _)| at);
            all.filter(|&at| !before[..at].ends_with("e.g")).last()
        });
        let clause = &before[ends.max().unwrap_or(0)..];
        let (start, clause) = OTHERS.find(clause).map_or(("", clause), |found| {
            (&clause[..found.start()], &clause[found.end()..])
        });
        if EXCEPTION.is_match(start) || EXCEPTION.is_match(clause) {
            continue;
        }
        let clause = clause.trim_matches(|sign: char| sign.is_whitespace() || ".;".contains(sign));
        let is_error = |name: &&str| name.ends_with("Error") || name.ends_with("Exception");
        let list = LISTS.find(clause);
        // Elsewhere, "and" may join two sentences: "Return 0 for `ValueError`, and `KeyError` must propagate".
        if list.is_some_and(|list| list.as_str() == clause) {
            found.extend(names_in(clause).into_iter().filter(is_error));
        } else {
            found.extend(names_in(clause).into_iter().rfind(is_error));
        }
    }
    let mut promises: Vec<String> = Vec::new();
    for name in found {
        // "Raises Exception" says nothing about which error it is.
        let is_every = matches!(name.rsplit('.').next(), Some("Exception" | "BaseException"));
        if !is_every && !promises.iter().any(|known| known == name) {
            promises.push(name.to_string());
        }
    }
    promises
}

/// The errors at the start of a line, if nothing but a description follows.
fn entry(line: &str) -> Vec<&str> {
    let Some(names) = ENTRY.captures(line).and_then(|entry| entry.get(1)) else {
        return Vec::new();
    };
    names_in(names.as_str())
}

fn names_in(text: &str) -> Vec<&str> {
    let names = NAMES.captures_iter(text);
    names
        .filter_map(|name| Some(name.get(1)?.as_str()))
        .collect()
}

/// The errors in the lines below a heading.
fn section<'t>(heading: &str, lines: &[&'t str]) -> Vec<&'t str> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let is_rule =
        |line: &str| line.trim().len() >= 3 && line.trim().bytes().all(|byte| byte == b'-');
    let outer = indent(heading);
    let mut found = Vec::new();
    if lines.first().is_some_and(|line| is_rule(line)) {
        for (index, line) in lines.iter().enumerate().skip(1) {
            let is_heading = lines.get(index + 1).is_some_and(|next| is_rule(next));
            if !line.trim().is_empty() && (indent(line) < outer || is_heading) {
                break;
            }
            if indent(line) == outer {
                found.extend(entry(line));
            }
        }
        return found;
    }
    let mut inner = None;
    for line in lines.iter().filter(|line| !line.trim().is_empty()) {
        if indent(line) <= outer {
            break;
        }
        if indent(line) == *inner.get_or_insert(indent(line)) {
            found.extend(entry(line));
        }
    }
    found
}
