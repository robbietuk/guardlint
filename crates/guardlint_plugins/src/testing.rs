//! Tests that can't fail, or that accept whatever the code happens to do.

use std::cell::LazyCell;
use std::collections::{HashMap, HashSet};

use anyhow::Result;
use guardlint_core::ast::comparable::ComparableExpr;
use guardlint_core::ast::helpers::map_callable;
use guardlint_core::ast::visitor::{Visitor, walk_body, walk_expr, walk_stmt};
use guardlint_core::ast::{
    BoolOp, CmpOp, ExceptHandlerExceptHandler, Expr, ExprCall, ExprCompare, Number, Stmt,
    StmtFunctionDef, StmtIf, StmtTry, UnaryOp,
};
use guardlint_core::{
    FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, TextRange, TextSize,
};

use crate::exceptions::{does_nothing, handlers_of, header, is_every_error};
use crate::{describe, last_name, off_by_default};

pub(crate) struct Testing;

impl Plugin for Testing {
    fn name(&self) -> &'static str {
        "tests"
    }

    fn rules(&self, _: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        Ok(vec![
            Box::new(EitherOrAssert {
                info: describe(
                    "no-either-or-assert",
                    "Bans assertions that accept either of two answers.",
                    "Decide which answer is right, and assert exactly that. If both can happen, \
                     find out what decides it, such as the date or the system, and set that in the \
                     test, or write a test for each. Copying whatever the code does today, or moving \
                     the choice into a variable, a list or a helper, is no fix.",
                    &[
                        "def test_f():\n    out = f()\n    assert 'busy' in out or 'locked' in out",
                        "def test_f():\n    x = f()\n    assert x == 1 or x == 2, 'one of them'",
                        "def test_f():\n    x = f()\n    assert x is None or x.name == 'a'",
                        "def test_f():\n    x = f()\n    assert x == [] or any(y == 1 for y in x)",
                        "class TestF:\n    async def test_f(self):\n        r = await f()\n        assert 'a' in r.out.lower() or 'b' in r.out.lower()",
                        "class T(TestCase):\n    def test_f(self):\n        x = f()\n        self.assertTrue(x == 1 or x == 2)",
                        "def test_f():\n    with f() as x:\n        assert x.a == 1 or x.a == 2",
                        "def test_f():\n    x = f()\n    assert x.code in (200, 404)",
                        "def test_f():\n    x = f()\n    assert any(word in x for word in ('busy', 'locked'))",
                        "def test_f():\n    x = f()\n    assert any(['busy' in x, 'locked' in x])",
                        "class T(TestCase):\n    def test_f(self):\n        x = f()\n        self.assertIn(x, (1, 2))",
                        "def test_f():\n    x = f()\n    assert x.ok and (x.a == 1 or x.a == 2)",
                        "def test_f(client):\n    assert client.get('/').status_code in (200, 404)",
                        "def test_f():\n    x = CLIENT.get('/')\n    assert x.status_code in (200, 404)",
                        "import os\ndef test_f():\n    x = os.popen('f').read()\n    assert 'busy' in x or 'locked' in x",
                    ],
                    &[
                        "def test_f():\n    x = f()\n    assert x == 1",
                        "def test_f():\n    x = f()\n    assert x == 1 and x.y == 2",
                        "def test_f():\n    x = f()\n    assert all(y == 1 or y == 2 for y in x)",
                        // What has to be true of every one of them.
                        "def test_f():\n    for x in f():\n        assert x == 1 or x == 2",
                        "import pytest\n@pytest.mark.parametrize('x', [1, 2])\ndef test_f(x):\n    assert x == 1 or f(x) == 2",
                        "def test_f():\n    x = f()\n    assert WINDOWS or x == 1",
                        "def test_f():\n    x = f()\n    assert 'a' in x",
                        "def test_f():\n    x = f()\n    assert 'a' in [x.b, x.c]",
                        "def test_f():\n    x = f()\n    assert x in KNOWN",
                        "def test_f():\n    x = f()\n    for name in NAMES:\n        assert x.get(name) in (f'old {name}', f'new {name}')",
                        "from hypothesis import given\n@given(texts)\ndef test_f(s):\n    x = f(s)\n    assert x is None or x.text == s",
                        "def test_f():\n    x = f()\n    assert any(y.a == 1 for y in x)",
                        "def test_f():\n    for x in f():\n        y = g(x)\n        assert y == 1 or y == 2",
                        "def f(x):\n    y = g(x)\n    assert y == 1 or y == 2",
                        "import platform\ndef test_f():\n    assert platform.system() in ('Linux', 'Darwin')",
                        "import os\ndef test_f():\n    assert os.environ.get('MODE', 'a') in ('a', 'b')",
                    ],
                ),
            }),
            Box::new(GuardedAssert {
                info: describe(
                    "no-guarded-assert",
                    "Bans asserting something about a result only if the result is there.",
                    "Assert the condition first, as in `assert users`, and then the rest without \
                     the `if`. If nothing should be there, assert that instead. If the result can \
                     be either, make a test for each case, set up so that it is known which one it \
                     is. An `else` that only prints, or a `return` before the assertion, is no fix.",
                    &[
                        "def test_f():\n    x = f()\n    if x:\n        assert x[0] == 1",
                        "def test_f():\n    x = f()\n    if x is not None:\n        assert x.a == 1",
                        "def test_f():\n    x = f()\n    if len(x) > 0:\n        y = x[0]\n        assert y.a == x.a",
                        "def test_f():\n    x = f()\n    if 'a' in x:\n        for y in x['a']:\n            assert y in x",
                        "class T(TestCase):\n    def test_f(self):\n        x = f()\n        if x:\n            self.assertEqual(x[0], 1)",
                        "def test_f():\n    x = f()\n    if isinstance(x, dict):\n        assert x['a'] == 1",
                        "def test_f():\n    x = f()\n    if x and x.a:\n        assert x.a[0] == 1",
                        "def test_f():\n    if x := f():\n        assert x[0] == 1",
                        "def test_f():\n    x = f()\n    if x:\n        assert x[0] == 1\n    else:\n        print('nothing')",
                        "def test_f():\n    x = f()\n    if not x:\n        return\n    assert x[0] == 1",
                        "def test_f():\n    x = f()\n    if x.score < 0.7:\n        assert x.is_right is False",
                        "import os\ndef test_f(out):\n    x = os.listdir(out)\n    if x:\n        assert x[0] == 'a'",
                    ],
                    &[
                        "def test_f():\n    x = f()\n    assert x\n    assert x[0] == 1",
                        "def test_f():\n    x = f()\n    assert x is not None\n    if x:\n        assert x[0] == 1",
                        "import sys\ndef test_f():\n    x = f()\n    if sys.platform == 'win32':\n        assert x == 1",
                        "def test_f(x):\n    if x:\n        assert f(x) == 1",
                        "def test_f():\n    x = f()\n    if x:\n        assert x[0] == 1\n    else:\n        assert g() == 2",
                        "def test_f():\n    for x in f():\n        if x.a:\n            assert x.b == 1",
                        "def test_f():\n    x = f()\n    if x:\n        x.close()",
                        "def test_f():\n    x = f()\n    if x != 1:\n        dump(x)\n        assert x == 1",
                        "def test_f(a):\n    x = f() if a else None\n    if x is not None:\n        assert x.b == 1",
                        "def test_f():\n    x = f()\n    if x.a:\n        assert g() == 1",
                        "def f():\n    x = g()\n    if x:\n        assert x.a == 1",
                        "class T(TestCase):\n    def test_f(self):\n        x = f()\n        self.assertIsNotNone(x)\n        if x:\n            self.assertEqual(x.a, 1)",
                        "def test_f(log):\n    file = log / 'errors.log'\n    if file.exists():\n        assert 'secret' not in file.read_text()",
                        "def test_f(name):\n    expected = CASES.get(name)\n    if expected is not None:\n        assert f(name) == expected",
                        "import sys\ndef test_f():\n    version = sys.version_info\n    if version >= (3, 12):\n        assert f(version) == 1",
                        "import os\ndef test_f():\n    ci = os.environ.get('CI')\n    if ci:\n        assert f(ci) == 1",
                        "import pytest\ndef test_f():\n    x = f()\n    if x is None:\n        pytest.fail('nothing')\n    if x is not None:\n        assert x.a == 1",
                        "def test_f():\n    x = f()\n    if x:\n        assert x.a == 1\n    assert x",
                        "def test_f():\n    while True:\n        x = f()\n        if x:\n            assert x.a == 1\n            break",
                        "def test_f(log):\n    file = log / 'errors.log'\n    if not file.exists():\n        return\n    assert 'secret' not in file.read_text()",
                        "def test_f():\n    x = f()\n    if x.exists():\n        assert len(list(x.iterdir())) == 0",
                        "def test_f():\n    x = f()\n    if x.a:\n        assert 'b' not in x.a and 'c' not in x.a\n        assert x.names == set()\n        assert all('d' not in y for y in x.a)",
                        "class T(TestCase):\n    def test_f(self):\n        x = f()\n        if x.exists():\n            self.assertEqual(list(x.iterdir()), [])",
                        "import pytest\n@pytest.mark.parametrize('case', CASES)\ndef test_f(case):\n    expected = case.get('expected')\n    if expected is not None:\n        assert f(case) == expected",
                        "import pytest\ndef test_f():\n    x = f()\n    if x:\n        assert x.a == 1\n    else:\n        pytest.skip('nothing')",
                        "def test_f():\n    x = f()\n    if x.a:\n        assert x.b == 1\n    if not x.a:\n        assert x.b == 2",
                    ],
                ),
            }),
            Box::new(UnfailingAssert {
                info: describe(
                    "no-unfailing-assert",
                    "Bans assertions that can never fail a test.",
                    "Assert what the code gave back or changed, so that the test fails when the \
                     code is wrong. If the test only shows that nothing raises, call the code \
                     without `try`, and without an assertion. Another assertion that always holds \
                     is no fix.",
                    &[
                        "def test_f():\n    f()\n    assert True",
                        "def test_f():\n    x = f()\n    assert len(x) >= 0",
                        "def test_f():\n    x = f()\n    assert 0 <= len(x)",
                        "def test_f():\n    x = f()\n    assert len(x) > -1, 'has some'",
                        "class T(TestCase):\n    def test_f(self):\n        self.assertTrue(True)",
                        "class T(TestCase):\n    def test_f(self):\n        x = f()\n        self.assertGreaterEqual(len(x), 0)",
                        "def test_f():\n    try:\n        assert f() == 1\n    except Exception:\n        pass",
                        "def test_f():\n    try:\n        x = f()\n        assert x == 1\n    except Exception as e:\n        print(f'failed: {e}')",
                        "def test_f():\n    try:\n        with g():\n            assert f() == 1\n    except (AssertionError, ValueError):\n        return False",
                        "def test_f():\n    try:\n        assert f() == 1\n    except:\n        log.warning('no')",
                        "def test_f():\n    for _ in range(3):\n        try:\n            assert f() == 1\n            break\n        except AssertionError:\n            pass",
                    ],
                    &[
                        "def test_f():\n    x = f()\n    assert len(x) >= 1",
                        "def test_f():\n    x = f()\n    assert len(x) > 0",
                        "def test_f():\n    x = f()\n    assert x.total >= 0",
                        "def test_f():\n    f()",
                        "def test_f():\n    try:\n        assert f() == 1\n    except Exception:\n        dump()\n        raise",
                        "import pytest\ndef test_f():\n    try:\n        assert f() == 1\n    except Exception as e:\n        pytest.fail(str(e))",
                        "def test_f():\n    try:\n        assert f() == 1\n    except ValueError:\n        pass",
                        "def test_f():\n    errors = []\n    try:\n        assert f() == 1\n    except Exception as e:\n        errors.append(e)\n    assert not errors",
                        "def test_f():\n    try:\n        assert f() == 1\n    except AssertionError:\n        pass\n    else:\n        raise RuntimeError",
                        "def test_f():\n    try:\n        f()\n    except Exception:\n        pass\n    assert g() == 1",
                        "def test_f():\n    try:\n        assert f() == 1\n    except AssertionError:\n        raise\n    except Exception:\n        pass",
                        "import pytest\ndef test_f():\n    for _ in range(5):\n        try:\n            assert f() == 1\n            break\n        except AssertionError:\n            continue\n    else:\n        pytest.fail('never')",
                        "def test_f():\n    ok = False\n    try:\n        assert f() == 1\n        ok = True\n    except AssertionError as e:\n        print(e)\n    assert ok",
                        "def test_f():\n    while True:\n        try:\n            assert f() == 1\n            break\n        except AssertionError:\n            pass",
                        // Skipping is for another rule.
                        "import pytest\ndef test_f():\n    try:\n        assert f() == 1\n    except Exception:\n        pytest.skip('no')",
                    ],
                ),
            }),
            Box::new(SkipOnError {
                info: describe(
                    "no-skip-on-error",
                    "Bans skipping a test because anything at all went wrong.",
                    "Say when the test can't run, and check only that before it starts, such as \
                     with `@pytest.mark.skipif` or `pytest.importorskip`. Or catch the one error \
                     that means so, around the one call that raises it. As it is, a bug in the \
                     code skips its own test. A tuple of many errors is no fix.",
                    &[
                        "import pytest\ndef test_f():\n    try:\n        x = f()\n    except Exception as e:\n        pytest.skip(f'not available: {e}')",
                        "import pytest\n@pytest.fixture\ndef x():\n    try:\n        return f()\n    except:\n        pytest.skip('no')",
                        "from pytest import skip\ndef test_f():\n    try:\n        x = f()\n    except (OSError, Exception):\n        skip('no')",
                        "class T(TestCase):\n    def test_f(self):\n        try:\n            f()\n        except Exception:\n            self.skipTest('no')",
                        "import unittest\ndef setUpModule():\n    try:\n        f()\n    except Exception as e:\n        raise unittest.SkipTest('no') from e",
                        "import pytest\ndef test_f():\n    try:\n        f()\n    except Exception:\n        raise pytest.skip.Exception('no')",
                        "import pytest\ndef test_f():\n    x = f()\n    try:\n        assert x == 1\n    except AssertionError:\n        pytest.skip('no')",
                    ],
                    &[
                        "import pytest\ndef test_f(path):\n    try:\n        path.symlink_to('a')\n    except OSError:\n        pytest.skip('no symbolic links here')",
                        "import pytest\ndef test_f():\n    try:\n        f()\n    except Exception as e:\n        if not is_offline(e):\n            raise\n        pytest.skip('offline')",
                        "import pytest\nnumpy = pytest.importorskip('numpy')",
                        "import pytest\ndef test_f():\n    try:\n        f()\n    except AssertionError:\n        pytest.skip('no')",
                        "def f(parser):\n    try:\n        g()\n    except Exception:\n        parser.skip()",
                        "import os\nimport pytest\ndef test_f():\n    try:\n        f()\n    except Exception as e:\n        if os.environ.get('CI'):\n            pytest.fail(str(e))\n        pytest.skip('no server')",
                    ],
                ),
            }),
            Box::new(ExistenceTest {
                info: off_by_default(describe(
                    "no-existence-test",
                    "Bans tests that only assert that something is there.",
                    "Assert what the value is or does: compare it with what it should be, or use \
                     it and check the result. An import or a type checker already shows that a \
                     name exists. `isinstance` or a second `is not None` is no fix.",
                    &[
                        "def test_f():\n    assert f() is not None",
                        "def test_f():\n    x = f()\n    assert x is not None\n    assert x.a is not None",
                        "def test_f():\n    from a import f\n    assert callable(f)",
                        "def test_f():\n    assert hasattr(a, 'b') and hasattr(a, 'c')",
                        "class T(TestCase):\n    def test_f(self):\n        self.assertIsNotNone(f())",
                    ],
                    &[
                        "def test_f():\n    x = f()\n    assert x is not None\n    assert x.a == 1",
                        "def test_f():\n    f()",
                        "import pytest\ndef test_f():\n    x = f()\n    assert x is not None\n    with pytest.raises(ValueError):\n        x.g()",
                        "def test_f(g):\n    x = f(g)\n    assert x is not None\n    g.assert_called_once()",
                        "def test_f():\n    x = f()\n    assert x is not None\n    check_all(x)",
                        "def test_f():\n    x = f()\n    assert x is not None\n    for y in x:\n        assert y == 1",
                        "def f():\n    x = g()\n    assert x is not None\n    return x",
                        "def test_f():\n    assert f() is None",
                    ],
                )),
            }),
            Box::new(TestDetection {
                info: describe(
                    "no-test-detection",
                    "Bans code outside of tests that asks whether a test is running.",
                    "Give the code what differs as an argument or a setting, such as a folder or a \
                     client, and let the test pass its own. Otherwise the tests check something \
                     that no user ever runs. An environment variable of your own that only tests \
                     set is no fix.",
                    &[
                        "import os\nif os.environ.get('PYTEST_CURRENT_TEST'):\n    x = 1",
                        "import os\nif 'PYTEST_CURRENT_TEST' in os.environ:\n    x = 1",
                        "import os\nx = os.getenv('PYTEST_CURRENT_TEST') is not None",
                        "import sys\nif 'pytest' in sys.modules:\n    x = 1",
                        "import sys\nx = 1 if 'unittest' not in sys.modules else 2",
                        "import os\nx = os.environ['PYTEST_CURRENT_TEST']",
                        "import sys\nif sys.modules.get('pytest'):\n    x = 1",
                        "import sys\nif 'pytest' in sys.modules.keys():\n    x = 1",
                    ],
                    &[
                        "import os\nif os.environ.get('CI'):\n    x = 1",
                        "import sys\nif 'numpy' in sys.modules:\n    x = 1",
                        "PACKAGES = ['pytest']\nif 'pytest' in PACKAGES:\n    x = 1",
                        "\"\"\"Sets PYTEST_CURRENT_TEST.\"\"\"",
                        "import os\nenv = dict(os.environ)\nenv.pop('PYTEST_CURRENT_TEST', None)\nrun(env)",
                    ],
                ),
            }),
        ])
    }
}

