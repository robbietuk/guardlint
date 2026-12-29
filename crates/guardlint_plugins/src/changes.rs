//! What a change took away. These rules compare the code with an older version, function by function.
//!
//! Each file sets aside one item with what is known about its functions. The two versions of those are
//! compared when every file has been read.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result};
use guardlint_core::ast::helpers::map_callable;
use guardlint_core::ast::visitor::{Visitor, walk_expr, walk_stmt};
use guardlint_core::ast::{Decorator, Expr, ExprCall, Stmt, StmtFunctionDef};
use guardlint_core::{
    Decision, Deferred, FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, Span,
};
use serde::{Deserialize, Serialize};

use crate::testing::{Parts, is_decorated, is_for_tests, is_test, may_check};
use crate::{describe, last_name, off_by_default};

pub(crate) struct Changes;

impl Plugin for Changes {
    fn name(&self) -> &'static str {
        "changes"
    }

    fn rules(&self, _: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        Ok(vec![Box::new(WeakerTest {
            info: off_by_default(describe(
                "no-weaker-test",
                "Bans a change that takes the last assertion out of a test, or skips it.",
                "Put back what the test checked, and fix the code if it fails. If the behaviour was changed on \
                 purpose, assert the new behaviour. If the test can't run or check anything for now, say why in \
                 an exception on the line of its `def`.",
                &[
                    "def test_f():\n    x = f()\n    assert x == 1\n# --- after the change ---\ndef test_f():\n    f()",
                    "class TestF(TestCase):\n    def test_f(self):\n        x = f()\n        self.assertEqual(x, 1)\n# --- after the change ---\nclass TestF(TestCase):\n    def test_f(self):\n        x = f()\n        print(x)",
                    "import pytest\ndef test_f():\n    with pytest.raises(ValueError):\n        f(1)\n# --- after the change ---\nimport pytest\ndef test_f():\n    f(1)",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip(reason='flaky')\ndef test_f():\n    assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.xfail\ndef test_f():\n    assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef test_f():\n    pytest.skip('flaky')\n    assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef test_f():\n    pytest.xfail('flaky')\n    assert f() == 1",
                    "class TestF:\n    def test_f(self):\n        assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\nclass TestF:\n    def test_f(self):\n        assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\npytestmark = pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\npytestmark = (pytest.mark.slow, pytest.mark.skip)\ndef test_f():\n    assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\npytest.skip('flaky', allow_module_level=True)\ndef test_f():\n    assert f() == 1",
                    "class TestF(TestCase):\n    def test_f(self):\n        self.assertEqual(f(), 1)\n# --- after the change ---\nclass TestF(TestCase):\n    def test_f(self):\n        x = f()\n        self.skipTest('flaky')\n        self.assertEqual(x, 1)",
                    "import sys\nif sys.platform != 'win32':\n    def test_f():\n        assert f() == 1\n# --- after the change ---\nimport sys\nif sys.platform != 'win32':\n    def test_f():\n        f()",
                ],
                &[
                    "def test_f():\n    assert f() == 1\n# --- after the change ---\ndef test_f():\n    assert f() == 2",
                    // Some are left. Fewer can say as much.
                    "def test_f():\n    x = f()\n    assert x.a == 1\n    assert x.b == 2\n# --- after the change ---\ndef test_f():\n    assert f() == X(a=1, b=2)",
                    // A helper checks it.
                    "def test_f():\n    x = f()\n    assert x.a == 1\n# --- after the change ---\ndef same(x):\n    assert x.a == 1\ndef test_f():\n    same(f())",
                    "def test_f():\n    x = f()\n    assert x.a == 1\n# --- after the change ---\ndef test_f():\n    check_response(f())",
                    "import warnings\ndef test_f():\n    with warnings.catch_warnings(record=True) as seen:\n        f()\n    assert not seen\n# --- after the change ---\nimport warnings\ndef test_f():\n    with warnings.catch_warnings():\n        warnings.simplefilter('error')\n        f()",
                    // So does one that calls another, a fixture, or a function in the test.
                    "def test_f():\n    assert f().a == 1\n# --- after the change ---\ndef same(x):\n    assert x.a == 1\ndef both(x):\n    same(x)\ndef test_f():\n    both(f())",
                    "def test_f():\n    assert f().a == 1\n# --- after the change ---\nimport pytest\n@pytest.fixture\ndef quiet(capsys):\n    yield\n    assert not capsys.readouterr().err\ndef test_f(quiet):\n    f()",
                    "def test_f():\n    assert f().request.x == 1\n# --- after the change ---\ndef test_f():\n    def handler(request):\n        assert request.x == 1\n    run(handler)",
                    "def test_f():\n    assert f().a == 1\n# --- after the change ---\ndef test_f():\n    x = f()\n    if x.a != 1:\n        raise AssertionError(x)",
                    // It never had one, or was skipped before.
                    "def test_f():\n    f(1)\n# --- after the change ---\ndef test_f():\n    f(2)",
                    "import pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    f()",
                    // It is skipped only sometimes.
                    "import sys, pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport sys, pytest\n@pytest.mark.skipif(sys.platform == 'win32', reason='no fork')\ndef test_f():\n    assert f() == 1",
                    "import sys, pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport sys, pytest\n@pytest.mark.xfail(sys.platform == 'win32', reason='no fork')\ndef test_f():\n    assert f() == 1",
                    // It skips itself only after it checked something, or could have ended.
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef test_f():\n    assert f() == 1\n    pytest.skip('the rest needs a server')",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef test_f():\n    if net():\n        assert f() == 1\n        return\n    pytest.skip('offline')",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef same(x):\n    assert x == 1\ndef test_f():\n    same(f())\n    pytest.skip('the rest needs a server')",
                    // Something else is called `skip`.
                    "def test_f():\n    r = reader()\n    assert r.read() == 1\n# --- after the change ---\ndef test_f():\n    r = reader()\n    r.skip(2)\n    assert r.read() == 1",
                    // The test is gone, or is new.
                    "def test_f():\n    assert f() == 1\n# --- after the change ---\ndef test_g():\n    f()",
                ],
            )),
        })])
    }
}

