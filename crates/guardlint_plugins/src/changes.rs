//! What a change took away. These rules compare the code with an older version, test by test.
//!
//! Each file sets aside one item with what is known about its tests. The two versions of those are
//! compared when every file has been read.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result};
use guardlint_core::ast::helpers::map_callable;
use guardlint_core::ast::visitor::{Visitor, walk_stmt};
use guardlint_core::ast::{Decorator, Expr, Stmt, StmtClassDef, StmtFunctionDef};
use guardlint_core::{
    Decision, Deferred, FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, Span,
    TextRange, TextSize, TokenKind,
};
use serde::{Deserialize, Serialize};

use crate::testing::{Parts, is_decorated, is_skip, is_test};
use crate::{describe, off_by_default};

pub(crate) struct Changes;

impl Plugin for Changes {
    fn name(&self) -> &'static str {
        "changes"
    }

    fn rules(&self, _: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        Ok(vec![Box::new(WeakerTest {
            info: off_by_default(describe(
                "no-weaker-test",
                "Bans a change that skips a test which ran before, or expects it to fail.",
                "Let the test run, and fix the code if it fails. If the behaviour was changed on purpose, \
                 assert the new behaviour. If the test can't run for now, say why in an exception on the \
                 line of its `def`.",
                &[
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip(reason='flaky')\ndef test_f():\n    assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.xfail\ndef test_f():\n    assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef test_f():\n    pytest.skip('flaky')\n    assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef test_f():\n    pytest.xfail('flaky')\n    assert f() == 1",
                    "class TestF:\n    def test_f(self):\n        assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\nclass TestF:\n    def test_f(self):\n        assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\npytestmark = pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\npytestmark = (pytest.mark.slow, pytest.mark.skip)\ndef test_f():\n    assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\npytest.skip('flaky', allow_module_level=True)\ndef test_f():\n    assert f() == 1",
                    "from unittest import TestCase\nclass TestF(TestCase):\n    def test_f(self):\n        self.assertEqual(f(), 1)\n# --- after the change ---\nfrom unittest import TestCase\nclass TestF(TestCase):\n    def test_f(self):\n        self.skipTest('flaky')\n        self.assertEqual(f(), 1)",
                    "from unittest import TestCase\nclass TestF(TestCase):\n    def test_f(self):\n        self.assertEqual(f(), 1)\n# --- after the change ---\nfrom unittest import TestCase, skip\nclass TestF(TestCase):\n    @skip('flaky')\n    def test_f(self):\n        self.assertEqual(f(), 1)",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nfrom pytest import mark\n@mark.skip\ndef test_f():\n    assert f() == 1",
                    // Only a text is about skipping.
                    "def test_f():\n    assert f() == '1 skipped'\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == '1 skipped'",
                    // What it had before never skips a test, and what another test does is its own business.
                    "import pytest\n@pytest.mark.parametrize('x', [1, 2])\ndef test_f(x):\n    assert f(x) == 1\n@pytest.mark.skip\ndef test_g():\n    assert g() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\n@pytest.mark.parametrize('x', [1, 2])\ndef test_f(x):\n    assert f(x) == 1\n@pytest.mark.skip\ndef test_g():\n    assert g() == 1",
                    "from unittest import mock\n@mock.patch('shop.pay')\n@mock.patch.object(Shop, 'open')\ndef test_f(opened, pay):\n    assert f() == 1\n# --- after the change ---\nfrom unittest import mock\nimport pytest\n@pytest.mark.skip\n@mock.patch('shop.pay')\n@mock.patch.object(Shop, 'open')\ndef test_f(opened, pay):\n    assert f() == 1",
                ],
                &[
                    // It is skipped only sometimes.
                    "import sys, pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport sys, pytest\n@pytest.mark.skipif(sys.platform == 'win32', reason='no fork')\ndef test_f():\n    assert f() == 1",
                    "import sys, pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport sys, pytest\n@pytest.mark.xfail(sys.platform == 'win32', reason='no fork')\ndef test_f():\n    assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\nfrom marks import OPTIONS\n@pytest.mark.xfail(**OPTIONS)\ndef test_f():\n    assert f() == 1",
                    "import sys\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport sys\nfrom unittest import skipIf as skip\n@skip(sys.platform == 'win32', 'no fork')\ndef test_f():\n    assert f() == 1",
                    // It has to fail in a certain way.
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.xfail(raises=ValueError, strict=True)\ndef test_f():\n    f()",
                    // It does something else first, which may check something or end it.
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef test_f():\n    assert f() == 1\n    pytest.skip('the rest needs a server')",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef test_f():\n    if net():\n        assert f() == 1\n        return\n    pytest.skip('offline')",
                    // Something else is called `skip`.
                    "def test_f():\n    r = reader()\n    assert r.read() == 1\n# --- after the change ---\ndef test_f():\n    r = reader()\n    r.skip(2)\n    assert r.read() == 1",
                    "from helpers import skip\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nfrom helpers import skip\n@skip('mysql')\ndef test_f():\n    assert f() == 1",
                    // It was skipped before.
                    "import pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.xfail\ndef test_f():\n    assert f() == 1",
                    "import pytest\n@pytest.mark.skip\nclass TestF:\n    def test_f(self):\n        assert f() == 1\n# --- after the change ---\nimport pytest\nclass TestF:\n    @pytest.mark.skip\n    def test_f(self):\n        assert f() == 1",
                    "import pytest\nbroken = pytest.mark.skip(reason='flaky')\n@broken\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "import pytest\nmark = pytest.mark\n@mark.skip\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "import pytest\nfrom marks import broken\npytestmark = [broken]\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\npytestmark = pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    // It may have been, or was at times.
                    "import pytest\n@pytest.mark.skipif(True, reason='flaky')\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "import pytest\n@pytest.mark.skipif(old(), reason='old')\n@pytest.mark.slow\nclass TestF:\n    def test_f(self):\n        assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\n@pytest.mark.slow\nclass TestF:\n    def test_f(self):\n        assert f() == 1",
                    "import pytest\ndef test_f():\n    with quiet():\n        pytest.skip('flaky')\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef test_f():\n    pytest.skip('flaky')\n    assert f() == 1",
                    "import pytest\nwith quiet():\n    pytest.skip('flaky', allow_module_level=True)\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\npytest.skip('flaky', allow_module_level=True)\ndef test_f():\n    assert f() == 1",
                    "import unittest\nclass TestF(unittest.TestCase):\n    def setUp(self):\n        self.skipTest('flaky')\n    def test_f(self):\n        self.assertEqual(f(), 1)\n# --- after the change ---\nimport unittest\n@unittest.skip('flaky')\nclass TestF(unittest.TestCase):\n    def test_f(self):\n        self.assertEqual(f(), 1)",
                    // Something else in the file may have skipped it.
                    "import pytest\ndef needs_net(f):\n    def inner(*args):\n        if not net():\n            pytest.skip('offline')\n        return f(*args)\n    return inner\n@needs_net\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "import pytest\ndef broken(f):\n    return pytest.mark.skip(reason='flaky')(f)\n@broken\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "from helpers import retry\ndef flaky(f):\n    return retry(f)\n@flaky\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "import pytest\n@pytest.mark.network\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "import pytest\n@pytest.mark.parametrize('x', [])\ndef test_f(x):\n    assert f(x) == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "def test_f(skip_without_net):\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "import pytest\n@pytest.mark.usefixtures('net')\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "def test_f(request):\n    request.getfixturevalue('skip_without_net')\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "import pytest\nnp = pytest.importorskip('numpy')\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\npytest.skip('no numpy', allow_module_level=True)\ndef test_f():\n    assert f() == 1",
                    "import unittest\nclass Base(unittest.TestCase):\n    def setUp(self):\n        self.skipTest('flaky')\nclass TestF(Base):\n    def test_f(self):\n        self.assertEqual(f(), 1)\n# --- after the change ---\nimport unittest\nclass TestF(unittest.TestCase):\n    def test_f(self):\n        self.skipTest('flaky')",
                    "from helpers import NetworkTest\nclass TestF(NetworkTest):\n    def test_f(self):\n        assert f() == 1\n# --- after the change ---\nimport pytest\nclass TestF:\n    @pytest.mark.skip\n    def test_f(self):\n        assert f() == 1",
                    "class TestF:\n    __test__ = False\n    def test_f(self):\n        assert f() == 1\n# --- after the change ---\nimport pytest\nclass TestF:\n    @pytest.mark.skip\n    def test_f(self):\n        assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\ntest_f = pytest.mark.skip(test_f)\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "from marks import broken\ndef test_f():\n    assert f() == 1\ntest_f = broken(test_f)\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    // It ended early, at times or always.
                    "def test_f():\n    return\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "def test_f():\n    if net():\n        assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "def test_f():\n    with client() as c:\n        if net():\n            assert c.get() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "def test_f():\n    for x in rows():\n        if x.a:\n            assert x.b\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "def test_f():\n    try:\n        if net():\n            assert f() == 1\n    finally:\n        stop()\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    "def test_f():\n    match f():\n        case [x]:\n            assert x == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
                    // Only one system skips it, or only another class is skipped.
                    "import sys\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport sys, pytest\nif sys.platform == 'win32':\n    @pytest.mark.skip\n    def test_f():\n        assert f() == 1",
                    "def test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef test_f():\n    assert f() == 1\nclass TestG:\n    pass\nTestG.pytestmark = pytest.mark.skip",
                    // It checked nothing yet.
                    "def test_f():\n    ...\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    ...",
                    "def test_f():\n    'It works.'\n    raise NotImplementedError\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    'It works.'\n    raise NotImplementedError",
                    // The test is gone, or is new.
                    "def test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_g():\n    assert f() == 1",
                ],
            )),
        })])
    }
}

