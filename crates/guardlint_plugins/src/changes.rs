//! What a change took away. These rules compare the code with an older version, function by function.
//!
//! Each file sets aside one item with what is known about its functions. The two versions of those are
//! compared when every file has been read, so that what moved to another function or file is found there.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use anyhow::{Context, Result};
use guardlint_core::ast::helpers::map_callable;
use guardlint_core::ast::visitor::{Visitor, walk_expr, walk_stmt};
use guardlint_core::ast::{
    CmpOp, Decorator, Expr, ExprCall, Stmt, StmtClassDef, StmtFunctionDef, StmtTry,
};
use guardlint_core::{
    Decision, Deferred, FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, Span,
    TextRange,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::exceptions::handlers_of;
use crate::testing::{Parts, is_assertion, is_call_to, is_for_tests, is_test, may_check};
use crate::{describe, last_name, off_by_default};

pub(crate) struct Changes;

impl Plugin for Changes {
    fn name(&self) -> &'static str {
        "changes"
    }

    fn rules(&self, _: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        Ok(vec![
            Box::new(RemovedHandling {
                info: off_by_default(describe(
                    "no-removed-handling",
                    "Bans a change that takes the error handling out of a function and leaves what it was for.",
                    "Put the `except` or the `raise` back. If the error can't happen any more, or is handled \
                     somewhere else now, say so in an exception on the line of the `def`. It can go again after \
                     the change is merged.",
                    &[
                        "def load(path):\n    try:\n        return read(path)\n    except OSError:\n        log(path)\n        raise\n# --- after the change ---\ndef load(path):\n    return read(path)",
                        "class Repo:\n    def save(self, row):\n        if row.id is None:\n            raise ValueError(row)\n        self.db.add(row)\n# --- after the change ---\nclass Repo:\n    def save(self, row):\n        self.db.add(row.id, row)",
                        "def load(path):\n    if not path.exists():\n        raise ValueError(path)\n    try:\n        return read(path)\n    except OSError:\n        return retry(path)\n# --- after the change ---\ndef load(path):\n    return read(path) if path.exists() else None",
                        "def outer():\n    def load(path):\n        try:\n            return read(path)\n        except OSError:\n            log(path)\n    return load\n# --- after the change ---\ndef outer():\n    def load(path):\n        return read(path)\n    return load",
                    ],
                    &[
                        // Another one is left.
                        "def f(a, b):\n    try:\n        read(a)\n    except OSError:\n        log(a)\n    try:\n        read(b)\n    except OSError:\n        log(b)\n# --- after the change ---\ndef f(a, b):\n    read(a)\n    try:\n        read(b)\n    except OSError:\n        log(b)",
                        // It moved to a helper, or to the caller.
                        "def f(a):\n    try:\n        return read(a)\n    except OSError:\n        log(a)\n# --- after the change ---\ndef safe(a, read):\n    try:\n        return read(a)\n    except OSError:\n        log(a)\ndef f(a):\n    return safe(a, read)",
                        "def f(a):\n    try:\n        return read(a)\n    except OSError:\n        log(a)\ndef g(a):\n    return f(a)\n# --- after the change ---\ndef f(a):\n    return read(a)\ndef g(a):\n    try:\n        return f(a)\n    except OSError:\n        log(a)",
                        "def f(a):\n    if a.x is None:\n        raise ValueError(a)\n    return g(a.x)\n# --- after the change ---\ndef check(a):\n    if a.x is None:\n        raise ValueError(a)\ndef f(a):\n    check(a)\n    return g(a.x)",
                        "def g(a):\n    return a.x\ndef f(a):\n    if a.x is None:\n        raise ValueError(a)\n    return g(a)\n# --- after the change ---\ndef g(a):\n    if a.x is None:\n        raise ValueError(a)\n    return a.x\ndef f(a):\n    return g(a) or a.x",
                        // It always raises now.
                        "def f(a):\n    if a:\n        log(a)\n    else:\n        raise ValueError(a)\n# --- after the change ---\ndef f(a):\n    raise ValueError(a)",
                        // What it was for is gone too.
                        "def f(a):\n    try:\n        return read(a)\n    except OSError:\n        log(a)\n# --- after the change ---\ndef f(a):\n    return a.text",
                        "def f(a, b):\n    if b:\n        raise ValueError(b)\n    return a\n# --- after the change ---\ndef f(a):\n    return a",
                        "def f():\n    raise NotImplementedError\n# --- after the change ---\ndef f():\n    return 1",
                        "def f(a):\n    try:\n        from fast import g\n    except ImportError:\n        g = None\n    return g(a)\n# --- after the change ---\ndef f(a):\n    from fast import g\n    return g(a)",
                        "def f(a):\n    try:\n        read(a)\n    except OSError:\n        pass\n# --- after the change ---\nfrom contextlib import suppress\ndef f(a):\n    with suppress(OSError):\n        read(a)",
                        "def f(a):\n    try:\n        read(a)\n    except OSError:\n        pass\n# --- after the change ---\ndef g(a):\n    read(a)",
                    ],
                )),
            }),
            Box::new(WeakerTest {
                info: off_by_default(describe(
                    "no-weaker-test",
                    "Bans a change that takes assertions out of a test, skips it or removes it, while the code stays.",
                    "Put back what the test checked, and fix the code if it fails. If the behaviour was changed on \
                     purpose, assert the new behaviour. If something else checks it now, say what in an exception: on \
                     the line of the `def`, or at the top of the file for a test that is gone. It can go again after \
                     the change is merged.",
                    &[
                        "def test_f():\n    x = f()\n    assert x.a == 1\n    assert x.b == 2\n# --- after the change ---\ndef test_f():\n    x = f()\n    assert x.a == 1",
                        "def test_f():\n    x = f()\n    assert x == [1, 2]\n# --- after the change ---\ndef test_f():\n    f()",
                        "class TestF(TestCase):\n    def test_f(self):\n        x = f()\n        self.assertEqual(x, 1)\n# --- after the change ---\nclass TestF(TestCase):\n    def test_f(self):\n        x = f()\n        print(x)",
                        "import pytest\ndef test_f():\n    with pytest.raises(ValueError):\n        f(1)\n# --- after the change ---\nimport pytest\ndef test_f():\n    f(1)",
                        "def add(a, b):\n    return a + b\ndef test_add():\n    assert add(1, 2) == 3\n# --- after the change ---\ndef add(a, b):\n    return a + b",
                        "def add(a, b):\n    return a + b\nclass TestAdd:\n    def test_add(self):\n        assert add(1, 2) == 3\n    def test_two(self):\n        pass\n# --- after the change ---\ndef add(a, b):\n    return a + b\nclass TestAdd:\n    def test_two(self):\n        pass",
                        "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip(reason='flaky')\ndef test_f():\n    assert f() == 1",
                        "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.xfail\ndef test_f():\n    assert f() == 1",
                        "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef test_f():\n    pytest.skip('flaky')\n    assert f() == 1",
                        "class TestF:\n    def test_f(self):\n        assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\nclass TestF:\n    def test_f(self):\n        assert f() == 1",
                        "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\npytestmark = pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    ],
                    &[
                        "def test_f():\n    assert f() == 1\n# --- after the change ---\ndef test_f():\n    assert f() == 2",
                        "def test_f():\n    x = f()\n    assert x == 1\n# --- after the change ---\ndef test_f():\n    x = f()\n    assert (\n        x == 1\n    )",
                        // They moved to another test, a helper, or a loop.
                        "def test_f():\n    x = f()\n    assert x.a == 1\n    assert x.b == 2\n# --- after the change ---\ndef test_f():\n    x = f()\n    assert x.a == 1\ndef test_b():\n    x = f()\n    assert x.b == 2",
                        "def test_f():\n    x = f()\n    assert x.a == 1\n    assert x.b == 2\n# --- after the change ---\ndef same(x):\n    assert x.a == 1\n    assert x.b == 2\ndef test_f():\n    same(f())",
                        "def test_f():\n    assert f(1) == 1\n    assert f(2) == 2\n# --- after the change ---\ndef test_f():\n    for x in (1, 2):\n        assert f(x) == x",
                        "import pytest\ndef test_f():\n    assert f(1) == 1\n    assert f(2) == 2\n# --- after the change ---\nimport pytest\n@pytest.mark.parametrize('x', [1, 2])\ndef test_f(x):\n    assert f(x) == x",
                        // The code is gone, or the test has another name.
                        "def add(a, b):\n    return a + b\ndef test_add():\n    assert add(1, 2) == 3\n# --- after the change ---\ndef test_other():\n    pass",
                        "def add(a, b):\n    return a + b\ndef test_add():\n    assert add(1, 2) == 3\n# --- after the change ---\ndef add(a, b):\n    return a + b\ndef test_sum():\n    assert add(1, 2) == 3",
                        "import sys, pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport sys, pytest\n@pytest.mark.skipif(sys.platform == 'win32', reason='no fork')\ndef test_f():\n    assert f() == 1",
                        "import pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    f()",
                        // What it was about is gone, or it ran only sometimes.
                        "def add(a, b, old=None):\n    return a + b\ndef test_old():\n    assert add(1, 2, old=1) == 3\n# --- after the change ---\ndef add(a, b):\n    return a + b",
                        "import pytest\ndef add(a, b):\n    return a + b\ndef test_add():\n    if FAST:\n        pytest.skip('fast')\n    assert add(1, 2) == 3\n# --- after the change ---\ndef add(a, b):\n    return a + b",
                        // Only a type checker needed it.
                        "def test_f():\n    x = f()\n    assert x is not None\n    assert x.a == 1\n# --- after the change ---\ndef test_f():\n    x = f()\n    assert x.a == 1",
                    ],
                )),
            }),
        ])
    }
}

/// The names of the last part of what is read or called.
type Names = BTreeSet<String>;

/// A function, by its name with the classes and functions around it, as in `Repo.load`.
struct Function<'a> {
    name: String,
    node: &'a StmtFunctionDef,
    /// The decorators of the classes around it.
    outer: Vec<&'a Decorator>,
}

