//! Handlers that swallow an error which the docstring promises to the caller.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use guardlint_core::ast::visitor::{Visitor, walk_stmt};
use guardlint_core::ast::{
    Expr, ExprStringLiteral, Stmt, StmtFor, StmtFunctionDef, StmtTry, StmtWhile, StmtWith,
};
use guardlint_core::{Catch, FileContext, Ranged, Reporter, Rule, RuleInfo, TextRange, TextSize};
use regex::Regex;

use super::{Names, SetNames, always_raises, caught, handlers_of, header, is_every_error, raises};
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
        if file.mentions("except") || file.mentions("suppress") {
            let mut finder = Finder {
                file,
                report,
                function: None,
                else_raises: false,
            };
            finder.visit_body(&file.module().body);
        }
    }
}

struct Finder<'f, 'a> {
    file: &'f FileContext<'a>,
    report: &'f mut Reporter,
    /// The function around this place, if its docstring promises something.
    function: Option<Function<'a>>,
    /// Whether the innermost loop raises when it ends without a `break`.
    else_raises: bool,
}

struct Function<'a> {
    name: &'a str,
    docstring: &'a ExprStringLiteral,
    promises: Vec<String>,
    ends_in_raise: bool,
    /// The last `return` that reads each name.
    returned: HashMap<&'a str, TextSize>,
}

/// An `except`, or a `suppress(...)`, which is one with nothing in it.
struct Handler<'a> {
    end: TextSize,
    place: TextRange,
    caught: String,
    /// `None` for a bare `except`.
    kinds: Vec<Option<&'a Expr>>,
    body: &'a [Stmt],
}

impl<'a> Function<'a> {
    fn of(function: &'a StmtFunctionDef) -> Option<Self> {
        let docstring = function.body.first()?.as_expr_stmt()?;
        let docstring = docstring.value.as_string_literal_expr()?;
        let promises = promises_in(docstring.value.to_str());
        (!promises.is_empty()).then(|| Self {
            name: &function.name,
            docstring,
            promises,
            ends_in_raise: function.body.last().is_some_and(always_raises),
            returned: returns_in(&function.body).0,
        })
    }
}

impl<'a> Finder<'_, 'a> {
    fn check_try(&mut self, attempt: &'a StmtTry) {
        let handlers = handlers_of(attempt).map(|handler| Handler {
            end: handler.end(),
            place: header(self.file, handler),
            caught: caught(self.file, handler),
            kinds: match handler.type_.as_deref() {
                Some(Expr::Tuple(kinds)) => kinds.iter().map(Some).collect(),
                kind => vec![kind],
            },
            body: &handler.body,
        });
        self.check(handlers.collect());
    }

    fn check_with(&mut self, block: &'a StmtWith) {
        let calls = block.items.iter().rev();
        let calls = calls.filter_map(|item| item.context_expr.as_call_expr());
        let calls = calls.filter(|call| {
            let names = self.file.full_names(&call.func);
            names.iter().any(|name| name == "contextlib.suppress")
        });
        let handlers = calls.map(|call| {
            let kinds = &call.arguments.args;
            let texts: Vec<_> = kinds.iter().map(|kind| self.file.text(kind)).collect();
            Handler {
                end: block.end(),
                place: call.range(),
                caught: format!("`{}`", texts.join(", ")),
                kinds: kinds.iter().map(Some).collect(),
                body: &[],
            }
        });
        self.check(handlers.collect());
    }

    fn check(&mut self, handlers: Vec<Handler<'a>>) {
        let Some(function) = &self.function else {
            return;
        };
        let mut open = function.promises.clone();
        for handler in handlers {
            let mut swallowed = Vec::new();
            open.retain(|name| {
                let catch = catches(self.file, &handler.kinds, name, function.docstring);
                if matches!(catch, Catch::Always | Catch::Sometimes) {
                    swallowed.push(format!("`{name}`"));
                }
                // Python runs only the first handler that fits.
                catch != Catch::Always
            });
            if !swallowed.is_empty() && !self.raises_after(function, &handler) {
                let message = format!(
                    "{} is caught and not raised again, but the docstring of `{}` promises {}",
                    handler.caught,
                    function.name,
                    swallowed.join(" and "),
                );
                self.report.report(handler.place, message);
            }
        }
    }

    /// Whether the handler raises or never returns, or the function raises after it when nothing else worked. Flags
    /// and lists of errors are not followed, see decision 87.
    fn raises_after(&self, function: &Function, handler: &Handler) -> bool {
        let last = handler.body.last();
        let last_call = last.and_then(Stmt::as_expr_stmt).map(|stmt| &*stmt.value);
        if raises(handler.body)
            || last.is_some_and(always_raises)
            || last_call.is_some_and(|call| self.file.type_name(call).as_deref() == Some("Never"))
        {
            return true;
        }
        let else_raises = self.else_raises && !last.is_some_and(Stmt::is_break_stmt);
        let mut set = SetNames(HashSet::new());
        set.visit_body(handler.body);
        (function.ends_in_raise || else_raises)
            && !returns_in(handler.body).1
            && !set.0.iter().any(|name| {
                let last = function.returned.get(name);
                last.is_some_and(|at| *at >= handler.end)
            })
    }
}