struct WeakerTest {
    info: RuleInfo,
}

/// What a file says about its tests.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Tested {
    /// By name, with the class. One that is there twice, as in an `if` and its `else`, is left out.
    tests: BTreeMap<String, Test>,
    /// The other functions, by name without the class, in a file with tests or for them.
    helpers: BTreeMap<String, Seen>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Test {
    span: Span,
    seen: Seen,
    skip: Skip,
}

/// Whether a test is always skipped, or expected to fail.
#[derive(Debug, Serialize, Deserialize)]
enum Skip {
    No,
    Yes,
    /// It calls these first, and one of them may check something.
    After(BTreeSet<String>),
}

/// What is in a function, with the functions in it.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Seen {
    asserts: bool,
    /// The last part of the name of everything that it calls, and its arguments, which may be fixtures.
    uses: BTreeSet<String>,
}

impl Seen {
    fn of(function: &StmtFunctionDef) -> Self {
        let mut seen = Self::default();
        seen.visit_body(&function.body);
        let arguments = function.parameters.iter();
        seen.uses
            .extend(arguments.map(|argument| argument.name().to_string()));
        seen
    }
}

impl<'a> Visitor<'a> for Seen {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        self.asserts |= match stmt {
            Stmt::Assert(_) => true,
            Stmt::Raise(raise) => {
                let error = raise.exc.as_deref().map(map_callable);
                error.and_then(last_name) == Some("AssertionError")
            }
            _ => false,
        };
        walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        if let Expr::Call(call) = expr {
            self.asserts |= is_check(call);
            self.uses
                .extend(last_name(&call.func).map(ToString::to_string));
        }
        walk_expr(self, expr);
    }
}

/// What holds for everything in a class or a file.
#[derive(Clone, Default)]
struct Around<'a> {
    /// The names of the classes, each with a dot.
    name: String,
    decorators: Vec<&'a Decorator>,
    is_skipped: bool,
}

/// Collects the functions of a file, also those in an `if` or a `try`.
struct Collector<'a, 'f> {
    file: &'f FileContext<'a>,
    around: Around<'a>,
    found: Tested,
    twice: BTreeSet<String>,
}