/// Every function in a file, also inside others, and every class.
#[derive(Default)]
struct Definitions<'a> {
    around: Vec<&'a str>,
    outer: Vec<&'a Decorator>,
    functions: Vec<Function<'a>>,
    classes: Vec<(String, &'a StmtClassDef)>,
}

impl<'a> Visitor<'a> for Definitions<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(node) => {
                self.around.push(&node.name);
                self.functions.push(Function {
                    name: self.around.join("."),
                    node,
                    outer: self.outer.clone(),
                });
                self.visit_body(&node.body);
                self.around.pop();
            }
            Stmt::ClassDef(node) => {
                self.around.push(&node.name);
                self.classes.push((self.around.join("."), node));
                let count = self.outer.len();
                self.outer.extend(&node.decorator_list);
                self.visit_body(&node.body);
                self.outer.truncate(count);
                self.around.pop();
            }
            _ => walk_stmt(self, stmt),
        }
    }

    // No statement is in one.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

fn definitions<'a>(file: &FileContext<'a>) -> Definitions<'a> {
    let mut found = Definitions::default();
    found.visit_body(&file.module().body);
    found
}

fn last_part(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

fn names_of(exprs: &[&Expr]) -> Names {
    let names = exprs.iter().filter_map(|expr| last_name(expr));
    names.map(ToString::to_string).collect()
}

fn calls_of(parts: &Parts) -> Names {
    let names = parts.calls().filter_map(|call| last_name(&call.func));
    names.map(ToString::to_string).collect()
}

/// Both versions of each file that is there now, by path.
struct Versions<T> {
    before: BTreeMap<String, T>,
    /// In the order of the items.
    now: Vec<(String, T)>,
}

impl<T: DeserializeOwned> Versions<T> {
    fn read(before: &[Deferred], now: &[Deferred]) -> Result<Self> {
        let read = |item: &Deferred| -> Result<(String, T)> {
            let facts =
                T::deserialize(&item.payload).context("could not read what was set aside")?;
            Ok((item.path.clone(), facts))
        };
        Ok(Self {
            before: before.iter().map(read).collect::<Result<_>>()?,
            now: now.iter().map(read).collect::<Result<_>>()?,
        })
    }
}

fn decision(item: usize, span: Option<Span>, message: String) -> Decision {
    Decision {
        item,
        span,
        message,
        certain: true,
        not_checked: false,
    }
}

struct RemovedHandling {
    info: RuleInfo,
}

/// How a function deals with errors.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Handling {
    /// What each `try` calls.
    tried: Vec<Names>,
    /// For each `raise`, the names in the `if` that it depends on.
    raised: Vec<Names>,
    /// Whether it has any other `raise`, outside of a handler.
    raises_anyway: bool,
    /// Every name in the function.
    names: Names,
    span: Option<Span>,
}

