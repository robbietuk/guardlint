//! Handlers that swallow an error which the docstring promises to the caller.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use guardlint_core::ast::visitor::{Visitor, walk_stmt};
use guardlint_core::ast::{
    Expr, ExprStringLiteral, Number, Stmt, StmtFunctionDef, StmtIf, StmtTry, StmtWith,
};
use guardlint_core::{Catch, FileContext, Ranged, Reporter, Rule, RuleInfo, TextRange, TextSize};
use regex::Regex;

use super::{
    Names, SetNames, always_raises, assignment, caught, handlers_of, header, holds, is_every_error,
    is_singleton, raises,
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
                || raises_later(function, &raised, attempt.body(), &handler)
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
            let is_end = |call: &Expr| {
                call.is_call_expr()
                    && self.file.type_name(call).as_deref() == Some("Never")
                    && !ends_quietly(self.file, call)
            };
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
    function: &StmtFunctionDef,
    raised: &Raised,
    attempt: &[Stmt],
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
    // Every attempt or place to look failed. A value that the handler made up may still be returned before that.
    let is_returned = |name: &String| {
        let last = raised.returned.get(name.as_str());
        last.is_some_and(|&at| at >= end)
    };
    if raises_at_end(&function.body, end) && !set.iter().any(is_returned) {
        return true;
    }
    let is_later = |raised: &HashMap<&str, TextSize>, name: &str| {
        raised.get(name).is_some_and(|&at| at >= end)
    };
    let is_raised_for = |name: &str, value: &Expr| {
        let last = raised.last_holding.get(&(name, truth(value)));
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
                        || (is_singleton(value) && is_raised_for(&name.id, value))
                }
                // `errors[name] = error`
                Expr::Subscript(item) => has_error(value) && raised.is_collected(&item.value, end),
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
    // `row = None`, then the `try` that sets it, and `if row is None: raise` after that.
    let start = attempt.first().map_or(end, Ranged::start);
    names_set(attempt).iter().any(|name| {
        let values = raised
            .values
            .get(name.as_str())
            .map_or(&[][..], Vec::as_slice);
        let before = values[..values.partition_point(|(at, _)| *at < start)].last();
        !set.contains(name)
            && before
                .is_some_and(|(_, value)| value.is_some_and(|value| is_raised_for(name, value)))
    })
}

/// Whether the way from `end` to the end of these statements ends in a raise.
fn raises_at_end(body: &[Stmt], end: TextSize) -> bool {
    let Some(last) = body.last() else {
        return false;
    };
    match last {
        Stmt::With(block) => {
            let mut calls = block
                .items
                .iter()
                .filter_map(|item| item.context_expr.as_call_expr());
            !calls.any(|call| last_name(&call.func) == Some("suppress"))
                && raises_at_end(&block.body, end)
        }
        Stmt::If(branches) => {
            let others = &branches.elif_else_clauses;
            let has_else = others.last().is_some_and(|last| last.test.is_none());
            let others = others.iter().map(|clause| &*clause.body);
            let mut all = std::iter::once(&*branches.body).chain(others);
            // A branch before `end` does not run after it.
            has_else
                && all.all(|body| {
                    body.last().is_some_and(|last| last.end() < end) || raises_at_end(body, end)
                })
        }
        Stmt::Try(attempt) => {
            let mut others = handlers_of(attempt).peekable();
            last.start() >= end
                && others.peek().is_some()
                && others.all(|other| other.body.last().is_some_and(always_raises))
        }
        _ => last.start() >= end && always_raises(last),
    }
}

/// What a function raises, by the names in it. A name has only its last place, so that no handler has to look
/// through the whole function.
#[derive(Default)]
struct Raised<'a> {
    /// `raise problem`, also `from problem`.
    alone: HashMap<&'a str, TextSize>,
    /// `return problem`, or with more around it.
    returned: HashMap<&'a str, TextSize>,
    /// `raise Failed(str(problem))` too.
    mentioned: HashMap<&'a str, TextSize>,
    /// `if failed:` with a raise in it.
    checks: HashMap<&'a str, Vec<&'a StmtIf>>,
    /// Where each name gets a value, and the value if it is `True`, `False` or `None`.
    values: HashMap<&'a str, Vec<(TextSize, Option<&'a Expr>)>>,
    /// The checks that hold when the name has this value, see [`truth`].
    last_holding: HashMap<(&'a str, Option<bool>), TextSize>,
}

/// `None` for the value `None`.
fn truth(value: &Expr) -> Option<bool> {
    value.as_boolean_literal_expr().map(|value| value.value)
}

impl<'a> Raised<'a> {
    fn of(function: &'a StmtFunctionDef) -> Self {
        let mut raised = Self::default();
        raised.visit_body(&function.body);
        for (&name, checks) in &raised.checks {
            let values = raised.values.get(name).into_iter().flatten();
            let values: HashMap<_, _> = values
                .filter_map(|(_, value)| value.map(|value| (truth(value), value)))
                .collect();
            for (truth, value) in values {
                let mut last = checks.iter().rev();
                let last = last.find(|check| holds(&check.test, &[(name, value)]) == Some(true));
                let last = last.map(|check| ((name, truth), check.start()));
                raised.last_holding.extend(last);
            }
        }
        raised
    }

    /// Whether `if failed:` with a raise in it follows after `end`, for this list.
    fn is_checked(&self, list: &Expr, end: TextSize) -> bool {
        let name = list.as_name_expr().map(|name| name.id.as_str());
        let found = name.and_then(|name| self.checks.get(name)?.last());
        found.is_some_and(|check| check.start() >= end && check.test.is_name_expr())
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

impl<'a> Visitor<'a> for Raised<'a> {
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
                self.returned.extend(names.map(|name| (name, stmt.start())));
            }
            Stmt::Assign(_) | Stmt::AnnAssign(_) => {
                if let Some((targets, value)) = assignment(stmt) {
                    let value = Some(value).filter(|value| is_singleton(value));
                    for name in targets.iter().filter_map(Expr::as_name_expr) {
                        let known = self.values.entry(name.id.as_str()).or_default();
                        known.push((stmt.start(), value));
                    }
                }
            }
            Stmt::If(check) if raises(&check.body) => {
                let mut names = Names(Vec::new());
                names.visit_expr(&check.test);
                for name in names.0 {
                    self.checks.entry(name).or_default().push(check);
                }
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
    Regex::new(&format!(r"\b[Rr]aises?\s+(?:an?\s+)?{NAME}")).expect("the pattern is valid")
});
static MUST_PROPAGATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bmust\s+(?:propagate|be\s+raised)\b").expect("the pattern is valid")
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
            found.extend(phrase.get(1).map(|name| name.as_str()));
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
        let lists = LISTS.find_iter(clause).map(|list| names_in(list.as_str()));
        let errors = lists.map(|names| {
            let is_error = |name: &&str| name.ends_with("Error") || name.ends_with("Exception");
            names.into_iter().filter(is_error).collect::<Vec<_>>()
        });
        found.extend(
            errors
                .filter(|names| !names.is_empty())
                .last()
                .into_iter()
                .flatten(),
        );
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