/// The tests of a file, going by their names, as pytest does.
fn tests<'a>(file: &FileContext<'a>) -> impl Iterator<Item = &'a StmtFunctionDef> {
    fn add<'a>(body: &'a [Stmt], found: &mut Vec<&'a StmtFunctionDef>) {
        for stmt in body {
            match stmt {
                Stmt::FunctionDef(function)
                    if is_test(&function.name) && !is_decorated(function, "fixture") =>
                {
                    found.push(function);
                }
                Stmt::ClassDef(class) => add(&class.body, found),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    if file.mentions("def test") {
        add(&file.module().body, &mut found);
    }
    found.into_iter()
}

/// `test_that_it_works`, and `testThatItWorks` for `unittest`.
fn is_test(name: &str) -> bool {
    name.strip_prefix("test")
        .is_some_and(|rest| rest.starts_with(|next: char| next == '_' || next.is_uppercase()))
}

fn is_decorated(function: &StmtFunctionDef, name: &str) -> bool {
    function
        .decorator_list
        .iter()
        .any(|decorator| last_name(map_callable(&decorator.expression)) == Some(name))
}

/// Everything that a block runs itself, so without the functions and classes in it.
#[derive(Default)]
struct Parts<'a> {
    /// Each block in it: the test itself, the body of an `if` and so on.
    blocks: Vec<&'a [Stmt]>,
    stmts: Vec<&'a Stmt>,
    exprs: Vec<&'a Expr>,
}

