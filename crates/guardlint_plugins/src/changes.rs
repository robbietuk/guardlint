//! What a change took away. These rules compare the code with an older version, function by function.
//!
//! Each file sets aside one item with what is known about its functions. The two versions of those are
//! compared when every file has been read.

use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result};
use guardlint_core::ast::helpers::map_callable;
use guardlint_core::ast::visitor::{Visitor, walk_decorator, walk_expr, walk_keyword, walk_stmt};
use guardlint_core::ast::{
    Alias, AnyNodeRef, Decorator, Expr, ExprCall, Keyword, Parameter, Stmt, StmtClassDef,
    StmtFunctionDef,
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
                    "def run(x):\n    return f(x)\ndef test_f():\n    x = run(1)\n    assert x == 1\n# --- after the change ---\ndef run(x):\n    return f(x)\ndef test_f():\n    x = run(1)\n    print('result', x)",
                    "def test_f():\n    assert f() == 1\n# --- after the change ---\ndef test_f():\n    'It only has to finish.'\n    f()",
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
                    // Something that it used already may check it now.
                    "def run(x):\n    return f(x)\ndef test_f():\n    r = run(1)\n    assert r.status == 200\n# --- after the change ---\ndef run(x):\n    r = f(x)\n    r.raise_for_status()\n    return r\ndef test_f():\n    run(1)",
                    "def run(x):\n    if not x:\n        raise RuntimeError(x)\n    return f(x)\ndef test_f():\n    r = run(1)\n    assert r.status == 200\n# --- after the change ---\ndef run(x):\n    if not x:\n        raise RuntimeError(x)\n    r = f(x)\n    if not r:\n        raise RuntimeError(r)\n    return r\ndef test_f():\n    run(1)",
                    "import pytest\n@pytest.fixture\ndef client():\n    c = C()\n    yield c\ndef test_f(client):\n    assert client.get() == 1\n# --- after the change ---\nimport pytest\n@pytest.fixture\ndef client():\n    c = C()\n    yield c\n    c.raise_errors()\ndef test_f(client):\n    client.get()",
                    "class TestF(Base):\n    def test_f(self):\n        assert f() == 1\n# --- after the change ---\nclass TestF(Base):\n    allowed_log = []\n    def test_f(self):\n        f()",
                    "def test_f():\n    assert f() == 1\n# --- after the change ---\nfrom fixtures import quiet\ndef test_f():\n    f()",
                    "import subprocess\ndef test_f():\n    r = subprocess.run(['x'], check=False)\n    assert r.returncode == 0\n# --- after the change ---\nimport subprocess\ndef test_f():\n    subprocess.run(['x'], check=True)",
                    "def test_f():\n    r = run('x', check=False, shell=True)\n    assert r.code == 0\n# --- after the change ---\ndef test_f():\n    run('x', check=True, shell=False)",
                    "def test_f():\n    r = run('x')\n    assert r.code == 0\n# --- after the change ---\ndef test_f():\n    run('set -e; x')",
                    // It never had one, or was skipped before.
                    "def test_f():\n    f(1)\n# --- after the change ---\ndef test_f():\n    f(2)",
                    "import pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    f()",
                    // It is skipped only sometimes.
                    "import sys, pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport sys, pytest\n@pytest.mark.skipif(sys.platform == 'win32', reason='no fork')\ndef test_f():\n    assert f() == 1",
                    "import sys, pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport sys, pytest\n@pytest.mark.xfail(sys.platform == 'win32', reason='no fork')\ndef test_f():\n    assert f() == 1",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\nfrom marks import OPTIONS\n@pytest.mark.xfail(**OPTIONS)\ndef test_f():\n    assert f() == 1",
                    "import sys\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport sys\nfrom unittest import skipIf as skip\n@skip(sys.platform == 'win32', 'no fork')\ndef test_f():\n    assert f() == 1",
                    // It skips itself only after it checked something, or could have ended.
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef test_f():\n    assert f() == 1\n    pytest.skip('the rest needs a server')",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef test_f():\n    if net():\n        assert f() == 1\n        return\n    pytest.skip('offline')",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef same(x):\n    assert x == 1\ndef test_f():\n    same(f())\n    pytest.skip('the rest needs a server')",
                    // Something else is called `skip`.
                    "def test_f():\n    r = reader()\n    assert r.read() == 1\n# --- after the change ---\ndef test_f():\n    r = reader()\n    r.skip(2)\n    assert r.read() == 1",
                    "from helpers import skip\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nfrom helpers import skip\n@skip('mysql')\ndef test_f():\n    assert f() == 1",
                    // Something else is called `fail`.
                    "def test_f():\n    job.fail('x')\n# --- after the change ---\ndef test_f():\n    f()",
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
    /// Everything outside the tests, with the class: each function and fixture, what a class does by itself,
    /// and the other statements of each class and of the file, whose name ends there.
    parts: BTreeMap<String, Seen>,
    /// What holds for every test in a class, by its name with a dot, or in the file, which has no name.
    around: BTreeMap<String, Seen>,
}