impl<'a> Collector<'a, '_> {
    fn add_test(&mut self, function: &'a StmtFunctionDef) {
        let mut decorators = function.decorator_list.iter();
        let mut around = self.around.decorators.iter().copied();
        let is_marked = decorators.any(|decorator| is_skip(&decorator.expression))
            || around.any(|decorator| is_skip(&decorator.expression));
        let test = Test {
            span: self.file.span(function.name.range()),
            seen: Seen::of(function),
            skip: if is_marked || self.around.is_skipped {
                Skip::Yes
            } else {
                skips_itself(self.file, &function.body)
            },
        };
        let name = format!("{}{}", self.around.name, function.name);
        if self.found.tests.insert(name.clone(), test).is_some() {
            self.twice.insert(name);
        }
    }

    fn is_skipped(&self, body: &[Stmt]) -> bool {
        self.around.is_skipped
            || skips_all(body)
            || !matches!(skips_itself(self.file, body), Skip::No)
    }
}

impl<'a> Visitor<'a> for Collector<'a, '_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(function)
                if is_test(&function.name) && !is_decorated(function, "fixture") =>
            {
                self.add_test(function);
            }
            Stmt::FunctionDef(function) => {
                let seen = Seen::of(function);
                let name = function.name.to_string();
                let known = self.found.helpers.entry(name).or_default();
                known.asserts |= seen.asserts;
                known.uses.extend(seen.uses);
            }
            Stmt::ClassDef(class) => {
                let outer = self.around.clone();
                self.around.name += &format!("{}.", class.name);
                self.around.decorators.extend(&class.decorator_list);
                self.around.is_skipped = self.is_skipped(&class.body);
                self.visit_body(&class.body);
                self.around = outer;
            }
            _ => walk_stmt(self, stmt),
        }
    }

    fn visit_expr(&mut self, _: &'a Expr) {}
}

/// Whether a call can fail on purpose: an assertion, `pytest.raises`, or making a warning an error.
fn is_check(call: &ExprCall) -> bool {
    match last_name(&call.func) {
        Some("raises" | "warns" | "deprecated_call" | "fail") => true,
        Some("simplefilter" | "filterwarnings") => call
            .arguments
            .find_argument_value("action", 0)
            .and_then(Expr::as_string_literal_expr)
            .is_some_and(|action| action.value.to_str() == "error"),
        Some(name) => name.starts_with("assert"),
        None => false,
    }
}

/// A decorator or mark such as `pytest.mark.skip`, `unittest.skip("why")` and `expectedFailure`. One that
/// depends on something, such as the system, is not meant.
fn is_skip(expr: &Expr) -> bool {
    match last_name(map_callable(expr)) {
        Some("skip" | "expectedFailure") => true,
        Some("xfail") => expr.as_call_expr().is_none_or(|call| {
            let has_condition = !call.arguments.args.is_empty()
                || call.arguments.find_keyword("condition").is_some();
            !has_condition
        }),
        _ => false,
    }
}

/// Whether a block always skips the test, with `pytest.skip("why")`, `pytest.xfail("why")`,
/// `self.skipTest("why")` or `raise SkipTest`. It doesn't when it may have asserted something or ended
/// before that.
fn skips_itself(file: &FileContext, body: &[Stmt]) -> Skip {
    let skips = |stmt: &Stmt| match stmt {
        Stmt::Expr(stmt) => {
            stmt.value
                .as_call_expr()
                .is_some_and(|call| match last_name(&call.func) {
                    Some("skipTest") => true,
                    // Much else is called `skip`, such as a method of a reader.
                    Some("skip" | "xfail") => file.full_names(&call.func).iter().any(|name| {
                        let package = name.split('.').next();
                        matches!(package, Some("pytest" | "_pytest"))
                    }),
                    _ => false,
                })
        }
        Stmt::Raise(raise) => {
            let error = raise.exc.as_deref().map(map_callable);
            error.and_then(last_name) == Some("SkipTest")
        }
        _ => false,
    };
    let Some(at) = body.iter().position(skips) else {
        return Skip::No;
    };
    let before = &body[..at];
    // A `return` in a function in it is something else.
    let ends = |stmt: &&Stmt| matches!(stmt, Stmt::Return(_) | Stmt::Raise(_));
    let mut seen = Seen::default();
    seen.visit_body(before);
    if seen.asserts || Parts::of(before).stmts.iter().any(ends) {
        return Skip::No;
    }
    Skip::After(seen.uses)
}