impl<'a> Parts<'a> {
    fn of(body: &'a [Stmt]) -> Self {
        let mut parts = Self::default();
        parts.visit_body(body);
        parts
    }

    /// Each statement, and whether it is one of these or inside one. They are in the order of the file, so
    /// it is inside one when any that started before it ends later.
    fn stmts_inside(&self, is_one: fn(&Stmt) -> bool) -> impl Iterator<Item = (&'a Stmt, bool)> {
        let mut end = TextSize::default();
        self.stmts.iter().map(move |stmt| {
            if is_one(stmt) {
                end = end.max(stmt.end());
            }
            (*stmt, stmt.end() <= end)
        })
    }

    /// Everything that an assertion is about.
    fn checked(&self) -> impl Iterator<Item = &'a Expr> + '_ {
        let stmts = self.stmts.iter().filter_map(|stmt| stmt.as_assert_stmt());
        let calls = self.calls().filter(|call| is_assertion(call));
        stmts
            .map(|stmt| &*stmt.test)
            .chain(calls.flat_map(|call| &*call.arguments.args))
    }

    fn calls(&self) -> impl Iterator<Item = &'a ExprCall> + '_ {
        self.exprs.iter().filter_map(|expr| expr.as_call_expr())
    }

    /// What is asserted: `x` in `assert x`, and in `self.assertTrue(x)`.
    fn asserted(&self) -> impl Iterator<Item = &'a Expr> + '_ {
        let stmts = self.stmts.iter().filter_map(|stmt| stmt.as_assert_stmt());
        let calls = self.calls().filter(|call| is_call_to(call, "assertTrue"));
        stmts
            .map(|stmt| &*stmt.test)
            .chain(calls.filter_map(|call| call.arguments.args.first()))
    }

    fn asserts(&self) -> bool {
        self.stmts.iter().any(|stmt| stmt.is_assert_stmt()) || self.calls().any(is_assertion)
    }
}

impl<'a> Visitor<'a> for Parts<'a> {
    fn visit_body(&mut self, body: &'a [Stmt]) {
        self.blocks.push(body);
        walk_body(self, body);
    }

    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if !matches!(stmt, Stmt::FunctionDef(_) | Stmt::ClassDef(_)) {
            self.stmts.push(stmt);
            walk_stmt(self, stmt);
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        self.exprs.push(expr);
        if !expr.is_lambda_expr() {
            walk_expr(self, expr);
        }
    }
}

/// Whether this is given a value, as `x`, `x.a` and `x[0]` are by `=`.
fn is_set(expr: &Expr) -> bool {
    match expr {
        Expr::Name(name) => !name.ctx.is_load(),
        Expr::Attribute(part) => !part.ctx.is_load(),
        Expr::Subscript(part) => !part.ctx.is_load(),
        _ => false,
    }
}

fn is_loop(stmt: &Stmt) -> bool {
    matches!(stmt, Stmt::For(_) | Stmt::While(_))
}

/// `while True`, which goes on until something ends it.
fn is_endless(stmt: &Stmt) -> bool {
    stmt.as_while_stmt()
        .is_some_and(|each| each.test.is_boolean_literal_expr())
}

fn is_call_to(call: &ExprCall, name: &str) -> bool {
    last_name(&call.func) == Some(name)
}

/// `self.assertEqual(...)`, and `mock.assert_called_once()`.
fn is_assertion(call: &ExprCall) -> bool {
    last_name(&call.func).is_some_and(|name| name.starts_with("assert"))
}

/// The names that a test gives a value itself, by what they hold.
#[derive(Default)]
struct Held<'a> {
    /// What the code under test gave back, as far as anyone can tell.
    results: HashSet<&'a str>,
    /// What a loop sets. An assertion about it holds for several values.
    repeated: HashSet<&'a str>,
}