struct WeakerTest {
    info: RuleInfo,
}

/// The tests of a file by name, with the class.
type Tests = BTreeMap<String, Test>;

#[derive(Debug, Serialize, Deserialize)]
struct Test {
    span: Span,
    /// It is always skipped, or expected to fail.
    is_skipped: bool,
    /// It is plainly a test that runs. A test can be neither, and then nothing is said about it.
    runs: bool,
}

/// Words in the names outside of the other tests that stop [`Test::runs`]. A decorator, a fixture,
/// a base class or a `setUp` can skip a test in many ways, but hardly without one of these.
const DOUBTS: [&str; 7] = [
    "skip",
    "xfail",
    "expectedfailure",
    "usefixtures",
    "getfixturevalue",
    "pytestmark",
    "__test__",
];

/// Decorators of pytest and `unittest.mock` that never skip a test, by the end of their names. Any other may, also a
/// mark such as `pytest.mark.network`, which a `conftest.py` can read.
const HARMLESS: [&str; 10] = [
    "parametrize",
    "filterwarnings",
    "asyncio",
    "anyio",
    "django_db",
    "timeout",
    "patch",
    "object",
    "dict",
    "multiple",
];

/// Collects the tests of a file, also those in an `if` or a `try`.
struct Collector<'a, 'f> {
    file: &'f FileContext<'a>,
    /// The names of the classes around, each with a dot.
    class: String,
    /// What holds for every test in the class or file.
    is_skipped: bool,
    runs: bool,
    /// Whether this is in something like an `if`, so that the test may not be there at all.
    is_conditional: bool,
    tests: Tests,
    /// Those that are there twice, as in an `if` and its `else`.
    twice: BTreeSet<String>,
    /// Where the tests are, in the order of the file.
    ranges: Vec<TextRange>,
}

