//! Tests that can't fail, or that accept whatever the code happens to do.

use std::collections::HashSet;

use anyhow::Result;
use guardlint_core::ast::visitor::{Visitor, walk_expr, walk_stmt};
use guardlint_core::ast::{
    BoolOp, CmpOp, ExceptHandlerExceptHandler, Expr, ExprCall, ExprCompare, Number, Stmt, StmtFor,
    StmtFunctionDef, StmtIf, StmtTry, UnaryOp,
};
use guardlint_core::{FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo};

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
                    "Run the code, see which answer it gives, decide whether that is right, and \
                     assert exactly that. If both can happen, find out what decides it, and write \
                     a test for each. Moving the choice into a variable, a list, a helper or \
                     `any()` is no fix.",
                    &[
                        "def test_f():\n    out = f()\n    assert 'busy' in out or 'locked' in out",
                        "def test_f():\n    x = f()\n    assert x == 1 or x == 2, 'one of them'",
                        "def test_f():\n    x = f()\n    assert x is None or x.name == 'a'",
                        "def test_f():\n    x = f()\n    assert x == [] or any(y == 1 for y in x)",
                        "class TestF:\n    async def test_f(self):\n        r = await f()\n        assert 'a' in r.out.lower() or 'b' in r.out.lower()",
                        "class T(TestCase):\n    def test_f(self):\n        x = f()\n        self.assertTrue(x == 1 or x == 2)",
                        "def test_f():\n    with f() as x:\n        assert x.a == 1 or x.a == 2",
                        "def test_f():\n    x = f()\n    assert x.code in (200, 404)",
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
                        "def test_f():\n    for x in f():\n        y = g(x)\n        assert y == 1 or y == 2",
                        "def f(x):\n    y = g(x)\n    assert y == 1 or y == 2",
                    ],
                ),
            }),
            Box::new(GuardedAssert {
                info: describe(
                    "no-guarded-assert",
                    "Bans asserting something about a result only if the result is there.",
                    "Assert the condition first, as in `assert users`, and then the rest without \
                     the `if`. Otherwise the test passes when the code returns nothing. If the \
                     result really can be missing, make a test for each case where it is known \
                     which one it is. An `else` that prints or skips is no fix.",
                    &[
                        "def test_f():\n    x = f()\n    if x:\n        assert x[0] == 1",
                        "def test_f():\n    x = f()\n    if x is not None:\n        assert x.a == 1",
                        "def test_f():\n    x = f()\n    if len(x) > 0:\n        y = x[0]\n        assert y.a == x.a",
                        "def test_f():\n    x = f()\n    if 'a' in x:\n        for y in x['a']:\n            assert y in x",
                        "class T(TestCase):\n    def test_f(self):\n        x = f()\n        if x:\n            self.assertEqual(x[0], 1)",
                        "def test_f():\n    x = f()\n    if isinstance(x, dict):\n        assert x['a'] == 1",
                        "def test_f():\n    x = f()\n    if x and x.a:\n        assert x.a[0] == 1",
                        "def test_f():\n    if x := f():\n        assert x[0] == 1",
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
                    ],
                    &[
                        "import pytest\ndef test_f(path):\n    try:\n        path.symlink_to('a')\n    except OSError:\n        pytest.skip('no symbolic links here')",
                        "import pytest\ndef test_f():\n    try:\n        f()\n    except Exception as e:\n        if not is_offline(e):\n            raise\n        pytest.skip('offline')",
                        "import pytest\nnumpy = pytest.importorskip('numpy')",
                        "def f(parser):\n    try:\n        g()\n    except Exception:\n        parser.skip()",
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
                    ],
                    &[
                        "import os\nif os.environ.get('CI'):\n    x = 1",
                        "import sys\nif 'numpy' in sys.modules:\n    x = 1",
                        "PACKAGES = ['pytest']\nif 'pytest' in PACKAGES:\n    x = 1",
                        "\"\"\"Sets PYTEST_CURRENT_TEST.\"\"\"",
                    ],
                ),
            }),
        ])
    }
}