impl Handling {
    fn of(function: &StmtFunctionDef) -> Self {
        let mut raises = Raises::default();
        raises.visit_body(&function.body);
        let parts = Parts::of(&function.body);
        let tries = parts.stmts.iter().filter_map(|stmt| stmt.as_try_stmt());
        Self {
            tried: tries
                .filter(|attempt| handles_errors(attempt))
                .map(|attempt| calls_of(&Parts::of(&attempt.body)))
                .collect(),
            raised: raises.found,
            raises_anyway: raises.has_other,
            names: names_of(&parts.exprs),
            span: None,
        }
    }

    fn count(&self) -> usize {
        self.tried.len() + self.raised.len()
    }
}

/// `except ImportError` is about which packages and versions there are.
fn handles_errors(attempt: &StmtTry) -> bool {
    let is_import =
        |kind: &Expr| matches!(last_name(kind), Some("ImportError" | "ModuleNotFoundError"));
    let mut handlers = handlers_of(attempt);
    handlers.any(|handler| match handler.type_.as_deref() {
        Some(Expr::Tuple(kinds)) => !kinds.iter().all(is_import),
        Some(kind) => !is_import(kind),
        None => true,
    })
}

/// The `raise` statements that refuse something. One in a handler belongs to that.
#[derive(Default)]
struct Raises {
    conditions: Vec<Names>,
    found: Vec<Names>,
    has_other: bool,
}