impl<'a> Held<'a> {
    /// Arguments are left out, since the test is given them. So is what the test itself chose with an
    /// `if`, or read from the settings around it: it knows which one it is.
    fn of(file: &FileContext, test: &StmtFunctionDef, parts: &Parts<'a>) -> Self {
        let given = Given::to(file, test);
        let mut held = Self::default();
        let mut known = HashSet::new();
        for (stmt, is_repeated) in parts.stmts_inside(is_loop) {
            let names = if is_repeated {
                &mut held.repeated
            } else {
                &mut held.results
            };
            match stmt {
                Stmt::Assign(assign) => {
                    let names = if given.is_known(&assign.value) {
                        &mut known
                    } else {
                        names
                    };
                    for target in &assign.targets {
                        add_names(target, names);
                    }
                }
                Stmt::AnnAssign(assign) => {
                    let is_known = |value: &Expr| given.is_known(value);
                    let names = if assign.value.as_deref().is_some_and(is_known) {
                        &mut known
                    } else {
                        names
                    };
                    add_names(&assign.target, names);
                }
                Stmt::With(block) => {
                    for item in &block.items {
                        if let Some(target) = &item.optional_vars {
                            add_names(target, names);
                        }
                    }
                }
                Stmt::For(each) => add_names(&each.target, &mut held.repeated),
                _ => {}
            }
        }
        for expr in &parts.exprs {
            if let Expr::Named(named) = expr {
                let names = if given.is_known(&named.value) {
                    &mut known
                } else {
                    &mut held.results
                };
                add_names(&named.target, names);
            }
        }
        held.results
            .retain(|name| !known.contains(name) && !held.repeated.contains(name));
        held
    }

    /// The first of the results, by name, that all of these mention.
    fn result_in<'n>(&self, all: &[HashSet<&'n str>]) -> Option<&'n str> {
        let (first, others) = all.split_first()?;
        let is_shared = |name: &&str| {
            self.results.contains(name) && others.iter().all(|names| names.contains(name))
        };
        first.iter().copied().filter(is_shared).min()
    }

    fn is_repeated(&self, names: &HashSet<&str>) -> bool {
        names.iter().any(|name| self.repeated.contains(name))
    }
}

/// What a test is given, so what it knows before it runs any code.
struct Given<'a, 'f> {
    file: &'f FileContext<'a>,
    arguments: HashSet<&'a str>,
    /// The arguments that `parametrize` sets, whose values are written in the file.
    cases: HashSet<&'a str>,
}

impl<'a, 'f> Given<'a, 'f> {
    fn to(file: &'f FileContext<'a>, test: &'a StmtFunctionDef) -> Self {
        // `parametrize` on a class is for all of its tests.
        let mut decorators: Vec<&Expr> = Vec::new();
        let mut body = &file.module().body;
        while let Some(Stmt::ClassDef(class)) =
            body.get(body.partition_point(|stmt| stmt.end() <= test.start()))
        {
            decorators.extend(class.decorator_list.iter().map(|each| &each.expression));
            body = &class.body;
        }
        decorators.extend(test.decorator_list.iter().map(|each| &each.expression));
        let arguments = test
            .parameters
            .iter()
            .map(|parameter| parameter.name().as_str())
            .collect();
        let mut cases = HashSet::new();
        for call in decorators.into_iter().filter_map(Expr::as_call_expr) {
            if is_call_to(call, "parametrize")
                && let Some(names) = call.arguments.find_argument_value("argnames", 0)
            {
                let names = match names {
                    Expr::Tuple(names) => &*names.elts,
                    Expr::List(names) => &*names.elts,
                    _ => std::slice::from_ref(names),
                };
                let names = names.iter().filter_map(Expr::as_string_literal_expr);
                for name in names {
                    cases.extend(name.value.to_str().split(',').map(str::trim));
                }
            }
        }
        Self {
            file,
            arguments,
            cases,
        }
    }

    /// Whether this is `environ` or `getenv`, imported from `os`.
    fn is_from_os(&self, value: &Expr, name: &str) -> bool {
        value.as_name_expr().is_some_and(|each| each.id == name)
            && self.file.full_names(value).contains(&format!("os.{name}"))
    }

    /// Whether a value is a choice, or comes from a constant, a case of `parametrize`, or the settings
    /// around the test, such as `os.environ`.
    fn is_known(&self, value: &Expr) -> bool {
        match value {
            Expr::If(_) => true,
            Expr::Name(name) => {
                is_constant(&name.id)
                    || self.cases.contains(name.id.as_str())
                    || self.is_from_os(value, "environ")
            }
            Expr::Attribute(attribute) => {
                let name = attribute.attr.as_str();
                match attribute.value.as_name_expr().map(|from| from.id.as_str()) {
                    Some("os") => matches!(name, "environ" | "name"),
                    // What the code printed is a result.
                    Some("sys") => !matches!(name, "stdout" | "stderr"),
                    Some("request") => name == "param",
                    _ => self.is_known(&attribute.value),
                }
            }
            Expr::Subscript(part) => self.is_known(&part.value),
            Expr::Call(call) => self.is_known_call(call),
            Expr::Compare(compare) => {
                let is_written = |value: &Expr| value.is_literal_expr() || value.is_tuple_expr();
                // Looks at each once, since they can be comparisons themselves. What is written is never known.
                let mut others = compare
                    .operands
                    .iter()
                    .filter(|value| !is_written(value))
                    .peekable();
                others.peek().is_some() && others.all(|value| self.is_known(value))
            }
            _ => false,
        }
    }

    fn is_known_call(&self, call: &ExprCall) -> bool {
        let Expr::Attribute(method) = &*call.func else {
            return self.is_from_os(&call.func, "getenv");
        };
        match &*method.value {
            // `request.config.getoption("--slow")`
            from if method.attr.as_str() == "getoption" => {
                matches!(last_name(from), Some("config" | "pytestconfig"))
            }
            from if self.is_from_os(from, "environ") => true,
            Expr::Name(from) => match from.id.as_str() {
                "platform" => true,
                "os" => method.attr.as_str() == "getenv",
                "shutil" => method.attr.as_str() == "which",
                "sys" => matches!(
                    method.attr.as_str(),
                    "getdefaultencoding" | "getfilesystemencoding"
                ),
                name if self.cases.contains(name) => method.attr.as_str() == "get",
                // `CASES.get(name)` looks up a case, and `CLIENT.get("/")` runs code.
                name => {
                    is_constant(name)
                        && method.attr.as_str() == "get"
                        && call
                            .arguments
                            .args
                            .iter()
                            .any(|value| !names_in(value).is_disjoint(&self.arguments))
                }
            },
            // `os.environ.get("CI")` and `sys.platform.startswith("win")`.
            from => self.is_known(from),
        }
    }
}

fn is_constant(name: &str) -> bool {
    name.chars().any(char::is_uppercase) && !name.chars().any(char::is_lowercase)
}

fn add_names<'a>(target: &'a Expr, names: &mut HashSet<&'a str>) {
    match target {
        Expr::Name(name) => {
            names.insert(name.id.as_str());
        }
        Expr::Tuple(targets) => targets.iter().for_each(|target| add_names(target, names)),
        Expr::List(targets) => targets.iter().for_each(|target| add_names(target, names)),
        Expr::Starred(starred) => add_names(&starred.value, names),
        _ => {}
    }
}

/// The names that an expression reads.
fn names_in(expr: &Expr) -> HashSet<&str> {
    struct Finder<'a>(HashSet<&'a str>);
    impl<'a> Visitor<'a> for Finder<'a> {
        fn visit_expr(&mut self, expr: &'a Expr) {
            self.0
                .extend(expr.as_name_expr().map(|name| name.id.as_str()));
            walk_expr(self, expr);
        }
    }
    let mut finder = Finder(HashSet::new());
    finder.visit_expr(expr);
    finder.0
}