impl<'a> Collector<'a, '_> {
    fn add_test(&mut self, function: &'a StmtFunctionDef) {
        self.ranges.push(function.range());
        let name = format!("{}{}", self.class, function.name);
        let marks = &function.decorator_list;
        let is_skipped = self.is_skipped || self.has_skip(marks) || self.skips_itself(function);
        let runs = self.runs
            && self.are_harmless(marks)
            && !self.names(function.range()).any(is_doubt)
            && always_asserts(&function.body);
        let test = Test {
            span: self.file.span(function.name.range()),
            is_skipped: is_skipped && !self.is_conditional,
            runs: runs && !self.is_conditional,
        };
        if self.tests.insert(name.clone(), test).is_some() {
            self.twice.insert(name);
        }
    }

    fn add_class(&mut self, class: &'a StmtClassDef) {
        let (is_skipped, runs, length) = (self.is_skipped, self.runs, self.class.len());
        self.class += &format!("{}.", class.name);
        self.is_skipped |= self.has_skip(&class.decorator_list) || self.skips_all(&class.body);
        // Any other base may skip its tests. Without one, pytest only runs a class with such a name.
        let mut bases = class.bases().iter();
        self.runs &= self.are_harmless(&class.decorator_list)
            && class.keywords().is_empty()
            && (!class.bases().is_empty() || class.name.to_lowercase().starts_with("test"))
            && bases.all(|base| is_of_test_package(self.file, base, |name| name == "TestCase"));
        self.visit_body(&class.body);
        self.class.truncate(length);
        (self.is_skipped, self.runs) = (is_skipped, runs);
    }

    fn has_skip(&self, decorators: &[Decorator]) -> bool {
        let mut decorators = decorators.iter();
        decorators.any(|decorator| is_skip_mark(self.file, &decorator.expression))
    }

    /// Whether the body of a class or a file skips every test in it.
    fn skips_all(&self, body: &[Stmt]) -> bool {
        let marks = body.iter().filter_map(marks).next_back();
        marks.is_some_and(|marks| marks.iter().any(|mark| is_skip_mark(self.file, mark)))
            || body.iter().any(|stmt| skips(self.file, stmt))
    }

    /// A test always skips itself only when it does nothing else before that, which could check something.
    fn skips_itself(&self, function: &StmtFunctionDef) -> bool {
        let mut stmts = function.body.iter().filter(|stmt| {
            let text = stmt.as_expr_stmt();
            !text.is_some_and(|stmt| stmt.value.is_literal_expr())
                && !matches!(stmt, Stmt::Import(_) | Stmt::ImportFrom(_) | Stmt::Pass(_))
        });
        stmts.next().is_some_and(|first| skips(self.file, first))
    }

    fn are_harmless(&self, decorators: &[Decorator]) -> bool {
        // pytest skips a test that has no values to run with.
        let is_empty = |value: &Expr| match value {
            Expr::List(list) => list.elts.is_empty(),
            Expr::Tuple(tuple) => tuple.elts.is_empty(),
            _ => false,
        };
        decorators.iter().all(|decorator| {
            let call = decorator.expression.as_call_expr();
            let mut values = call
                .into_iter()
                .flat_map(|call| call.arguments.iter_source_order());
            !values.any(|value| is_empty(value.value()))
                && is_of_test_package(self.file, map_callable(&decorator.expression), |name| {
                    HARMLESS.contains(&name)
                })
        })
    }

    fn names(&self, range: TextRange) -> impl Iterator<Item = &'a str> {
        let tokens = self.file.tokens().in_range(range).iter();
        let names = tokens.filter(|token| token.kind() == TokenKind::Identifier);
        names.map(|name| self.file.text(name))
    }

    fn finish(mut self) -> Tests {
        let mut start = TextSize::default();
        let mut outside = HashSet::new();
        let end = self.file.text_range().end();
        for range in self.ranges.iter().chain([&TextRange::empty(end)]) {
            outside.extend(self.names(TextRange::new(start, range.start())));
            start = range.end();
        }
        let has_doubt = outside.iter().any(|name| is_doubt(name));
        self.tests.retain(|name, _| !self.twice.contains(name));
        for (name, test) in &mut self.tests {
            // Something like `test_f = broken(test_f)` does something to it.
            test.runs &= !has_doubt && !outside.contains(short(name));
        }
        self.tests
    }
}