impl<'a> Visitor<'a> for Raises {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(_) | Stmt::ClassDef(_) => {}
            Stmt::Raise(raise) => {
                let is_missing = raise.exc.as_deref().is_some_and(|raised| {
                    last_name(map_callable(raised)) == Some("NotImplementedError")
                });
                match self.conditions.last() {
                    _ if is_missing => {}
                    Some(names) => self.found.push(names.clone()),
                    None => self.has_other = true,
                }
            }
            Stmt::If(branches) => {
                let mut tested = Vec::new();
                let mut bodies = vec![(Some(&*branches.test), &branches.body)];
                for other in &branches.elif_else_clauses {
                    bodies.push((other.test.as_ref(), &other.body));
                }
                for (test, body) in bodies {
                    tested.extend(test);
                    let mut inner = Mentioned::default();
                    for test in &tested {
                        inner.visit_expr(test);
                    }
                    self.conditions.push(names_of(&inner.0));
                    self.visit_body(body);
                    self.conditions.pop();
                }
            }
            Stmt::Try(attempt) => {
                self.visit_body(&attempt.body);
                self.visit_body(&attempt.orelse);
                self.visit_body(&attempt.finalbody);
            }
            _ => walk_stmt(self, stmt),
        }
    }
}

#[derive(Default)]
struct Mentioned<'a>(Vec<&'a Expr>);

impl<'a> Visitor<'a> for Mentioned<'a> {
    fn visit_expr(&mut self, expr: &'a Expr) {
        self.0.push(expr);
        walk_expr(self, expr);
    }
}

impl Rule for RemovedHandling {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn compares(&self) -> bool {
        true
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        // A test that expects no error any more is the other rule's business.
        if is_for_tests(file.path()) {
            return;
        }
        let mut found: BTreeMap<String, Handling> = BTreeMap::new();
        for function in definitions(file).functions {
            // A property has several, and so has a function with a version for each system.
            let all = found.entry(function.name).or_default();
            let one = Handling::of(function.node);
            all.tried.extend(one.tried);
            all.raised.extend(one.raised);
            all.raises_anyway |= one.raises_anyway;
            all.names.extend(one.names);
            all.span = Some(file.span(function.node.name.range()));
        }
        if !found.is_empty() {
            report.defer(file.module(), serde_json::json!(found));
        }
    }