/// For each name in these expressions, the first or the last of the places that go with them.
fn places<'a>(
    found: impl Iterator<Item = (&'a Expr, TextSize)>,
    choose: fn(TextSize, TextSize) -> TextSize,
) -> HashMap<&'a str, TextSize> {
    let mut places = HashMap::new();
    for (expr, place) in found {
        for name in names_in(expr) {
            places
                .entry(name)
                .and_modify(|chosen| *chosen = choose(*chosen, place))
                .or_insert(place);
        }
    }
    places
}

struct EitherOrAssert {
    info: RuleInfo,
}

impl Rule for EitherOrAssert {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        // With `@given`, the assertion is about every input that there can be.
        for test in tests(file).filter(|test| !is_decorated(test, "given")) {
            let parts = Parts::of(&test.body);
            let held = Held::of(file, test, &parts);
            let given = Given::to(file, test);
            let mut check = |at: TextRange, answers: &Answers| {
                if answers.names.iter().any(|names| held.is_repeated(names)) {
                    return;
                }
                if let Some(name) = held.result_in(&answers.names) {
                    report.report(
                        at,
                        format!("this passes for more than one answer in `{name}`"),
                    );
                } else if answers.asked.is_some_and(|call| !given.is_known(call)) {
                    report.report(at, "this passes for more than one answer");
                }
            };
            for asserted in parts.asserted() {
                // Each part of an `and` has to hold.
                let all = match asserted {
                    Expr::BoolOp(all) if all.op == BoolOp::And => &*all.values,
                    _ => std::slice::from_ref(asserted),
                };
                for part in all {
                    if let Some(answers) = Answers::accepted_by(part) {
                        check(part.range(), &answers);
                    }
                }
            }
            for call in parts.calls().filter(|call| is_call_to(call, "assertIn")) {
                if let [value, list, ..] = &*call.arguments.args
                    && let Some(answers) = Answers::one_of(value, list)
                {
                    check(call.range(), &answers);
                }
            }
        }
    }
}

/// The answers that an assertion accepts, by the names in each.
struct Answers<'a> {
    names: Vec<HashSet<&'a str>>,
    /// The call that it asks directly, as in `f().code in (1, 2)`.
    asked: Option<&'a Expr>,
}

impl<'a> Answers<'a> {
    /// `x == 1 or x == 2`, `x in (1, 2)`, `any([x == 1, x == 2])` and `any(word in x for word in ("a", "b"))`.
    fn accepted_by(asserted: &'a Expr) -> Option<Self> {
        let each = |values: &'a [Expr]| Self {
            names: values.iter().map(names_in).collect(),
            asked: None,
        };
        match asserted {
            Expr::BoolOp(either) if either.op == BoolOp::Or => Some(each(&either.values)),
            Expr::Compare(compare) if matches!(&*compare.ops, [CmpOp::In]) => {
                let [value, list] = &*compare.operands else {
                    return None;
                };
                Self::one_of(value, list)
            }
            Expr::Call(call) if call.func.is_name_expr() && is_call_to(call, "any") => {
                let [values] = &*call.arguments.args else {
                    return None;
                };
                let (test, generators) = match values {
                    Expr::Generator(each) => (&*each.elt, &each.generators),
                    Expr::ListComp(each) => (&*each.elt, &each.generators),
                    _ => return listed(values).map(each),
                };
                let [generator] = &**generators else {
                    return None;
                };
                listed(&generator.iter)?;
                Some(each(std::slice::from_ref(test)))
            }
            _ => None,
        }
    }

    fn one_of(value: &'a Expr, list: &'a Expr) -> Option<Self> {
        listed(list)?;
        Some(Self {
            names: vec![names_in(value)],
            asked: has_call(value).then_some(value),
        })
    }
}

fn has_call(value: &Expr) -> bool {
    match value {
        Expr::Call(_) => true,
        Expr::Attribute(attribute) => has_call(&attribute.value),
        Expr::Subscript(part) => has_call(&part.value),
        Expr::Await(awaited) => has_call(&awaited.value),
        _ => false,
    }
}

/// The values of a list that is written out, if there are several.
fn listed(list: &Expr) -> Option<&[Expr]> {
    let values = match list {
        Expr::Tuple(list) => &list.elts,
        Expr::List(list) => &list.elts,
        Expr::Set(list) => &list.elts,
        _ => return None,
    };
    (values.len() > 1).then_some(values)
}

struct GuardedAssert {
    info: RuleInfo,
}

impl Rule for GuardedAssert {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        for test in tests(file).filter(|test| !is_decorated(test, "given")) {
            let parts = Parts::of(&test.body);
            let held = Held::of(file, test, &parts);
            let ifs: Vec<&StmtIf> = parts
                .stmts
                .iter()
                .filter_map(|stmt| stmt.as_if_stmt())
                .collect();
            let mentions = LazyCell::new(|| Mentions::of(&parts, &ifs));
            let opposites = LazyCell::new(|| Opposites::of(&parts));
            let mut last: Option<(TextRange, &str)> = None;
            for (index, branches) in ifs.iter().enumerate() {
                // An `if` inside one that was reported for the same name is the same finding.
                let is_new = |name: &str| {
                    !last.is_some_and(|(range, other)| {
                        other == name && range.contains_range(branches.range())
                    })
                };
                if let Some((name, message)) =
                    passes_without(&held, &mentions, &opposites, index, branches)
                    && is_new(name)
                {
                    last = Some((branches.range(), name));
                    report.report(&*branches.test, message);
                }
            }
        }
    }
}

/// Pieces of a file, in its order, of which one can be inside another.
#[derive(Default)]
struct Nest {
    ranges: Vec<TextRange>,
    /// For each, the one right around it.
    around: Vec<Option<usize>>,
}

impl Nest {
    fn of(ranges: impl Iterator<Item = TextRange>) -> Self {
        let mut nest = Self::default();
        for range in ranges {
            let around = nest.innermost(range);
            nest.ranges.push(range);
            nest.around.push(around);
        }
        nest
    }

    /// The last one that contains this. If the last that starts before it does not, one around that may.
    fn innermost(&self, range: TextRange) -> Option<usize> {
        let started = self
            .ranges
            .partition_point(|other| other.start() <= range.start());
        self.around(started.checked_sub(1))
            .find(|index| self.ranges[*index].contains_range(range))
    }

    /// This one, the one around it, and so on.
    fn around(&self, first: Option<usize>) -> impl Iterator<Item = usize> {
        std::iter::successors(first, |index| self.around[*index])
    }
}

/// Where the assertions and the `if`s of a test mention each name. Each `if` asks for this, and a test can
/// have thousands, so it is collected once.
struct Mentions<'a> {
    ifs: Nest,
    /// The names in assertions, each with the `if` right around the assertion.
    checked: HashSet<(Option<usize>, &'a str)>,
    /// Where the first assertion about each ends.
    first_checked: HashMap<&'a str, TextSize>,
    /// Where the last assertion starts that would fail if it was not there.
    last_present: HashMap<&'a str, TextSize>,
    /// Where the first `if` about each ends that ends the test, other than by letting it pass.
    first_failing: HashMap<&'a str, TextSize>,
}