/// The tests of a file, going by their names, as pytest does.
fn tests<'a>(file: &FileContext<'a>) -> Vec<&'a StmtFunctionDef> {
    fn add<'a>(body: &'a [Stmt], found: &mut Vec<&'a StmtFunctionDef>) {
        for stmt in body {
            match stmt {
                Stmt::FunctionDef(function) if is_test(&function.name) => found.push(function),
                Stmt::ClassDef(class) => add(&class.body, found),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    if file.mentions("def test") {
        add(&file.module().body, &mut found);
    }
    found
}

/// `test_that_it_works`, and `testThatItWorks` for `unittest`.
fn is_test(name: &str) -> bool {
    name.strip_prefix("test")
        .is_some_and(|rest| rest.starts_with(|next: char| next == '_' || next.is_uppercase()))
}

/// Everything that a block runs itself, so without the functions and classes in it.
#[derive(Default)]
struct Parts<'a> {
    stmts: Vec<&'a Stmt>,
    exprs: Vec<&'a Expr>,
}

impl<'a> Parts<'a> {
    fn of(body: &'a [Stmt]) -> Self {
        let mut parts = Self::default();
        parts.visit_body(body);
        parts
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

fn is_call_to(call: &ExprCall, name: &str) -> bool {
    last_name(&call.func) == Some(name)
}

/// `self.assertEqual(...)`, and `mock.assert_called_once()`.
fn is_assertion(call: &ExprCall) -> bool {
    last_name(&call.func).is_some_and(|name| name.starts_with("assert"))
}

/// The names that a test gives a value itself. Those that a loop sets are left out: what is asserted
/// about them holds for several values. So are the arguments, which the test is given, and
/// what the test chose with an `if`, since it knows which one it is.
fn results<'a>(parts: &Parts<'a>) -> HashSet<&'a str> {
    let mut found = HashSet::new();
    let mut known = HashSet::new();
    let loops: Vec<&StmtFor> = parts
        .stmts
        .iter()
        .filter_map(|stmt| stmt.as_for_stmt())
        .collect();
    for stmt in &parts.stmts {
        let is_repeated = loops
            .iter()
            .any(|each| each.range().contains_range(stmt.range()));
        let names = if is_repeated { &mut known } else { &mut found };
        match stmt {
            Stmt::Assign(assign) => {
                let names = if assign.value.is_if_expr() {
                    &mut known
                } else {
                    names
                };
                for target in &assign.targets {
                    add_names(target, names);
                }
            }
            Stmt::AnnAssign(assign) => add_names(&assign.target, names),
            Stmt::With(block) => {
                for item in &block.items {
                    if let Some(target) = &item.optional_vars {
                        add_names(target, names);
                    }
                }
            }
            Stmt::For(each) => add_names(&each.target, names),
            _ => {}
        }
    }
    for expr in &parts.exprs {
        if let Expr::Named(named) = expr {
            add_names(&named.target, &mut found);
        }
    }
    found.difference(&known).copied().collect()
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

struct EitherOrAssert {
    info: RuleInfo,
}

impl Rule for EitherOrAssert {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        for test in tests(file) {
            let parts = Parts::of(&test.body);
            let results = results(&parts);
            for asserted in parts.asserted() {
                let Some(answers) = answers(asserted) else {
                    continue;
                };
                let same = results
                    .iter()
                    .filter(|name| answers.iter().all(|names| names.contains(*name)))
                    .min();
                if let Some(name) = same {
                    report.report(
                        asserted,
                        format!("this passes for more than one answer in `{name}`"),
                    );
                }
            }
        }
    }
}