    fn compare(&self, before: &[Deferred], now: &[Deferred]) -> Result<Vec<Decision>> {
        let all: Versions<BTreeMap<String, Handling>> = Versions::read(before, now)?;
        // By the last part of the name, since nothing says which one a call is about.
        let mut handling = HashSet::from(["suppress"]);
        // What is called in a `try` that was not there before.
        let mut now_tried = HashSet::new();
        // A function that was called before can have taken it over too.
        let mut handles_more = HashSet::new();
        for (path, functions) in &all.now {
            let older = all.before.get(path);
            for (name, function) in functions {
                if function.count() > 0 {
                    handling.insert(last_part(name));
                }
                let older = older.and_then(|older| older.get(name));
                if function.count() > older.map_or(0, Handling::count) {
                    handles_more.insert(last_part(name));
                }
                let was_tried =
                    |call| older.is_some_and(|it| it.tried.iter().any(|t| t.contains(call)));
                let calls = function.tried.iter().flatten();
                now_tried.extend(calls.filter(|call| !was_tried(*call)).map(String::as_str));
            }
        }
        let mut found = Vec::new();
        for (item, (path, functions)) in all.now.iter().enumerate() {
            let Some(older) = all.before.get(path) else {
                continue;
            };
            for (name, now) in functions {
                let Some(before) = older.get(name) else {
                    continue;
                };
                let lost_except = now.tried.is_empty() && !before.tried.is_empty();
                let lost_raise =
                    now.raised.is_empty() && !now.raises_anyway && !before.raised.is_empty();
                if !lost_except && !lost_raise {
                    continue;
                }
                let mut new = now.names.difference(&before.names);
                let short = last_part(name);
                let asks = |other: &&str| *other != short && now.names.contains(*other);
                let has_moved = new.any(|name| handling.contains(name.as_str()))
                    || now_tried.contains(short)
                    || handles_more.iter().any(asks);
                if has_moved {
                    continue;
                }
                let kept = |all: &[Names]| {
                    all.iter()
                        .find_map(|names| names.intersection(&now.names).next().cloned())
                };
                if lost_except && let Some(call) = kept(&before.tried) {
                    let message = format!(
                        "`{short}` handled the errors of `{call}`, and this change removed every `except` in it"
                    );
                    found.push(decision(item, now.span, message));
                }
                if lost_raise && let Some(tested) = kept(&before.raised) {
                    let message = format!(
                        "`{short}` raised an error that depended on `{tested}`, and this change removed every \
                         such `raise` in it"
                    );
                    found.push(decision(item, now.span, message));
                }
            }
        }
        Ok(found)
    }
}

struct WeakerTest {
    info: RuleInfo,
}

/// What a file says about its tests, and what others can test.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Tested {
    /// By name, with the class.
    tests: BTreeMap<String, Test>,
    classes: BTreeMap<String, Span>,
    /// The functions and classes that are not for tests.
    code: Names,
    /// What their parameters are called.
    parameters: Names,
    /// The functions that assert something, apart from the tests.
    helpers: Names,
}

#[derive(Debug, Serialize, Deserialize)]
struct Test {
    span: Span,
    /// The code of each, without spaces.
    assertions: Vec<String>,
    calls: Names,
    /// Every name in it, also those of arguments.
    names: Names,
    is_skipped: bool,
    /// Whether it is skipped only sometimes, such as without a package.
    may_skip: bool,
    /// The code of what makes it run several times.
    repeats: Vec<String>,
}