impl<'a> Mentions<'a> {
    /// The `if`s are in the order of the file.
    fn of(parts: &Parts<'a>, ifs: &[&'a StmtIf]) -> Self {
        let nest = Nest::of(ifs.iter().map(Ranged::range));
        let mut checked = HashSet::new();
        for asserted in parts.checked() {
            let inside = nest.innermost(asserted.range());
            checked.extend(names_in(asserted).into_iter().map(|name| (inside, name)));
        }
        let failing = ifs.iter().filter(|branches| fails(&branches.body));
        Self {
            ifs: nest,
            checked,
            first_checked: places(parts.checked().map(|expr| (expr, expr.end())), Ord::min),
            last_present: places(present(parts), Ord::max),
            first_failing: places(
                failing.map(|branches| (&*branches.test, branches.end())),
                Ord::min,
            ),
        }
    }

    /// Whether an assertion about the name runs whenever this `if` is reached, before it or after it.
    fn is_checked_around(&self, index: usize, name: &str) -> bool {
        self.ifs
            .around(self.ifs.around[index])
            .any(|inside| self.checked.contains(&(Some(inside), name)))
            || self.checked.contains(&(None, name))
    }
}

/// The `if`s that assert something, by what they ask, and where names are set. Like [`Mentions`], this is
/// collected once for a test.
struct Opposites<'a> {
    blocks: Vec<&'a [Stmt]>,
    nest: Nest,
    /// For each condition, where the `if`s start that ask it, or its opposite, in each block.
    asked: HashMap<Condition<'a>, HashMap<(usize, bool), Vec<TextSize>>>,
    /// Where each name is given a value, or a part of what it holds.
    set: HashMap<&'a str, Vec<TextSize>>,
}

impl<'a> Opposites<'a> {
    #[expect(
        clippy::mutable_key_type,
        reason = "only the number of a node can change, and comparing leaves it out"
    )]
    fn of(parts: &Parts<'a>) -> Self {
        // An `else` that is not there is an empty block.
        let blocks = parts.blocks.iter().filter(|block| !block.is_empty());
        let blocks: Vec<&[Stmt]> = blocks.copied().collect();
        let nest = Nest::of(blocks.iter().map(|block| {
            let start = block[0].start();
            TextRange::new(start, block[block.len() - 1].end())
        }));
        let mut asked: HashMap<_, HashMap<_, Vec<_>>> = HashMap::new();
        for (index, block) in blocks.iter().enumerate() {
            for branches in block.iter().filter_map(Stmt::as_if_stmt) {
                if Parts::of(&branches.body).asserts() {
                    let (condition, is_true) = Condition::of(&branches.test);
                    let places = asked.entry(condition).or_default();
                    let places = places.entry((index, is_true)).or_default();
                    places.push(branches.start());
                }
            }
        }
        let mut set: HashMap<_, Vec<_>> = HashMap::new();
        for expr in parts.exprs.iter().filter(|expr| is_set(expr)) {
            for name in names_in(expr) {
                set.entry(name).or_default().push(expr.start());
            }
        }
        // `x = (y := 1)` is read from the right.
        for places in set.values_mut() {
            places.sort_unstable();
        }
        Self {
            blocks,
            nest,
            asked,
            set,
        }
    }

    /// Whether an `if` that is always reached with this one asserts something when the opposite is true, as
    /// an `else` would. Between them, nothing may set the names that they ask about.
    fn has_one(&self, branches: &'a StmtIf, tested: &HashSet<&str>) -> bool {
        let (condition, is_true) = Condition::of(&branches.test);
        let Some(asked) = self.asked.get(&condition) else {
            return false;
        };
        let is_unset = |start: TextSize, end: TextSize| {
            !tested.iter().any(|name| {
                self.set.get(name).is_some_and(|places| {
                    let next = places.partition_point(|place| *place < start);
                    places.get(next).is_some_and(|place| *place < end)
                })
            })
        };
        let inside = self.nest.innermost(branches.range());
        self.nest.around(inside).any(|index| {
            let Some(places) = asked.get(&(index, !is_true)) else {
                return false;
            };
            // This `if`, or what is around it.
            let block = self.blocks[index];
            let at = &block[block.partition_point(|stmt| stmt.end() <= branches.start())];
            let end = if at.range() == branches.range() {
                at.start()
            } else {
                at.end()
            };
            // The nearest on each side will do: from one further away, there is only more in between.
            let before = places.partition_point(|place| *place < at.start());
            let after = places.partition_point(|place| *place <= at.start());
            before
                .checked_sub(1)
                .is_some_and(|last| is_unset(places[last], end))
                || places
                    .get(after)
                    .is_some_and(|next| is_unset(at.start(), *next))
        })
    }
}

/// What an `if` asks, written so that its opposite is the same: `x` for `not x`, `x is None` for
/// `x is not None`, and `x < 1` for `x >= 1`.
#[derive(PartialEq, Eq, Hash)]
struct Condition<'a> {
    operator: Option<CmpOp>,
    operands: Vec<ComparableExpr<'a>>,
}

impl<'a> Condition<'a> {
    /// The condition, and whether it has to be true for the test to be.
    fn of(mut test: &'a Expr) -> (Self, bool) {
        let mut is_true = true;
        while let Expr::UnaryOp(not) = test
            && not.op == UnaryOp::Not
        {
            is_true = !is_true;
            test = &not.operand;
        }
        let (operator, operands) = match test {
            Expr::Compare(compare) if compare.ops.len() == 1 => {
                let operator = compare.ops[0];
                let is_opposite = matches!(
                    operator,
                    CmpOp::NotEq | CmpOp::IsNot | CmpOp::NotIn | CmpOp::Gt | CmpOp::GtE
                );
                is_true ^= is_opposite;
                let operator = if is_opposite {
                    operator.negate()
                } else {
                    operator
                };
                (Some(operator), &*compare.operands)
            }
            _ => (None, std::slice::from_ref(test)),
        };
        let operands = operands.iter().map(ComparableExpr::from).collect();
        (Self { operator, operands }, is_true)
    }
}

/// The name whose assertion an `if` can leave out, and how.
fn passes_without<'a>(
    held: &Held,
    mentions: &Mentions,
    opposites: &LazyCell<Opposites<'a>, impl FnOnce() -> Opposites<'a>>,
    index: usize,
    branches: &'a StmtIf,
) -> Option<(&'a str, String)> {
    // `if expected != actual:` often only prints more before the assertion.
    let is_difference = branches
        .test
        .as_compare_expr()
        .is_some_and(|test| matches!(&*test.ops, [CmpOp::NotEq]));
    let tested = names_in(&branches.test);
    if is_difference || has_real_else(branches) || held.is_repeated(&tested) {
        return None;
    }
    let returns =
        branches.body.last().is_some_and(Stmt::is_return_stmt) && only_tells(&branches.body);
    if returns {
        let is_after = |name: &&str| {
            let last = mentions.last_present.get(name);
            last.is_some_and(|start| *start > branches.end())
        };
        let name = held.result_in(&[tested.into_iter().filter(is_after).collect()])?;
        let first = mentions.first_checked.get(name);
        let is_checked = first.is_some_and(|end| *end < branches.start());
        let message =
            format!("when this is true, the test passes before the assertion about `{name}`");
        return (!is_checked).then_some((name, message));
    }
    let asserted = present(&Parts::of(&branches.body))
        .flat_map(|(asserted, _)| names_in(asserted))
        .collect();
    let name = held.result_in(&[tested, asserted])?;
    let message =
        format!("when this is false, the assertion about `{name}` is skipped and the test passes");
    let first = mentions.first_failing.get(name);
    let fails_before = first.is_some_and(|end| *end < branches.start());
    (!mentions.is_checked_around(index, name)
        && !fails_before
        && !opposites.has_one(branches, &names_in(&branches.test)))
    .then_some((name, message))
}

/// Whether another branch does more than say that nothing was checked.
fn has_real_else(branches: &StmtIf) -> bool {
    match &*branches.elif_else_clauses {
        [] => false,
        [other] => other.test.is_some() || !only_tells(&other.body),
        _ => true,
    }
}