/// `pytestmark = pytest.mark.skip`.
fn skips_all(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| {
        let (targets, value) = match stmt {
            Stmt::Assign(assign) => (&*assign.targets, Some(&*assign.value)),
            Stmt::AnnAssign(assign) => (
                std::slice::from_ref(&*assign.target),
                assign.value.as_deref(),
            ),
            _ => return false,
        };
        let marks = match value {
            Some(Expr::List(marks)) => &*marks.elts,
            Some(Expr::Tuple(marks)) => &*marks.elts,
            Some(mark) => std::slice::from_ref(mark),
            None => return false,
        };
        let mut targets = targets.iter();
        targets.any(|target| last_name(target) == Some("pytestmark")) && marks.iter().any(is_skip)
    })
}

/// What each file set aside, with its path.
fn read(items: &[Deferred]) -> Result<Vec<(&str, Tested)>> {
    let read = |item: &'_ Deferred| Tested::deserialize(&item.payload);
    items
        .iter()
        .map(|item| {
            Ok((
                item.path.as_str(),
                read(item).context("could not read what was set aside")?,
            ))
        })
        .collect()
}

/// The names of the functions that assert something, or that use one which does. By the last part of the
/// name, since nothing says which one a call is about.
fn asserting<'a>(files: impl Iterator<Item = &'a Tested>) -> HashSet<&'a str> {
    let mut users: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut waiting = Vec::new();
    for (name, helper) in files.flat_map(|file| &file.helpers) {
        if helper.asserts || helper.uses.iter().any(|used| may_check(used)) {
            waiting.push(name.as_str());
        }
        for used in &helper.uses {
            users.entry(used).or_default().push(name);
        }
    }
    let mut found = HashSet::new();
    while let Some(name) = waiting.pop() {
        if found.insert(name) {
            waiting.extend(users.get(name).into_iter().flatten());
        }
    }
    found
}

impl Rule for WeakerTest {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn compares(&self) -> bool {
        true
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let body = &file.module().body;
        let mut collector = Collector {
            file,
            around: Around::default(),
            found: Tested::default(),
            twice: BTreeSet::new(),
        };
        collector.around.is_skipped = collector.is_skipped(body);
        collector.visit_body(body);
        let Collector {
            mut found, twice, ..
        } = collector;
        // An `assert` in the code that is tested says nothing about the test.
        if !found.tests.is_empty() || is_for_tests(file.path()) {
            found.tests.retain(|name, _| !twice.contains(name));
            report.defer(file.module(), serde_json::json!(found));
        }
    }

    fn compare(
        &self,
        before: &[Deferred],
        now: &[Deferred],
        elsewhere: &[Deferred],
    ) -> Result<Vec<Decision>> {
        let before: BTreeMap<&str, Tested> = read(before)?.into_iter().collect();
        let now = read(now)?;
        let elsewhere = read(elsewhere)?;
        let helpers = asserting(now.iter().chain(&elsewhere).map(|(_, file)| file));
        let asks_helper = |uses: &BTreeSet<String>| {
            let mut uses = uses.iter();
            uses.any(|name| helpers.contains(name.as_str()) || may_check(name))
        };
        let is_skipped = |test: &Test| match &test.skip {
            Skip::No => false,
            Skip::Yes => true,
            Skip::After(uses) => !asks_helper(uses),
        };
        let mut found = Vec::new();
        for (item, (path, file)) in now.iter().enumerate() {
            let Some(older) = before.get(path) else {
                continue;
            };
            for (name, now) in &file.tests {
                let Some(before) = older.tests.get(name) else {
                    continue;
                };
                if is_skipped(before) {
                    continue;
                }
                let short = name.rsplit('.').next().unwrap_or(name);
                let message = if is_skipped(now) {
                    format!("this change skips `{short}`, or expects it to fail")
                } else if before.seen.asserts && !now.seen.asserts && !asks_helper(&now.seen.uses) {
                    format!("this change removed the last assertion in `{short}`")
                } else {
                    continue;
                };
                found.push(Decision {
                    item,
                    span: Some(now.span),
                    message,
                    certain: true,
                    not_checked: false,
                });
            }
        }
        Ok(found)
    }
}
