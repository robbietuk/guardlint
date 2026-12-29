//! What a change took away. These rules compare the code with an older version, function by function.
//!
//! Each file sets aside one item with what is known about its functions. The two versions of those are
//! compared when every file has been read.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result};
use guardlint_core::ast::helpers::map_callable;
use guardlint_core::ast::visitor::{Visitor, walk_decorator, walk_expr, walk_keyword, walk_stmt};
use guardlint_core::ast::{
    Alias, Decorator, Expr, ExprCall, Keyword, Parameter, Stmt, StmtClassDef, StmtFunctionDef,
};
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
                    "from unittest import TestCase, skip\nclass TestF(TestCase):\n    def test_f(self):\n        self.assertEqual(f(), 1)\n# --- after the change ---\nfrom unittest import TestCase, skip\nclass TestF(TestCase):\n    @skip('flaky')\n    def test_f(self):\n        self.assertEqual(f(), 1)",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nfrom pytest import mark\n@mark.skip\ndef test_f():\n    assert f() == 1",
                    "def test_f():\n    assert f() == 1\n# --- after the change ---\ndef test_f() -> None:\n    result = f()",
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
                    // Something else in the test may check it.
                    "from helpers import same\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nfrom helpers import same\ndef test_f():\n    map(same, f())",
                    "def test_f():\n    assert f() == 1\n# --- after the change ---\nfrom helpers import same as eq\ndef test_f():\n    eq(f())",
                    "def test_f():\n    assert f() == 1\n# --- after the change ---\nimport helpers\n@helpers.quiet\ndef test_f():\n    f()",
                    "def test_f():\n    x = f()\n    assert len(x) == 1\n# --- after the change ---\ndef test_f():\n    [x] = f()",
                    "def test_f(x):\n    f(x)\n    assert not x.seen\n# --- after the change ---\nimport pytest\n@pytest.mark.filterwarnings('error')\ndef test_f(x):\n    f(x)",
                    "import pytest\ndef test_f():\n    with pytest.raises(ValueError):\n        f()\n# --- after the change ---\nimport pytest\n@pytest.mark.xfail(raises=ValueError, strict=True)\ndef test_f():\n    f()",
                    // Something around it may.
                    "def test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.fixture(autouse=True)\ndef quiet(capsys):\n    yield\n    assert not capsys.readouterr().err\ndef test_f():\n    f()",
                    "def test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\npytestmark = pytest.mark.usefixtures('quiet')\ndef test_f():\n    f()",
                    "class TestF(Base):\n    def test_f(self):\n        assert f() == 1\n# --- after the change ---\nclass TestF(Base):\n    def tearDown(self):\n        self.log.assert_empty()\n    def test_f(self):\n        f()",
                    // It used something else that still checks it.
                    "class Quiet:\n    def __exit__(self, *_):\n        assert not self.seen\ndef test_f():\n    with Quiet() as quiet:\n        f()\n    assert quiet.seen == []\n# --- after the change ---\nclass Quiet:\n    def __exit__(self, *_):\n        assert not self.seen\ndef test_f():\n    with Quiet() as quiet:\n        f()",
                    "import pytest\n@pytest.fixture(name='quiet')\ndef _quiet(capsys):\n    yield\n    assert not capsys.readouterr().err\n@pytest.mark.usefixtures('quiet')\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.fixture(name='quiet')\ndef _quiet(capsys):\n    yield\n    assert not capsys.readouterr().err\n@pytest.mark.usefixtures('quiet')\ndef test_f():\n    f()",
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
                    "from helpers import skip\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nfrom helpers import skip\n@skip('mysql')\ndef test_f():\n    assert f() == 1",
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
    /// What tests may use: the other functions, by name without the class, and what a class does by itself.
    helpers: BTreeMap<String, Seen>,
    /// What holds for every test in a class, by its name with a dot, or in the file, which has no name.
    around: BTreeMap<String, Seen>,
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
    /// It does this first, which may check something.
    After(Seen),
}