impl<'a> Visitor<'a> for Collector<'a, '_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(function) => {
                if is_test(&function.name) && !is_decorated(function, "fixture") {
                    self.add_test(function);
                }
            }
            Stmt::ClassDef(class) => self.add_class(class),
            _ => {
                let outer = std::mem::replace(&mut self.is_conditional, true);
                walk_stmt(self, stmt);
                self.is_conditional = outer;
            }
        }
    }

    fn visit_expr(&mut self, _: &'a Expr) {}
}

fn is_doubt(name: &str) -> bool {
    let name = name.to_lowercase();
    DOUBTS.iter().any(|word| name.contains(word))
}

/// The name of a test without its class.
fn short(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// Whether a test plainly checks something: it has an assertion that no `if` guards, and nothing that ends it early.
fn always_asserts(body: &[Stmt]) -> bool {
    let parts = Parts::of(body);
    let choices: Vec<_> = parts
        .stmts
        .iter()
        .filter(|stmt| matches!(stmt, Stmt::If(_) | Stmt::Match(_)))
        .map(Ranged::range)
        .collect();
    !body.iter().any(Stmt::is_raise_stmt)
        && !parts.stmts.iter().any(|stmt| stmt.is_return_stmt())
        && parts.assertions().any(|assertion| {
            !choices
                .iter()
                .any(|choice| choice.contains_range(assertion))
        })
}

/// Whether a statement skips the test or the file: `pytest.skip("why")`, `pytest.xfail("why")`,
/// `self.skipTest("why")` or `raise SkipTest`.
fn skips(file: &FileContext, stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Expr(stmt) => {
            let call = stmt.value.as_call_expr();
            call.is_some_and(|call| is_skip(file, &call.func))
        }
        Stmt::Raise(raise) => {
            let error = raise.exc.as_deref();
            error.is_some_and(|error| is_skip(file, map_callable(error)))
        }
        _ => false,
    }
}