impl Tested {
    fn part(&mut self, name: String) -> &mut Seen {
        self.parts.entry(name).or_default()
    }

    /// What tests may use, by name without the class.
    fn helpers(&self) -> impl Iterator<Item = (&str, &Seen)> {
        let parts = self.parts.iter();
        parts.map(|(name, seen)| (name.rsplit('.').next().unwrap_or(name), seen))
    }

    /// The names of the parts that have something new.
    fn new_since<'a>(&'a self, older: Option<&Self>) -> impl Iterator<Item = &'a str> {
        let nothing = Seen::default();
        let parts = self.parts.iter().zip(self.helpers());
        parts.filter_map(move |((full_name, seen), (name, _))| {
            let older = older.and_then(|older| older.parts.get(full_name));
            seen.adds_to(older.unwrap_or(&nothing)).then_some(name)
        })
    }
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
    /// How often each thing is in it: a name, by its last part, a literal, or a kind of syntax.
    names: BTreeMap<String, usize>,
    /// The last part of the name of everything that it calls or is decorated with.
    calls: BTreeSet<String>,
}

impl Seen {
    fn add(&mut self, other: Self) {
        self.asserts |= other.asserts;
        for (name, count) in other.names {
            *self.names.entry(name).or_default() += count;
        }
        self.calls.extend(other.calls);
    }

    /// Whether it holds something that could check what `older` checked. To know what can is hopeless, so
    /// this is everything that was not there, or not as often.
    fn adds_to(&self, older: &Self) -> bool {
        let is_new = |(name, count): (&String, &usize)| {
            name != "print" && older.names.get(name).is_none_or(|before| count > before)
        };
        (self.asserts && !older.asserts)
            || self.names.iter().any(is_new)
            || self
                .calls
                .difference(&older.calls)
                .any(|name| name != "print")
    }

    fn uses(&self, any_of: &HashSet<&str>) -> bool {
        self.names.keys().any(|name| any_of.contains(&**name))
    }
}

/// What a file imports under another name, by that name.
type Aliases<'a> = HashMap<&'a str, &'a str>;

/// The last part of a name, as it is where it was imported from.
fn original_name<'a>(aliases: &Aliases<'a>, expr: &'a Expr) -> Option<&'a str> {
    let name = last_name(expr)?;
    let original = expr.as_name_expr().and_then(|_| aliases.get(name));
    Some(original.copied().unwrap_or(name))
}

/// Collects a [`Seen`].
struct Reader<'a, 'f> {
    file: &'f FileContext<'a>,
    aliases: &'f Aliases<'a>,
    seen: Seen,
    /// What a `print` says does not matter.
    is_printing: bool,
}

impl<'a> Reader<'a, '_> {
    fn function(mut self, function: &'a StmtFunctionDef) -> Seen {
        self.visit_parameters(&function.parameters);
        self.visit_body(&function.body);
        // A mark that makes warnings errors is not an assertion, so it is none that can be removed.
        let asserts = self.seen.asserts;
        self.decorators(&function.decorator_list);
        self.seen.asserts = asserts;
        self.seen
    }

    fn decorators(&mut self, decorators: &'a [Decorator]) {
        for decorator in decorators {
            self.visit_decorator(decorator);
        }
    }

    fn name(&mut self, name: impl Into<String>) {
        *self.seen.names.entry(name.into()).or_default() += 1;
    }

    fn statement(&mut self, stmt: &Stmt) {
        self.name(format!("{:?}", AnyNodeRef::from(stmt).kind()));
    }

    /// The left side of an assignment. To give something a name is not new, but `[x] = f()` checks the length.
    fn target(&mut self, target: &'a Expr) {
        if !target.is_name_expr() {
            self.name("=");
            self.visit_expr(target);
        }
    }

    /// Whether a call can fail on purpose: an assertion, `pytest.raises`, or making a warning an error.
    fn is_check(&self, call: &ExprCall) -> bool {
        let is_of_test = || match &*call.func {
            Expr::Attribute(method) if matches!(last_name(&method.value), Some("self" | "cls")) => {
                method.value.is_name_expr()
            }
            name => is_of_test_package(self.file, name),
        };
        match original_name(self.aliases, &call.func) {
            Some("raises" | "warns" | "deprecated_call" | "fail") => is_of_test(),
            Some("simplefilter" | "filterwarnings") => call
                .arguments
                .find_argument_value("action", 0)
                .and_then(Expr::as_string_literal_expr)
                .is_some_and(|action| action.value.to_str() == "error"),
            Some(name) => name.starts_with("assert"),
            None => false,
        }
    }
}