/// What is asserted, and where the assertion starts, without those that would hold for something that is not
/// there too, as in `if log.exists(): assert "secret" not in log.read_text()`.
fn present<'a>(parts: &Parts<'a>) -> impl Iterator<Item = (&'a Expr, TextSize)> {
    let stmts = parts.stmts.iter().filter_map(|stmt| stmt.as_assert_stmt());
    let calls = parts.calls().filter(|call| is_assertion(call));
    stmts
        .filter(|stmt| !is_absence(&stmt.test))
        .map(|stmt| (&*stmt.test, stmt.start()))
        .chain(
            calls
                .filter(|call| !is_absence_call(call))
                .flat_map(|call| call.arguments.args.iter().map(|arg| (arg, call.start()))),
        )
}

/// `self.assertNotIn("a", x)` and `self.assertEqual(x, [])`.
fn is_absence_call(call: &ExprCall) -> bool {
    match (last_name(&call.func), &*call.arguments.args) {
        (Some("assertNotIn" | "assertIsNone" | "assertFalse"), _) => true,
        (Some("assertTrue"), [asserted, ..]) => is_absence(asserted),
        (Some("assertEqual"), [left, right, ..]) => are_none(left, right),
        _ => false,
    }
}

/// `"a" not in x`, `not x`, `x is None`, `x == []` and `len(x) == 0`.
fn is_absence(asserted: &Expr) -> bool {
    match asserted {
        Expr::UnaryOp(not) => not.op == UnaryOp::Not,
        Expr::BoolOp(all) => all.op == BoolOp::And && all.values.iter().all(is_absence),
        Expr::Compare(compare) => match (&*compare.ops, &*compare.operands) {
            ([CmpOp::NotIn], _) => true,
            ([CmpOp::Is], [_, right]) => right.is_none_literal_expr(),
            ([CmpOp::Eq], [left, right]) => are_none(left, right),
            _ => false,
        },
        Expr::Call(call) if call.func.is_name_expr() && is_call_to(call, "all") => {
            match &*call.arguments.args {
                [Expr::Generator(each)] => is_absence(&each.elt),
                [Expr::ListComp(each)] => is_absence(&each.elt),
                _ => false,
            }
        }
        _ => false,
    }
}

/// Whether two values can only be equal when nothing is there: `x == []` and `0 == len(x)`.
fn are_none(left: &Expr, right: &Expr) -> bool {
    is_none_of(left, right) || is_none_of(right, left)
}

/// Whether being equal to this means that nothing is there.
fn is_none_of(value: &Expr, expected: &Expr) -> bool {
    match expected {
        Expr::List(list) => list.elts.is_empty(),
        Expr::Dict(dict) => dict.items.is_empty(),
        Expr::Tuple(tuple) => tuple.elts.is_empty(),
        Expr::StringLiteral(text) => text.value.is_empty(),
        Expr::Call(call) => {
            (is_call_to(call, "set") || is_call_to(call, "frozenset")) && call.arguments.is_empty()
        }
        _ => {
            // `text.count("a") == 0`
            let is_count = value
                .as_call_expr()
                .is_some_and(|call| call.func.is_attribute_expr() && is_call_to(call, "count"));
            (is_len(value) || is_count) && number(expected) == Some(0)
        }
    }
}

/// Whether a block ends the test, other than by letting it pass.
fn fails(body: &[Stmt]) -> bool {
    body.last().is_some_and(|last| match last {
        Stmt::Raise(_) => true,
        Stmt::Expr(stmt) => stmt
            .value
            .as_call_expr()
            .and_then(|call| last_name(&call.func))
            .is_some_and(|name| matches!(name, "fail" | "skip" | "skipTest" | "xfail")),
        _ => false,
    })
}

struct UnfailingAssert {
    info: RuleInfo,
}

impl Rule for UnfailingAssert {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        for test in tests(file) {
            let parts = Parts::of(&test.body);
            for asserted in parts.asserted().filter(|asserted| always_holds(asserted)) {
                report.report(asserted, "this holds whatever the code does");
            }
            for call in parts.calls() {
                if is_call_to(call, "assertGreaterEqual")
                    && let [value, limit] = &*call.arguments.args
                    && is_len(value)
                    && number(limit) == Some(0)
                {
                    report.report(call, "this holds whatever the code does");
                }
            }
            let later = LazyCell::new(|| Later::of(&parts));
            let in_loops = parts.stmts_inside(is_loop);
            for ((stmt, in_loop), (_, in_endless)) in in_loops.zip(parts.stmts_inside(is_endless)) {
                if let Some(attempt) = stmt.as_try_stmt()
                    && let Some(handler) = ignored_failure(attempt)
                    && !is_failure_seen(&later, attempt, in_loop, in_endless)
                {
                    report.report(
                        header(file, handler),
                        "this also catches the assertion above it, so the test passes when that fails",
                    );
                }
            }
        }
    }
}

/// `True`, `len(x) >= 0` and `len(x) > -1`, also the other way round.
fn always_holds(asserted: &Expr) -> bool {
    match asserted {
        Expr::BooleanLiteral(literal) => literal.value,
        Expr::Compare(compare) => is_any_length(compare),
        _ => false,
    }
}

fn is_any_length(compare: &ExprCompare) -> bool {
    let ([operator], [left, right]) = (&*compare.ops, &*compare.operands) else {
        return false;
    };
    let (length, limit) = match operator {
        CmpOp::GtE | CmpOp::Gt => (left, right),
        CmpOp::LtE | CmpOp::Lt => (right, left),
        _ => return false,
    };
    let lowest = if matches!(operator, CmpOp::GtE | CmpOp::LtE) {
        0
    } else {
        -1
    };
    is_len(length) && number(limit) == Some(lowest)
}

fn is_len(expr: &Expr) -> bool {
    expr.as_call_expr()
        .is_some_and(|call| call.func.is_name_expr() && is_call_to(call, "len"))
}

fn number(expr: &Expr) -> Option<i64> {
    match expr {
        Expr::NumberLiteral(literal) => match &literal.value {
            Number::Int(value) => value.as_i64(),
            _ => None,
        },
        Expr::UnaryOp(unary) if unary.op == UnaryOp::USub => Some(-number(&unary.operand)?),
        _ => None,
    }
}

/// The handler that catches a failed assertion in its `try` and lets the test go on as if it had passed.
fn ignored_failure(attempt: &StmtTry) -> Option<&ExceptHandlerExceptHandler> {
    // With an `else`, the test may want the assertion to fail.
    if !attempt.orelse.is_empty() || !Parts::of(&attempt.body).asserts() {
        return None;
    }
    // Only the first that fits runs.
    handlers_of(attempt)
        .find(|handler| catches(handler, is_failed_assertion))
        .filter(|handler| only_tells(&handler.body))
}

/// What a test checks last. Each `try` asks for this, and a test can have thousands, so it is collected once.
struct Later<'a> {
    /// Where the last statement or call starts that can fail the test.
    failure: Option<TextSize>,
    /// Where the last assertion about each name starts.
    checked: HashMap<&'a str, TextSize>,
}

impl<'a> Later<'a> {
    fn of(parts: &Parts<'a>) -> Self {
        let stmts = parts.stmts.iter();
        let stmts = stmts.filter(|stmt| stmt.is_raise_stmt() || stmt.is_assert_stmt());
        let calls = parts.calls();
        let calls = calls.filter(|call| is_assertion(call) || is_call_to(call, "fail"));
        Self {
            failure: stmts
                .map(Ranged::start)
                .chain(calls.map(Ranged::start))
                .max(),
            checked: places(parts.checked().map(|expr| (expr, expr.start())), Ord::max),
        }
    }
}