impl Test {
    fn of(file: &FileContext, function: &Function, skips_all: bool) -> Self {
        let node = function.node;
        let parts = Parts::of(&node.body);
        let code = |ranged: TextRange| {
            let text = file.text(ranged);
            text.split_whitespace().collect::<String>()
        };
        let asserted = parts.stmts.iter().filter_map(|stmt| match stmt {
            Stmt::Assert(stmt) if !tells_type(&stmt.test) => Some(code(stmt.test.range())),
            _ => None,
        });
        let is_check = |call: &&ExprCall| {
            is_assertion(call) || is_call_to(call, "raises") || is_call_to(call, "warns")
        };
        let checks = parts
            .calls()
            .filter(is_check)
            .map(|call| code(call.range()));
        let decorators = || {
            let all = node
                .decorator_list
                .iter()
                .chain(function.outer.iter().copied());
            all.map(|decorator| &decorator.expression)
        };
        let is_skipped = skips_all
            || decorators().any(is_skip)
            || node.body.iter().any(|stmt| match stmt {
                Stmt::Expr(stmt) => stmt.value.is_call_expr() && is_skip(&stmt.value),
                Stmt::Raise(raise) => raise.exc.as_deref().is_some_and(is_skip),
                _ => false,
            });
        let may_skip = |expr: &Expr| {
            matches!(
                last_name(map_callable(expr)),
                Some(
                    "skip"
                        | "skipif"
                        | "skipIf"
                        | "skipUnless"
                        | "skipTest"
                        | "SkipTest"
                        | "xfail"
                        | "importorskip"
                )
            )
        };
        let loops = parts.stmts.iter().filter_map(|stmt| match stmt {
            Stmt::For(each) => Some(code(each.iter.range())),
            _ => None,
        });
        let repeats = decorators()
            .filter(|decorator| last_name(map_callable(decorator)) == Some("parametrize"))
            .map(|decorator| code(decorator.range()));
        let mut mentioned = Mentioned::default();
        for decorator in decorators() {
            mentioned.visit_expr(decorator);
        }
        mentioned.0.extend(&parts.exprs);
        let mut names = names_of(&mentioned.0);
        let arguments = parts.calls().flat_map(|call| &call.arguments.keywords);
        names.extend(arguments.filter_map(|given| Some(given.arg.as_ref()?.to_string())));
        Self {
            span: file.span(node.name.range()),
            assertions: asserted.chain(checks).collect(),
            calls: calls_of(&parts),
            names,
            is_skipped,
            may_skip: decorators().any(may_skip) || parts.exprs.iter().any(|expr| may_skip(expr)),
            repeats: loops.chain(repeats).collect(),
        }
    }

    /// Whether it checks something that it did not check before.
    fn has_more_than(&self, before: &Self) -> bool {
        let is_new = |code: &String| !before.assertions.contains(code);
        self.assertions.iter().any(is_new) || self.repeats != before.repeats
    }
}

/// `assert x`, `assert x is not None` and `assert isinstance(x, str)` are often there only to tell a type
/// checker what `x` is, and go when it can tell by itself.
fn tells_type(asserted: &Expr) -> bool {
    match asserted {
        Expr::Name(_) | Expr::Attribute(_) => true,
        Expr::Compare(compare) => {
            matches!(&*compare.ops, [CmpOp::IsNot])
                && compare
                    .operands
                    .last()
                    .is_some_and(Expr::is_none_literal_expr)
        }
        Expr::Call(call) => is_call_to(call, "isinstance"),
        _ => false,
    }
}

/// `pytest.mark.skip`, `pytest.skip("why")`, `self.skipTest("why")`, `SkipTest` and `expectedFailure`. One
/// that depends on something, such as the system, is not meant.
fn is_skip(expr: &Expr) -> bool {
    match last_name(map_callable(expr)) {
        Some("skip" | "skipTest" | "SkipTest" | "expectedFailure") => true,
        Some("xfail") => expr.as_call_expr().is_none_or(|call| {
            call.arguments.args.is_empty() && call.arguments.find_keyword("condition").is_none()
        }),
        _ => false,
    }
}

/// `pytestmark = pytest.mark.skip`.
fn skips_all(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| {
        let Stmt::Assign(assign) = stmt else {
            return false;
        };
        let marks = match &*assign.value {
            Expr::List(marks) => &*marks.elts,
            mark => std::slice::from_ref(mark),
        };
        assign
            .targets
            .iter()
            .any(|target| last_name(target) == Some("pytestmark"))
            && marks.iter().any(is_skip)
    })
}