impl<'a> Visitor<'a> for Reader<'a, '_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Expr(text) if text.value.is_literal_expr() => return,
            Stmt::Expr(_) | Stmt::Pass(_) => {}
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
            _ => self.statement(stmt),
        }
        match stmt {
            Stmt::Assert(_) => self.seen.asserts = true,
            Stmt::Raise(raise) => {
                let error = raise.exc.as_deref().map(map_callable);
                self.seen.asserts |= error.and_then(last_name) == Some("AssertionError");
            }
            Stmt::FunctionDef(function) => self.name(&*function.name),
            Stmt::ClassDef(class) => self.name(&*class.name),
            Stmt::ImportFrom(import) => {
                for part in import.module.iter().flat_map(|module| module.split('.')) {
                    self.name(part);
                }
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
        self.name(&*parameter.name);
    }

    fn visit_keyword(&mut self, keyword: &'a Keyword) {
        // `check=True` is new when it was `check=False`.
        let value = &keyword.value;
        let value = value.is_literal_expr().then(|| self.file.text(value));
        let name = keyword.arg.as_deref().unwrap_or("**");
        self.name(format!("{name}={}", value.unwrap_or_default()));
        walk_keyword(self, keyword);
    }

    fn visit_alias(&mut self, alias: &'a Alias) {
        for part in alias.name.split('.') {
            self.name(part);
        }
        if let Some(name) = &alias.asname {
            self.name(&**name);
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        let was_printing = self.is_printing;
        match expr {
            Expr::Name(name) => {
                self.name(&*name.id);
                if let Some(original) = self.aliases.get(&*name.id) {
                    self.name(*original);
                }
            }
            Expr::Attribute(attribute) => self.name(&*attribute.attr),
            Expr::Call(call) => {
                self.seen.asserts |= self.is_check(call);
                let name = last_name(&call.func);
                self.seen.calls.extend(name.map(ToString::to_string));
                self.is_printing |= call.func.is_name_expr() && name == Some("print");
            }
            _ if self.is_printing => {}
            // This may be the name of a fixture or a module.
            Expr::StringLiteral(text) => {
                let text = text.value.to_str();
                self.name(text);
                if let Some((_, last)) = text.rsplit_once('.') {
                    self.name(last);
                }
            }
            _ if expr.is_literal_expr() || expr.is_f_string_expr() => {
                self.name(self.file.text(expr));
            }
            _ => self.name(format!("{:?}", AnyNodeRef::from(expr).kind())),
        }
        walk_expr(self, expr);
        self.is_printing = was_printing;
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
    aliases: Aliases<'a>,
    around: Around<'a>,
    found: Tested,
    twice: BTreeSet<String>,
}

impl<'a> Collector<'a, '_> {
    fn reader(&self) -> Reader<'a, '_> {
        Reader {
            file: self.file,
            aliases: &self.aliases,
            seen: Seen::default(),
            is_printing: false,
        }
    }

    /// The other statements of the class or the file.
    fn rest(&mut self, read: impl FnOnce(&mut Reader<'a, '_>)) {
        let mut reader = self.reader();
        read(&mut reader);
        let seen = reader.seen;
        self.found.part(self.around.name.clone()).add(seen);
    }

    fn add_test(&mut self, function: &'a StmtFunctionDef) {
        let is_skip = |decorator: &'a Decorator| self.is_skip(&decorator.expression);
        let mut decorators = function.decorator_list.iter();
        let mut around = self.around.decorators.iter().copied();
        let is_marked = decorators.any(is_skip) || around.any(is_skip);
        let test = Test {
            span: self.file.span(function.name.range()),
            seen: self.reader().function(function),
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
        let fixture = function
            .decorator_list
            .iter()
            .filter_map(|decorator| decorator.expression.as_call_expr())
            .find(|call| last_name(&call.func) == Some("fixture"));
        let option = |name: &str| fixture?.arguments.find_keyword(name).map(|it| &it.value);
        let is_automatic = option("autouse").is_some_and(|value| !is_false(value));
        let other_name = option("name").and_then(Expr::as_string_literal_expr);
        let runs = runs_by_itself(&function.name);
        let seen = self.reader().function(function);
        let class = &self.around.name;
        if is_automatic || runs {
            let around = self.found.around.entry(class.clone()).or_default();
            around.add(seen.clone());
        }
        if let Some(name) = other_name {
            let name = format!("{class}{}", name.value.to_str());
            self.found.part(name).add(seen.clone());
        }
        // Every other class has a `setUp`, so its name says nothing. Nothing else can have this one.
        let name = if runs {
            format!("{class}def {}", function.name)
        } else {
            format!("{class}{}", function.name)
        };
        self.found.part(name).add(seen);
    }

    fn add_class(&mut self, class: &'a StmtClassDef) {
        let mut reader = self.reader();
        reader.decorators(&class.decorator_list);
        if let Some(arguments) = &class.arguments {
            reader.visit_arguments(arguments);
        }
        let seen = reader.seen;
        let outer = self.around.clone();
        self.around.name += &format!("{}.", class.name);
        self.around.decorators.extend(&class.decorator_list);
        self.around.is_skipped = self.is_skipped(&class.body);
        self.visit_body(&class.body);
        let name = std::mem::replace(&mut self.around, outer).name;
        let around = self.found.around.entry(name).or_default();
        around.add(seen);
        let around = around.clone();
        let name = format!("{}{}", self.around.name, class.name);
        self.found.part(name).add(around);
    }

    fn is_skipped(&self, body: &'a [Stmt]) -> bool {
        self.around.is_skipped
            || body.iter().flat_map(marks).any(|mark| self.is_skip(mark))
            || !matches!(self.skips_itself(body), Skip::No)
    }

    /// Whether a block always skips the test, with `pytest.skip("why")`, `pytest.xfail("why")`,
    /// `self.skipTest("why")` or `raise SkipTest`. It doesn't when it may have asserted something or ended
    /// before that.
    fn skips_itself(&self, body: &'a [Stmt]) -> Skip {
        let skips = |stmt: &'a Stmt| match stmt {
            Stmt::Expr(stmt) => {
                let call = stmt.value.as_call_expr();
                call.is_some_and(|call| match original_name(&self.aliases, &call.func) {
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
        let mut reader = self.reader();
        reader.visit_body(before);
        let seen = reader.seen;
        if seen.asserts || Parts::of(before).stmts.iter().any(ends) {
            return Skip::No;
        }
        Skip::After(seen)
    }

    /// A decorator or mark such as `pytest.mark.skip`, `unittest.skip("why")` and `expectedFailure`. One that
    /// depends on something, such as the system, is not meant, nor one that wants a certain error.
    fn is_skip(&self, expr: &'a Expr) -> bool {
        let mark = map_callable(expr);
        let is_always = match original_name(&self.aliases, mark) {
            Some("skip" | "expectedFailure") => true,
            Some("xfail") => expr.as_call_expr().is_none_or(|call| {
                let option = |name| call.arguments.find_keyword(name);
                let is_strict = option("strict").is_some_and(|strict| !is_false(&strict.value));
                // `**options` may have one.
                let mut options = call.arguments.keywords.iter();
                let has_condition = !call.arguments.args.is_empty()
                    || options
                        .any(|option| matches!(option.arg.as_deref(), None | Some("condition")));
                let wants_error = is_strict && option("raises").is_some();
                !has_condition && !wants_error
            }),
            _ => false,
        };
        is_always && is_of_test_package(self.file, mark)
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
                    let mut reader = self.reader();
                    for mark in marks {
                        reader.visit_expr(mark);
                    }
                    let seen = reader.seen;
                    let around = self.found.around.entry(self.around.name.clone());
                    around.or_default().add(seen);
                }
                // Another one may have functions in it.
                let is_block = matches!(
                    stmt,
                    Stmt::If(_)
                        | Stmt::Try(_)
                        | Stmt::With(_)
                        | Stmt::For(_)
                        | Stmt::While(_)
                        | Stmt::Match(_)
                );
                if is_block {
                    self.rest(|reader| reader.statement(stmt));
                    walk_stmt(self, stmt);
                } else {
                    self.rest(|reader| {
                        reader.visit_stmt(stmt);
                        // Unlike in a function, other code can use the name.
                        for target in assigned(stmt).0 {
                            if let Expr::Name(name) = target {
                                reader.name(&*name.id);
                            }
                        }
                    });
                }
            }
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        self.rest(|reader| reader.visit_expr(expr));
    }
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

/// Whether a name leads to pytest or `unittest`. Much else is called `skip`, such as a method of a reader.
fn is_of_test_package(file: &FileContext, expr: &Expr) -> bool {
    file.full_names(expr).iter().any(|name| {
        let package = name.split('.').next();
        matches!(package, Some("pytest" | "_pytest" | "unittest"))
    })
}

/// Both sides of an assignment.
fn assigned(stmt: &Stmt) -> (&[Expr], Option<&Expr>) {
    match stmt {
        Stmt::Assign(assign) => (&assign.targets, Some(&assign.value)),
        Stmt::AnnAssign(assign) => (
            std::slice::from_ref(&assign.target),
            assign.value.as_deref(),
        ),
        _ => (&[], None),
    }
}

/// The marks in `pytestmark = pytest.mark.skip`, or in a list of them.
fn marks(stmt: &Stmt) -> &[Expr] {
    let (targets, value) = assigned(stmt);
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

/// Which names use each name.
type Users<'a> = HashMap<&'a str, Vec<&'a str>>;

/// The names in `found`, and those that use one of them, also through others.
fn with_users<'a>(mut found: Vec<&'a str>, users: &Users<'a>) -> HashSet<&'a str> {
    let mut all = HashSet::new();
    while let Some(name) = found.pop() {
        if all.insert(name) {
            found.extend(users.get(name).into_iter().flatten());
        }
    }
    all
}

/// The name that a file is imported by.
fn module_name(path: &str) -> &str {
    let path = path.strip_suffix(".py").unwrap_or(path);
    let path = path.strip_suffix("/__init__").unwrap_or(path);
    path.rsplit('/').next().unwrap_or(path)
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
        let before_change: BTreeMap<&str, Tested> = read(before)?.into_iter().collect();
        let now = read(now)?;
        let elsewhere = read(elsewhere)?;
        // By the last part of the name, since nothing says which function a call is about.
        let all = || {
            now.iter()
                .chain(&elsewhere)
                .map(|(path, file)| (*path, file))
        };
        let mut users = Users::new();
        for (name, helper) in all().flat_map(|(_, file)| file.helpers()) {
            for used in helper.names.keys() {
                users.entry(used).or_default().push(name);
            }
        }
        let asserting = all().flat_map(|(_, file)| file.helpers());
        let asserting = asserting.filter(|(_, helper)| {
            helper.asserts || helper.calls.iter().any(|used| may_check(used))
        });
        let asserting = with_users(asserting.map(|(name, _)| name).collect(), &users);
        let may_assert = |seen: &Seen| {
            seen.asserts || seen.uses(&asserting) || seen.calls.iter().any(|name| may_check(name))
        };
        let is_skipped = |test: &Test| match &test.skip {
            Skip::No => false,
            Skip::Yes => true,
            Skip::After(seen) => !may_assert(seen),
        };
        // Something new in a helper may check what the test did, and so may anything in a file that it imports.
        let mut new = Vec::new();
        for (path, file) in all() {
            let module = module_name(path);
            for used in file.parts.values().flat_map(|part| part.names.keys()) {
                users.entry(used).or_default().push(module);
            }
            let before = new.len();
            new.extend(file.new_since(before_change.get(path)));
            if new.len() > before {
                new.push(module);
            }
        }
        let new = with_users(new, &users);
        let is_touched = |path: &str, file: &Tested| {
            file.new_since(before_change.get(path)).next().is_some()
                || file.parts.values().any(|part| part.uses(&new))
        };
        // The fixtures of a folder.
        let touched_folders = all().filter_map(|(path, file)| {
            let folder = path.strip_suffix("conftest.py")?;
            is_touched(path, file).then_some(folder)
        });
        let touched_folders: Vec<&str> = touched_folders.collect();
        let mut found = Vec::new();
        for (item, (path, file)) in now.iter().enumerate() {
            let Some(older) = before_change.get(path) else {
                continue;
            };
            let is_touched = LazyCell::new(|| {
                touched_folders
                    .iter()
                    .any(|folder| path.starts_with(folder))
                    || is_touched(path, file)
            });
            // The classes, or the file, where something else asserts.
            let checked = file.around.iter().filter(|(_, seen)| may_assert(seen));
            let checked: HashSet<&str> = checked.map(|(name, _)| name.as_str()).collect();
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
                    *is_touched
                        || now.seen.adds_to(&before.seen)
                        || now.seen.uses(&new)
                        || may_assert(&now.seen)
                        || around.any(|name| checked.contains(name))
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