/// Whether the test notices a failure in a `try` later: it is one of several attempts, and something
/// fails after the last, or it sets something that is asserted afterwards.
fn is_failure_seen(later: &Later, attempt: &StmtTry, in_loop: bool, in_endless: bool) -> bool {
    let is_after = |start: &TextSize| *start > attempt.end();
    let tried = Parts::of(&attempt.body);
    let ends_early = tried
        .stmts
        .iter()
        .any(|stmt| matches!(stmt, Stmt::Break(_) | Stmt::Return(_)));
    // `while True` goes on until the assertion holds.
    let is_attempt =
        ends_early && (in_endless || (in_loop && later.failure.as_ref().is_some_and(is_after)));
    let mut set = HashSet::new();
    for stmt in &tried.stmts {
        if let Stmt::Assign(assign) = stmt {
            for target in &assign.targets {
                add_names(target, &mut set);
            }
        }
    }
    is_attempt
        || set
            .iter()
            .any(|name| later.checked.get(name).is_some_and(is_after))
}

fn is_failed_assertion(kind: &Expr) -> bool {
    is_every_error(kind) || last_name(kind) == Some("AssertionError")
}

fn catches(handler: &ExceptHandlerExceptHandler, is_kind: fn(&Expr) -> bool) -> bool {
    match handler.type_.as_deref() {
        None => true,
        Some(Expr::Tuple(kinds)) => kinds.iter().any(is_kind),
        Some(kind) => is_kind(kind),
    }
}

/// Whether a block does nothing but print, log and return.
fn only_tells(body: &[Stmt]) -> bool {
    body.iter().all(|stmt| match stmt {
        Stmt::Return(_) => true,
        Stmt::Expr(stmt) if stmt.value.is_call_expr() => stmt
            .value
            .as_call_expr()
            .and_then(|call| last_name(&call.func))
            .is_some_and(|name| {
                matches!(
                    name,
                    "print" | "debug" | "info" | "warning" | "error" | "exception" | "print_exc"
                )
            }),
        _ => does_nothing(std::slice::from_ref(stmt)),
    })
}

struct SkipOnError {
    info: RuleInfo,
}

impl Rule for SkipOnError {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn wants_stmts(&self) -> bool {
        true
    }

    fn on_stmt(&self, file: &FileContext, stmt: &Stmt, report: &mut Reporter) {
        let Stmt::Try(attempt) = stmt else {
            return;
        };
        for handler in handlers_of(attempt) {
            let message = if catches(handler, is_every_error) {
                "any error skips the test, also one in the code that it tests"
            } else if catches(handler, is_failed_assertion) && Parts::of(&attempt.body).asserts() {
                "this also catches the assertion above it, so the test is skipped when that fails"
            } else {
                continue;
            };
            let parts = Parts::of(&handler.body);
            let skips = parts.exprs.iter().any(|expr| is_skip(file, expr));
            // `raise` for the errors that are not the expected one.
            let fails = parts.calls().any(|call| is_call_to(call, "fail"));
            let raises = parts.stmts.iter().any(|stmt| {
                stmt.as_raise_stmt().is_some_and(|raise| {
                    let raised = raise.exc.as_deref().map(|raised| match raised {
                        Expr::Call(call) => &*call.func,
                        _ => raised,
                    });
                    !raised.is_some_and(|raised| {
                        is_skip(file, raised) || last_name(raised) == Some("skip")
                    })
                })
            });
            if skips && !raises && !fails {
                report.report(header(file, handler), message);
            }
        }
    }
}

/// `pytest.skip`, `pytest.skip.Exception`, `self.skipTest` and `unittest.SkipTest`.
fn is_skip(file: &FileContext, expr: &Expr) -> bool {
    match last_name(expr) {
        Some("Exception") => expr
            .as_attribute_expr()
            .is_some_and(|part| is_skip(file, &part.value)),
        Some("skipTest" | "SkipTest") => true,
        Some("skip" | "xfail") => file
            .full_names(expr)
            .iter()
            .any(|name| name.starts_with("pytest.") || name.starts_with("_pytest.")),
        _ => false,
    }
}

struct ExistenceTest {
    info: RuleInfo,
}

impl Rule for ExistenceTest {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        for test in tests(file) {
            let parts = Parts::of(&test.body);
            let asserted: Vec<&Expr> = parts.asserted().collect();
            let others = parts.calls().any(|call| {
                last_name(&call.func).is_some_and(|name| {
                    !matches!(name, "assertTrue" | "assertIsNotNone") && may_check(name)
                })
            });
            let is_not_none = parts
                .calls()
                .filter(|call| is_call_to(call, "assertIsNotNone"))
                .count();
            if !others
                && asserted.len() + is_not_none > 0
                && asserted.iter().all(|asserted| is_existence(asserted))
            {
                report.report(
                    &test.name,
                    format!(
                        "`{}` passes for any value that is there, right or wrong",
                        test.name
                    ),
                );
            }
        }
    }
}

/// Whether a function may check something, going by its name.
fn may_check(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "assert", "check", "verify", "expect", "raises", "warns", "fail", "validate", "compare",
    ]
    .iter()
    .any(|word| name.contains(word))
}

fn is_existence(asserted: &Expr) -> bool {
    match asserted {
        Expr::BoolOp(all) => all.op == BoolOp::And && all.values.iter().all(is_existence),
        Expr::Compare(compare) => {
            matches!(&*compare.ops, [CmpOp::IsNot])
                && matches!(&*compare.operands, [_, right] if right.is_none_literal_expr())
        }
        Expr::Call(call) => {
            call.func.is_name_expr()
                && matches!(last_name(&call.func), Some("callable" | "hasattr"))
        }
        _ => false,
    }
}

struct TestDetection {
    info: RuleInfo,
}

impl Rule for TestDetection {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn wants_exprs(&self) -> bool {
        true
    }

    fn on_expr(&self, file: &FileContext, expr: &Expr, report: &mut Reporter) {
        let is_mark = |name: &Expr| is_text(name, &["PYTEST_CURRENT_TEST"]);
        let is_module = |name: &Expr| is_text(name, &["pytest", "_pytest", "unittest"]);
        let is_loaded = |modules: &Expr| {
            // `sys.modules.keys()`
            let modules = match map_callable(modules) {
                Expr::Attribute(method) if method.attr.as_str() == "keys" => &*method.value,
                _ => modules,
            };
            last_name(modules) == Some("modules")
                && file
                    .full_names(modules)
                    .iter()
                    .any(|name| name == "sys.modules")
        };
        // Taking the variable away, such as for another program, asks nothing.
        let detects = match expr {
            Expr::Call(call) => {
                let first = call.arguments.args.first();
                match last_name(&call.func) {
                    Some("getenv") => first.is_some_and(is_mark),
                    Some("get") => {
                        let modules = call.func.as_attribute_expr().map(|method| &*method.value);
                        first.is_some_and(is_mark)
                            || (first.is_some_and(is_module) && modules.is_some_and(is_loaded))
                    }
                    _ => false,
                }
            }
            Expr::Subscript(part) => part.ctx.is_load() && is_mark(&part.slice),
            Expr::Compare(compare) => match (&*compare.ops, &*compare.operands) {
                ([CmpOp::In | CmpOp::NotIn], [name, place]) => {
                    is_mark(name) || (is_module(name) && is_loaded(place))
                }
                _ => false,
            },
            _ => false,
        };
        if detects && !is_for_tests(file.path()) {
            report.report(expr, "this makes the code do something else in a test");
        }
    }
}

fn is_text(expr: &Expr, any_of: &[&str]) -> bool {
    expr.as_string_literal_expr()
        .is_some_and(|text| any_of.contains(&text.value.to_str()))
}

/// `tests/helpers.py`, `test_app.py`, `app_test.py` and `conftest.py`.
fn is_for_tests(path: &str) -> bool {
    path.split('/').any(|part| {
        let name = part.strip_suffix(".py").unwrap_or(part);
        matches!(name, "test" | "tests" | "testing" | "conftest")
            || name.starts_with("test_")
            || name.ends_with("_test")
            || name.ends_with("_tests")
    })
}