impl Rule for WeakerTest {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn compares(&self) -> bool {
        true
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let all = definitions(file);
        let is_for_tests = is_for_tests(file.path());
        let mut found = Tested::default();
        let mut skipped: HashSet<&str> = HashSet::new();
        for (name, class) in &all.classes {
            found
                .classes
                .insert(name.clone(), file.span(class.name.range()));
            if skips_all(&class.body) {
                skipped.insert(name);
            }
            if !is_for_tests && !name.starts_with("Test") {
                found.code.insert(last_part(name).to_string());
            }
        }
        let skips_file = skips_all(&file.module().body);
        for function in &all.functions {
            let last = function.node.name.as_str();
            let outer = function.name.strip_suffix(last).unwrap_or_default();
            let class = outer.trim_end_matches('.');
            let is_reachable = class.is_empty() || found.classes.contains_key(class);
            if is_test(last) && is_reachable {
                let test = Test::of(file, function, skips_file || skipped.contains(class));
                found.tests.insert(function.name.clone(), test);
                continue;
            }
            let parts = Parts::of(&function.node.body);
            let asserts = parts.stmts.iter().any(|stmt| stmt.is_assert_stmt())
                || parts.calls().any(is_assertion);
            if asserts {
                found.helpers.insert(last.to_string());
            }
            if !is_for_tests {
                found.code.insert(last.to_string());
                let parameters = function.node.parameters.iter();
                found
                    .parameters
                    .extend(parameters.map(|parameter| parameter.name().to_string()));
            }
        }
        report.defer(file.module(), serde_json::json!(found));
    }

    fn compare(&self, before: &[Deferred], now: &[Deferred]) -> Result<Vec<Decision>> {
        let all: Versions<Tested> = Versions::read(before, now)?;
        let (mut code, mut had) = (HashSet::new(), HashSet::new());
        for file in all.before.values() {
            code.extend(file.code.iter().map(String::as_str));
            had.extend(file.code.iter().chain(&file.parameters).map(String::as_str));
        }
        let (mut has, mut helpers) = (HashSet::new(), HashSet::new());
        // The tests that are new, or check something new.
        let (mut better, mut better_in, mut better_calls) =
            (HashSet::new(), HashSet::new(), HashSet::new());
        for (path, file) in &all.now {
            has.extend(file.code.iter().chain(&file.parameters).map(String::as_str));
            helpers.extend(file.helpers.iter().map(String::as_str));
            let older = all.before.get(path);
            for (name, test) in &file.tests {
                let older = older.and_then(|older| older.tests.get(name));
                if older.is_none_or(|older| test.has_more_than(older)) {
                    better.insert(last_part(name));
                    better_in.insert(path);
                    better_calls.extend(&test.calls);
                }
            }
        }
        let mut found = Vec::new();
        for (item, (path, file)) in all.now.iter().enumerate() {
            let Some(older) = all.before.get(path) else {
                continue;
            };
            for (name, before) in &older.tests {
                let short = last_part(name);
                let now = file.tests.get(name);
                if let Some(now) = now
                    && now.is_skipped
                {
                    if !before.is_skipped {
                        let message =
                            format!("this change makes `{short}` skipped, or expects it to fail");
                        found.push(decision(item, Some(now.span), message));
                    }
                    continue;
                }
                let covers: Vec<&String> = before
                    .calls
                    .iter()
                    .filter(|name| code.contains(name.as_str()))
                    .collect();
                // Something that is gone needs no test, and something new may be the better test.
                let is_gone =
                    |name: &String| had.contains(name.as_str()) && !has.contains(name.as_str());
                let is_replaced = better_in.contains(path)
                    || better.contains(short)
                    || covers.iter().any(|name| better_calls.contains(*name));
                if is_replaced || before.names.iter().any(is_gone) {
                    continue;
                }
                let Some(now) = now else {
                    if let Some(code) = covers.first()
                        && !before.may_skip
                    {
                        let class = name.strip_suffix(short).unwrap_or_default();
                        let class = file.classes.get(class.trim_end_matches('.'));
                        let message = format!(
                            "this change removed `{short}`, and `{code}`, which it called, is still there"
                        );
                        found.push(decision(item, Some(class.copied().unwrap_or(TOP)), message));
                    }
                    continue;
                };
                let mut new = now.calls.difference(&before.calls);
                let asks_helper =
                    new.any(|name| helpers.contains(name.as_str()) || may_check(name));
                let (had, has) = (before.assertions.len(), now.assertions.len());
                if has < had && !asks_helper {
                    let plural = if had == 1 { "" } else { "s" };
                    let message = format!(
                        "`{short}` had {had} assertion{plural}, and has {has} after this change"
                    );
                    found.push(decision(item, Some(now.span), message));
                }
            }
        }
        Ok(found)
    }
}

/// What is true of a whole file is reported here.
const TOP: Span = Span {
    line: 1,
    column: 1,
    end_line: 1,
    end_column: 1,
};