/// What is in a function, with the functions in it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Seen {
    asserts: bool,
    /// The last part of the name of everything that it uses, without the names that it only gives to values.
    names: BTreeSet<String>,
    /// The last part of the name of everything that it calls or is decorated with.
    calls: BTreeSet<String>,
}

impl Seen {
    fn add(&mut self, other: Self) {
        self.asserts |= other.asserts;
        self.names.extend(other.names);
        self.calls.extend(other.calls);
    }

    /// Whether it holds something that could check what `older` checked. To know what can is hopeless, so
    /// this is everything that was not there: only removals, other literals and `x = ...` are not.
    fn adds_to(&self, older: &Self) -> bool {
        let is_new = |name: &String| name != "print";
        (self.asserts && !older.asserts)
            || self.names.difference(&older.names).any(is_new)
            || self.calls.difference(&older.calls).any(is_new)
    }
}

/// Collects a [`Seen`].
struct Reader<'a, 'f> {
    /// What this file imports under another name.
    aliases: &'f HashMap<&'a str, &'a str>,
    seen: Seen,
    /// Names that are used, some of which may be `given`.
    used: BTreeSet<&'a str>,
    /// The `x` in `x = ...`. What it is given is seen by itself.
    given: BTreeSet<&'a str>,
}

impl<'a, 'f> Reader<'a, 'f> {
    fn new(aliases: &'f HashMap<&'a str, &'a str>) -> Self {
        Self {
            aliases,
            seen: Seen::default(),
            used: BTreeSet::new(),
            given: BTreeSet::new(),
        }
    }

    fn function(mut self, function: &'a StmtFunctionDef) -> Seen {
        self.visit_parameters(&function.parameters);
        self.visit_body(&function.body);
        // A mark that makes warnings errors is not an assertion, so it is none that can be removed.
        let asserts = self.seen.asserts;
        self.decorators(&function.decorator_list);
        self.seen.asserts = asserts;
        self.done()
    }

    fn decorators(&mut self, decorators: &'a [Decorator]) {
        for decorator in decorators {
            self.visit_decorator(decorator);
        }
    }

    fn done(mut self) -> Seen {
        for name in self.used.difference(&self.given) {
            let original = self.aliases.get(name).copied();
            let names = std::iter::once(*name).chain(original);
            self.seen.names.extend(names.map(ToString::to_string));
        }
        self.seen
    }

    fn name(&mut self, name: &str) {
        self.seen.names.insert(name.to_string());
    }

    /// Remembers the `x` in `x = ...`, or reads what else is on the left.
    fn target(&mut self, target: &'a Expr) {
        if let Expr::Name(name) = target {
            self.given.insert(&name.id);
        } else {
            self.visit_expr(target);
        }
    }
}