impl<'a> Visitor<'a> for Finder<'_, 'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(_) | Stmt::ClassDef(_) => {
                let function = stmt.as_function_def_stmt().and_then(Function::of);
                let outer = std::mem::replace(&mut self.function, function);
                let else_raises = std::mem::take(&mut self.else_raises);
                walk_stmt(self, stmt);
                self.function = outer;
                self.else_raises = else_raises;
            }
            Stmt::For(StmtFor { body, orelse, .. })
            | Stmt::While(StmtWhile { body, orelse, .. }) => {
                let else_raises = orelse.last().is_some_and(always_raises);
                let outer = std::mem::replace(&mut self.else_raises, else_raises);
                self.visit_body(body);
                self.else_raises = outer;
                self.visit_body(orelse);
            }
            Stmt::Try(attempt) => {
                self.check_try(attempt);
                self.visit_body(&attempt.body);
                self.visit_body(&attempt.orelse);
                // What goes wrong while cleaning up is not what the caller has to hear of.
                let mut function = self.function.take();
                self.visit_body(&attempt.finalbody);
                for handler in handlers_of(attempt) {
                    if !handler.body.last().is_some_and(always_raises) {
                        self.function = function.take();
                    }
                    self.visit_body(&handler.body);
                    function = function.or(self.function.take());
                }
                self.function = function;
            }
            Stmt::With(block) => {
                self.check_with(block);
                self.visit_body(&block.body);
            }
            _ => walk_stmt(self, stmt),
        }
    }

    // No statement is inside an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

/// The last `return` that reads each name, and whether there is any `return`, apart from functions in the block.
fn returns_in(body: &[Stmt]) -> (HashMap<&str, TextSize>, bool) {
    struct Returns<'a>(HashMap<&'a str, TextSize>, bool);
    impl<'a> Visitor<'a> for Returns<'a> {
        fn visit_stmt(&mut self, stmt: &'a Stmt) {
            if let Stmt::Return(end) = stmt {
                let mut names = Names(Vec::new());
                end.value.iter().for_each(|value| names.visit_expr(value));
                let names = names.0.into_iter();
                self.0.extend(names.map(|name| (name, stmt.start())));
                self.1 = true;
            } else if !stmt.is_function_def_stmt() {
                walk_stmt(self, stmt);
            }
        }

        // No statement is inside an expression.
        fn visit_expr(&mut self, _: &'a Expr) {}
    }
    let mut returns = Returns(HashMap::new(), false);
    returns.visit_body(body);
    (returns.0, returns.1)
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

macro_rules! pattern {
    ($pattern:literal) => {
        LazyLock::new(|| Regex::new(&format!($pattern)).expect("the pattern is valid"))
    };
}