/// The names in each of the answers that an assertion accepts: `x == 1 or x == 2`, and `x in (1, 2)`.
fn answers(asserted: &Expr) -> Option<Vec<HashSet<&str>>> {
    match asserted {
        Expr::BoolOp(either) if either.op == BoolOp::Or => {
            Some(either.values.iter().map(names_in).collect())
        }
        Expr::Compare(compare) if matches!(&*compare.ops, [CmpOp::In]) => {
            let [value, list] = &*compare.operands else {
                return None;
            };
            let values = match list {
                Expr::Tuple(list) => &list.elts,
                Expr::List(list) => &list.elts,
                Expr::Set(list) => &list.elts,
                _ => return None,
            };
            (values.len() > 1 && !value.is_literal_expr()).then(|| vec![names_in(value)])
        }
        _ => None,
    }
}

struct GuardedAssert {
    info: RuleInfo,
}

impl Rule for GuardedAssert {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        for test in tests(file) {
            let parts = Parts::of(&test.body);
            let results = results(&parts);
            for branches in parts.stmts.iter().filter_map(|stmt| stmt.as_if_stmt()) {
                // `if expected != actual:` often only prints more before the assertion.
                let is_difference = branches
                    .test
                    .as_compare_expr()
                    .is_some_and(|test| matches!(&*test.ops, [CmpOp::NotEq]));
                if is_difference || !branches.elif_else_clauses.is_empty() {
                    continue;
                }
                let tested = names_in(&branches.test);
                let asserted = names_asserted_in(branches);
                let proven = |name: &str| {
                    parts.asserted().any(|asserted| {
                        asserted.end() < branches.start() && names_in(asserted).contains(name)
                    })
                };
                let guarded = results
                    .iter()
                    .filter(|name| tested.contains(*name) && asserted.contains(*name))
                    .filter(|name| !proven(name))
                    .min();
                if let Some(name) = guarded {
                    report.report(
                        &*branches.test,
                        format!("when this is false, the assertion about `{name}` is skipped and the test passes"),
                    );
                }
            }
        }
    }
}

/// The names in the assertions of an `if`.
fn names_asserted_in(branches: &StmtIf) -> HashSet<&str> {
    let parts = Parts::of(&branches.body);
    let calls = parts.calls().filter(|call| is_assertion(call));
    parts
        .asserted()
        .chain(calls.flat_map(|call| &*call.arguments.args))
        .flat_map(names_in)
        .collect()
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
            for attempt in parts.stmts.iter().filter_map(|stmt| stmt.as_try_stmt()) {
                for handler in ignored_failures(attempt) {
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

/// The handlers of a `try` with an assertion in it that let the test go on as if it had passed.
fn ignored_failures(attempt: &StmtTry) -> impl Iterator<Item = &ExceptHandlerExceptHandler> {
    // With an `else`, the test may want the assertion to fail.
    let is_checked = attempt.orelse.is_empty() && Parts::of(&attempt.body).asserts();
    handlers_of(attempt).filter(move |handler| {
        is_checked && catches(handler, is_failed_assertion) && only_tells(&handler.body)
    })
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
        for handler in handlers_of(attempt).filter(|handler| catches(handler, is_every_error)) {
            let parts = Parts::of(&handler.body);
            let skips = parts.exprs.iter().any(|expr| is_skip(file, expr));
            // `raise` for the errors that are not the expected one.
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
            if skips && !raises {
                report.report(
                    header(file, handler),
                    "any error skips the test, also one in the code that it tests",
                );
            }
        }
    }
}

/// `pytest.skip`, `self.skipTest` and `unittest.SkipTest`.
fn is_skip(file: &FileContext, expr: &Expr) -> bool {
    match last_name(expr) {
        Some("skipTest" | "SkipTest") => true,
        Some("skip") => file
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
        let detects = match expr {
            Expr::StringLiteral(text) => text.value.to_str() == "PYTEST_CURRENT_TEST",
            Expr::Compare(compare) => match (&*compare.ops, &*compare.operands) {
                ([CmpOp::In | CmpOp::NotIn], [Expr::StringLiteral(name), modules]) => {
                    matches!(name.value.to_str(), "pytest" | "_pytest" | "unittest")
                        && last_name(modules) == Some("modules")
                        && file
                            .full_names(modules)
                            .iter()
                            .any(|name| name == "sys.modules")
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