impl<'a> Visitor<'a> for Reader<'a, '_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Assert(_) => self.seen.asserts = true,
            Stmt::Raise(raise) => {
                self.name("raise");
                let error = raise.exc.as_deref().map(map_callable);
                self.seen.asserts |= error.and_then(last_name) == Some("AssertionError");
            }
            Stmt::With(_) => self.name("with"),
            Stmt::FunctionDef(function) => self.name(&function.name),
            Stmt::ClassDef(class) => self.name(&class.name),
            Stmt::Assign(assign) => {
                self.visit_expr(&assign.value);
                for target in &assign.targets {
                    self.target(target);
                }
                return;
            }
            Stmt::AnnAssign(assign) => {
                if let Some(value) = &assign.value {
                    self.visit_expr(value);
                }
                self.target(&assign.target);
                return;
            }
            _ => {}
        }
        walk_stmt(self, stmt);
    }

    // A type checks nothing.
    fn visit_annotation(&mut self, _: &'a Expr) {}

    fn visit_decorator(&mut self, decorator: &'a Decorator) {
        let name = last_name(map_callable(&decorator.expression));
        self.seen.calls.extend(name.map(ToString::to_string));
        walk_decorator(self, decorator);
    }

    fn visit_parameter(&mut self, parameter: &'a Parameter) {
        self.name(&parameter.name);
    }

    fn visit_keyword(&mut self, keyword: &'a Keyword) {
        if let Some(name) = &keyword.arg {
            self.name(name);
        }
        walk_keyword(self, keyword);
    }

    fn visit_alias(&mut self, alias: &'a Alias) {
        self.name(alias.name.rsplit('.').next().unwrap_or(&alias.name));
        if let Some(name) = &alias.asname {
            self.name(name);
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Name(name) => {
                self.used.insert(&name.id);
            }
            Expr::Attribute(attribute) => self.name(&attribute.attr),
            Expr::Call(call) => {
                self.seen.asserts |= is_check(call);
                let name = last_name(&call.func);
                self.seen.calls.extend(name.map(ToString::to_string));
                // Here a literal says which fixture to use, or what to do.
                if let Some("usefixtures" | "getfixturevalue" | "filterwarnings" | "simplefilter") =
                    name
                {
                    let texts = call.arguments.args.iter();
                    for text in texts.filter_map(Expr::as_string_literal_expr) {
                        self.name(text.value.to_str());
                    }
                }
            }
            _ => {}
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
    aliases: HashMap<&'a str, &'a str>,
    around: Around<'a>,
    found: Tested,
    twice: BTreeSet<String>,
}

impl<'a> Collector<'a, '_> {
    fn add_test(&mut self, function: &'a StmtFunctionDef) {
        let is_skip = |decorator: &Decorator| is_skip(self.file, &decorator.expression);
        let mut decorators = function.decorator_list.iter();
        let mut around = self.around.decorators.iter().copied();
        let is_marked = decorators.any(is_skip) || around.any(is_skip);
        let test = Test {
            span: self.file.span(function.name.range()),
            seen: Reader::new(&self.aliases).function(function),
            skip: if is_marked || self.around.is_skipped {
                Skip::Yes
            } else {
                self.skips_itself(&function.body)
            },
        };
        let name = format!("{}{}", self.around.name, function.name);
        if self.found.tests.insert(name.clone(), test).is_some() {
            self.twice.insert(name);
        }
    }

    fn add_function(&mut self, function: &'a StmtFunctionDef) {
        let seen = || Reader::new(&self.aliases).function(function);
        let fixture = function
            .decorator_list
            .iter()
            .filter_map(|decorator| decorator.expression.as_call_expr())
            .find(|call| last_name(&call.func) == Some("fixture"));
        let option = |name: &str| fixture?.arguments.find_keyword(name).map(|it| &it.value);
        let is_automatic = option("autouse").is_some_and(|value| !is_false(value));
        let runs = runs_by_itself(&function.name);
        if is_automatic || runs {
            let around = self.found.around.entry(self.around.name.clone());
            let around = around.or_default();
            around.add(seen());
            // No name that something else can have.
            around.names.insert(format!("def {}", function.name));
        }
        // Every other class has a `setUp`, so its name says nothing.
        if !runs {
            let other_name = option("name").and_then(Expr::as_string_literal_expr);
            let names = std::iter::once(function.name.as_str());
            for name in names.chain(other_name.map(|name| name.value.to_str())) {
                let helper = self.found.helpers.entry(name.to_string());
                helper.or_default().add(seen());
            }
        }
    }

    fn add_class(&mut self, class: &'a StmtClassDef) {
        let mut reader = Reader::new(&self.aliases);
        reader.decorators(&class.decorator_list);
        if let Some(arguments) = &class.arguments {
            reader.visit_arguments(arguments);
        }
        let seen = reader.done();
        let outer = self.around.clone();
        self.around.name += &format!("{}.", class.name);
        self.around.decorators.extend(&class.decorator_list);
        self.around.is_skipped = self.is_skipped(&class.body);
        self.visit_body(&class.body);
        let name = std::mem::replace(&mut self.around, outer).name;
        let around = self.found.around.entry(name).or_default();
        around.add(seen);
        let helper = self.found.helpers.entry(class.name.to_string());
        helper.or_default().add(around.clone());
    }

    fn is_skipped(&self, body: &[Stmt]) -> bool {
        self.around.is_skipped
            || body
                .iter()
                .flat_map(marks)
                .any(|mark| is_skip(self.file, mark))
            || !matches!(self.skips_itself(body), Skip::No)
    }

    /// Whether a block always skips the test, with `pytest.skip("why")`, `pytest.xfail("why")`,
    /// `self.skipTest("why")` or `raise SkipTest`. It doesn't when it may have asserted something or ended
    /// before that.
    fn skips_itself(&self, body: &[Stmt]) -> Skip {
        let skips = |stmt: &Stmt| match stmt {
            Stmt::Expr(stmt) => {
                let call = stmt.value.as_call_expr();
                call.is_some_and(|call| match last_name(&call.func) {
                    Some("skipTest") => true,
                    Some("skip" | "xfail") => is_of_test_package(self.file, &call.func),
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
        let mut reader = Reader::new(&self.aliases);
        reader.visit_body(before);
        let seen = reader.done();
        if seen.asserts || Parts::of(before).stmts.iter().any(ends) {
            return Skip::No;
        }
        Skip::After(seen)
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
            Stmt::FunctionDef(function) => self.add_function(function),
            Stmt::ClassDef(class) => self.add_class(class),
            _ => {
                let marks = marks(stmt);
                if !marks.is_empty() {
                    let mut reader = Reader::new(&self.aliases);
                    for mark in marks {
                        reader.visit_expr(mark);
                    }
                    let around = self.found.around.entry(self.around.name.clone());
                    around.or_default().add(reader.done());
                }
                walk_stmt(self, stmt);
            }
        }
    }

    fn visit_expr(&mut self, _: &'a Expr) {}
}

fn is_false(value: &Expr) -> bool {
    value
        .as_boolean_literal_expr()
        .is_some_and(|value| !value.value)
}

/// Whether nothing needs to call a function with this name: `setUp`, `teardown_method`, `__exit__`, and the
/// hooks of pytest.
fn runs_by_itself(name: &str) -> bool {
    let plain = name.to_ascii_lowercase().replace('_', "");
    let plain = plain.strip_prefix("async").unwrap_or(&plain);
    let of = plain
        .strip_prefix("setup")
        .or_else(|| plain.strip_prefix("teardown"));
    matches!(of, Some("" | "class" | "module" | "method" | "function"))
        || name.starts_with("pytest_")
        || (name.starts_with("__") && name.ends_with("__"))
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

/// Whether a name leads to pytest or `unittest`. Much else is called `skip`, such as a method of a reader.
fn is_of_test_package(file: &FileContext, expr: &Expr) -> bool {
    file.full_names(expr).iter().any(|name| {
        let package = name.split('.').next();
        matches!(package, Some("pytest" | "_pytest" | "unittest"))
    })
}

/// A decorator or mark such as `pytest.mark.skip`, `unittest.skip("why")` and `expectedFailure`. One that
/// depends on something, such as the system, is not meant, nor one that wants a certain error.
fn is_skip(file: &FileContext, expr: &Expr) -> bool {
    let mark = map_callable(expr);
    let is_always = match last_name(mark) {
        Some("skip" | "expectedFailure") => true,
        Some("xfail") => expr.as_call_expr().is_none_or(|call| {
            let option = |name| call.arguments.find_keyword(name);
            let is_strict = option("strict").is_some_and(|strict| !is_false(&strict.value));
            let has_condition = !call.arguments.args.is_empty() || option("condition").is_some();
            let wants_error = is_strict && option("raises").is_some();
            !has_condition && !wants_error
        }),
        _ => false,
    };
    is_always && is_of_test_package(file, mark)
}

/// The marks in `pytestmark = pytest.mark.skip`, or in a list of them.
fn marks(stmt: &Stmt) -> &[Expr] {
    let (targets, value) = match stmt {
        Stmt::Assign(assign) => (&*assign.targets, Some(&*assign.value)),
        Stmt::AnnAssign(assign) => (
            std::slice::from_ref(&*assign.target),
            assign.value.as_deref(),
        ),
        _ => return &[],
    };
    let mut targets = targets.iter();
    if !targets.any(|target| last_name(target) == Some("pytestmark")) {
        return &[];
    }
    match value {
        Some(Expr::List(marks)) => &marks.elts,
        Some(Expr::Tuple(marks)) => &marks.elts,
        Some(mark) => std::slice::from_ref(mark),
        None => &[],
    }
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

/// The names of the functions and classes that assert something, or that use one which does. By the last part
/// of the name, since nothing says which one a call is about.
fn asserting<'a>(files: impl Iterator<Item = &'a Tested>) -> HashSet<&'a str> {
    let mut users: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut waiting = Vec::new();
    for (name, helper) in files.flat_map(|file| &file.helpers) {
        if helper.asserts || helper.calls.iter().any(|used| may_check(used)) {
            waiting.push(name.as_str());
        }
        for used in &helper.names {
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

    fn compares_versions(&self) -> bool {
        true
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let body = &file.module().body;
        let mut collector = Collector {
            file,
            aliases: Parts::of(body)
                .stmts
                .iter()
                .filter_map(|stmt| stmt.as_import_from_stmt())
                .flat_map(|import| &import.names)
                .filter_map(|alias| Some((alias.asname.as_deref()?, alias.name.as_str())))
                .collect(),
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
        let may_assert = |seen: &Seen| {
            seen.asserts
                || seen.names.iter().any(|name| helpers.contains(&**name))
                || seen.calls.iter().any(|name| may_check(name))
        };
        let is_skipped = |test: &Test| match &test.skip {
            Skip::No => false,
            Skip::Yes => true,
            Skip::After(seen) => !may_assert(seen),
        };
        let nothing = Tested::default();
        // The fixtures of a folder.
        let around_all = now.iter().filter_map(|(path, file)| {
            let folder = path.strip_suffix("conftest.py")?;
            let older = before.get(path).unwrap_or(&nothing);
            adds_around(file, older, "").then_some(folder)
        });
        let around_all: Vec<&str> = around_all.collect();
        let mut found = Vec::new();
        for (item, (path, file)) in now.iter().enumerate() {
            let Some(older) = before.get(path) else {
                continue;
            };
            let is_replaced_outside = around_all.iter().any(|folder| path.starts_with(folder));
            for (name, now) in &file.tests {
                let Some(before) = older.tests.get(name) else {
                    continue;
                };
                if is_skipped(before) {
                    continue;
                }
                let is_replaced = || {
                    let ends = name.match_indices('.').map(|(at, _)| at + 1);
                    let mut around = std::iter::once(0).chain(ends).map(|end| &name[..end]);
                    is_replaced_outside
                        || may_assert(&now.seen)
                        || now.seen.adds_to(&before.seen)
                        || around.any(|name| {
                            file.around.get(name).is_some_and(may_assert)
                                || adds_around(file, older, name)
                        })
                };
                let short = name.rsplit('.').next().unwrap_or(name);
                let message = if is_skipped(now) {
                    format!("this change skips `{short}`, or expects it to fail")
                } else if before.seen.asserts && !is_replaced() {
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

/// Whether there is something new in what holds for all tests in a class or file.
fn adds_around(now: &Tested, older: &Tested, name: &str) -> bool {
    let nothing = Seen::default();
    let older = older.around.get(name).unwrap_or(&nothing);
    now.around.get(name).is_some_and(|now| now.adds_to(older))
}