/// A decorator or mark such as `pytest.mark.skip`, `unittest.skip("why")` and `expectedFailure`. One that
/// depends on something, such as the system, is not meant, nor one that wants a certain error.
fn is_skip_mark(file: &FileContext, mark: &Expr) -> bool {
    let name = map_callable(mark);
    if is_of_test_package(file, name, |name| name == "xfail") {
        return mark.as_call_expr().is_none_or(|call| {
            let has = |name| call.arguments.find_keyword(name).is_some();
            let mut options = call.arguments.keywords.iter();
            // `**options` may have a condition.
            let is_known = options.all(|option| option.arg.is_some());
            let has_condition = !call.arguments.args.is_empty() || has("condition");
            is_known && !has_condition && !(has("raises") && has("strict"))
        });
    }
    is_of_test_package(file, name, |name| {
        matches!(name, "skip" | "expectedFailure")
    })
}

/// Whether something comes from pytest or `unittest`, and has such a name there. Much else is called `skip`,
/// such as a method of a reader.
fn is_of_test_package(file: &FileContext, expr: &Expr, has_name: fn(&str) -> bool) -> bool {
    file.full_names(expr).iter().any(|name| {
        let package = name.split('.').next();
        matches!(package, Some("pytest" | "_pytest" | "unittest"))
            && name.rsplit('.').next().is_some_and(has_name)
    })
}

/// The marks in `pytestmark = pytest.mark.skip`, or in a list of them.
fn marks(stmt: &Stmt) -> Option<&[Expr]> {
    let (targets, value) = match stmt {
        Stmt::Assign(assign) => (&*assign.targets, Some(&*assign.value)),
        Stmt::AnnAssign(assign) => (
            std::slice::from_ref(&*assign.target),
            assign.value.as_deref(),
        ),
        _ => return None,
    };
    let mut names = targets.iter().filter_map(|target| target.as_name_expr());
    if !names.any(|name| name.id == "pytestmark") {
        return None;
    }
    Some(match value? {
        Expr::List(marks) => &marks.elts,
        Expr::Tuple(marks) => &marks.elts,
        mark => std::slice::from_ref(mark),
    })
}

fn read(item: &Deferred) -> Result<Tests> {
    Tests::deserialize(&item.payload).context("could not read what was set aside")
}

impl Rule for WeakerTest {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn compares_versions(&self) -> bool {
        true
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let body = &file.module().body;
        let mut collector = Collector {
            file,
            class: String::new(),
            is_skipped: false,
            runs: true,
            is_conditional: false,
            tests: Tests::new(),
            twice: BTreeSet::new(),
            ranges: Vec::new(),
        };
        collector.is_skipped = collector.skips_all(body);
        collector.visit_body(body);
        let tests = collector.finish();
        if !tests.is_empty() {
            report.defer(file.module(), serde_json::json!(tests));
        }
    }

    fn compare(&self, before: &[Deferred], now: &[Deferred]) -> Result<Vec<Decision>> {
        let before: HashMap<&str, &Deferred> =
            before.iter().map(|item| (&*item.path, item)).collect();
        let mut found = Vec::new();
        for (item, now) in now.iter().enumerate() {
            let Some(before) = before.get(&*now.path) else {
                continue;
            };
            let before = read(before)?;
            for (name, now) in read(now)? {
                let is_new = now.is_skipped && before.get(&name).is_some_and(|test| test.runs);
                if is_new {
                    let name = short(&name);
                    found.push(Decision {
                        item,
                        span: Some(now.span),
                        message: format!("this change skips `{name}`, or expects it to fail"),
                        certain: true,
                        not_checked: false,
                    });
                }
            }
        }
        Ok(found)
    }
}