/// An error as docstrings write it: `ValueError`, `shop.Closed`, or either in backticks, with a role of Sphinx.
const NAME: &str = r"(?::[\w:]+:)?[`*\[]*[~!]?((?:\w+\.)*_?[A-Z]\w*)[`*\]]*";
/// Errors joined in a sentence. A comma may start something else: "Return 0 for `ValueError`, and `KeyError` must propagate".
static JOINED: LazyLock<Regex> = pattern!(r"{NAME}(?:\s+(?:or|and)\s+{NAME})*");
static NAMES: LazyLock<Regex> = pattern!("{NAME}");
/// Errors at the start of a line, with nothing, a colon or a condition behind them.
static ENTRY: LazyLock<Regex> = pattern!(
    r"^\s*(?:[-*]\s+)?({NAME}(?:\s*(?:,\s*or\b|,\s*and\b|[,/|]|\bor\b|\band\b)\s*{NAME})*)\s*(?::|$|\b(?:if|when|for|unless)\b)"
);
static FIELD: LazyLock<Regex> = pattern!(r"^\s*(?::(?:raises?|except|exception)\b:?|Raises:)\s*");
static CLAUSE_END: LazyLock<Regex> = pattern!(r"\.\s|;|\n\s*\n");
/// "Comparing arrays raises a `TypeError`" is about something else.
static RAISE: LazyLock<Regex> = pattern!(
    r"(?:^\s*[Rr]aises?|\b(?i:must|will|should)\s+raise)\s+(?:an?\s+)?({NAME}(?:\s+(?:or|and)\s+{NAME})*)"
);
static MUST_PROPAGATE: LazyLock<Regex> = pattern!(r"\bmust\s+(?:propagate|be\s+raised)\b");
/// "Any error except `ValueError` must propagate" promises the opposite.
static EXCEPTION: LazyLock<Regex> =
    pattern!(r"(?i)\b(?:except|excluding|others?|otherwise|else|but|besides|apart|rest|not)\b");
/// "Any other error, such as `KeyError`, must propagate" does promise that one.
static OTHERS: LazyLock<Regex> =
    pattern!(r"(?i)\bother\s+\w+\s*,?\s*\(?(?:such as|for example|like|including),?\s");

/// The errors that a docstring says the function raises: in a section with or without a line below its heading, in
/// fields of Sphinx, and in sentences such as "must raise `ValueError`" and "`KeyError` must propagate".
fn promises_in(docstring: &str) -> Vec<String> {
    let text = docstring.replace("e.g.", "such as");
    let text = OTHERS.replace_all(&text, "");
    let mut found = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        if matches!(line.trim(), "Raises" | "Raises:") {
            found.extend(section(line, &lines[index + 1..]));
        } else if let Some(field) = FIELD.find(line) {
            found.extend(entry(&line[field.end()..]));
        }
    }
    let is_error = |name: &&str| name.ends_with("Error") || name.ends_with("Exception");
    for clause in CLAUSE_END.split(&text) {
        let lists = RAISE.captures_iter(clause).filter_map(|raise| raise.get(1));
        found.extend(lists.flat_map(|list| names_in(list.as_str())));
        let mut parts: Vec<_> = MUST_PROPAGATE.split(clause).collect();
        parts.pop();
        for part in parts.into_iter().filter(|part| !EXCEPTION.is_match(part)) {
            let lists = JOINED.find_iter(part).map(|list| names_in(list.as_str()));
            let last = lists.filter(|names| names.iter().any(is_error)).last();
            found.extend(last.into_iter().flatten().filter(is_error));
        }
    }
    // "Raises Exception" says nothing about which error it is.
    found.retain(|name| !matches!(name.rsplit('.').next(), Some("Exception" | "BaseException")));
    let mut seen = HashSet::new();
    found.retain(|name| seen.insert(*name));
    found.into_iter().map(ToString::to_string).collect()
}

fn entry(line: &str) -> Vec<&str> {
    let names = ENTRY.captures(line).and_then(|entry| entry.get(1));
    names.map_or(Vec::new(), |names| names_in(names.as_str()))
}

fn names_in(text: &str) -> Vec<&str> {
    let names = NAMES.captures_iter(text).filter_map(|name| name.get(1));
    names.map(|name| name.as_str()).collect()
}

/// The errors in the lines below a heading, which are the ones with the indent of the first.
fn section<'t>(heading: &str, lines: &[&'t str]) -> Vec<&'t str> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let is_rule = |line: &&str| line.trim().len() >= 3 && line.trim().trim_matches('-').is_empty();
    let has_rule = lines.first().is_some_and(is_rule);
    let lines = &lines[usize::from(has_rule)..];
    let first = lines.iter().find(|line| !line.trim().is_empty());
    let inner = first.map_or(0, |line| indent(line));
    if !has_rule && inner <= indent(heading) {
        return Vec::new();
    }
    let is_inside = |index: usize, line: &str| {
        line.trim().is_empty()
            || (indent(line) >= inner && !lines.get(index + 1).is_some_and(is_rule))
    };
    let lines = lines.iter().enumerate();
    let lines = lines.take_while(|(index, line)| is_inside(*index, line));
    let lines = lines.filter(|(_, line)| indent(line) == inner);
    lines.flat_map(|(_, line)| entry(line)).collect()
}
