//! What a change took away. These rules compare the code with an older version, function by function.
//!
//! Each file sets aside one item with what is known about its functions. The two versions of those are
//! compared when every file has been read.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use anyhow::{Context, Result};
use guardlint_core::ast::helpers::map_callable;
use guardlint_core::ast::{Decorator, Expr, ExprCall, Stmt, StmtFunctionDef};
use guardlint_core::{
    Decision, Deferred, FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, Span,
};
use serde::{Deserialize, Serialize};

use crate::testing::{Parts, is_call_to, is_for_tests, is_test, may_check};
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
                ],
                &[
                    "def test_f():\n    assert f() == 1\n# --- after the change ---\ndef test_f():\n    assert f() == 2",
                    // Some are left. Fewer can say as much.
                    "def test_f():\n    x = f()\n    assert x.a == 1\n    assert x.b == 2\n# --- after the change ---\ndef test_f():\n    assert f() == X(a=1, b=2)",
                    // A helper checks it.
                    "def test_f():\n    x = f()\n    assert x.a == 1\n# --- after the change ---\ndef same(x):\n    assert x.a == 1\ndef test_f():\n    same(f())",
                    "def test_f():\n    x = f()\n    assert x.a == 1\n# --- after the change ---\ndef test_f():\n    check_response(f())",
                    "import warnings\ndef test_f():\n    with warnings.catch_warnings(record=True) as seen:\n        f()\n    assert not seen\n# --- after the change ---\nimport warnings\ndef test_f():\n    with warnings.catch_warnings():\n        warnings.simplefilter('error')\n        f()",
                    // It never had one, or was skipped before.
                    "def test_f():\n    f(1)\n# --- after the change ---\ndef test_f():\n    f(2)",
                    "import pytest\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\n@pytest.mark.skip\ndef test_f():\n    f()",
                    // It is skipped only sometimes.
                    "import sys, pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport sys, pytest\n@pytest.mark.skipif(sys.platform == 'win32', reason='no fork')\ndef test_f():\n    assert f() == 1",
                    "import sys, pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport sys, pytest\n@pytest.mark.xfail(sys.platform == 'win32', reason='no fork')\ndef test_f():\n    assert f() == 1",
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
    /// By name, with the class.
    tests: BTreeMap<String, Test>,
    /// The other functions that assert something, in a file with tests or for them.
    helpers: BTreeSet<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Test {
    span: Span,
    asserts: bool,
    /// The last part of the name of everything that it calls.
    calls: BTreeSet<String>,
    is_skipped: bool,
}

impl Tested {
    /// `around` is the name of the class with a dot, and `decorators` are those of the classes.
    fn add(
        &mut self,
        file: &FileContext,
        body: &[Stmt],
        around: &str,
        decorators: &[&Decorator],
        is_skipped: bool,
    ) {
        for stmt in body {
            match stmt {
                Stmt::FunctionDef(function) if is_test(&function.name) => {
                    let parts = Parts::of(&function.body);
                    let calls = parts.calls().filter_map(|call| last_name(&call.func));
                    let mut decorators = function
                        .decorator_list
                        .iter()
                        .chain(decorators.iter().copied());
                    let test = Test {
                        span: file.span(function.name.range()),
                        asserts: checks(&parts),
                        calls: calls.map(ToString::to_string).collect(),
                        is_skipped: is_skipped
                            || decorators.any(|decorator| is_skip(&decorator.expression))
                            || starts_skip(function),
                    };
                    self.tests
                        .insert(format!("{around}{}", function.name), test);
                }
                Stmt::FunctionDef(function) => {
                    if checks(&Parts::of(&function.body)) {
                        self.helpers.insert(function.name.to_string());
                    }
                }
                Stmt::ClassDef(class) => {
                    let outer: Vec<&Decorator> = class
                        .decorator_list
                        .iter()
                        .chain(decorators.iter().copied())
                        .collect();
                    let around = format!("{around}{}.", class.name);
                    let is_skipped = is_skipped || skips_all(&class.body);
                    self.add(file, &class.body, &around, &outer, is_skipped);
                }
                _ => {}
            }
        }
    }
}

/// Whether something in it can fail on purpose: an assertion, `pytest.raises`, or a warning that is made
/// an error.
fn checks(parts: &Parts) -> bool {
    let is_check = |call: &ExprCall| match last_name(&call.func) {
        Some("raises" | "warns" | "deprecated_call" | "fail") => true,
        Some("simplefilter" | "filterwarnings") => call
            .arguments
            .find_argument_value("action", 0)
            .and_then(Expr::as_string_literal_expr)
            .is_some_and(|action| action.value.to_str() == "error"),
        Some(name) => name.starts_with("assert"),
        None => false,
    };
    parts.stmts.iter().any(|stmt| stmt.is_assert_stmt()) || parts.calls().any(is_check)
}

/// `pytest.mark.skip`, `pytest.skip("why")`, `self.skipTest("why")`, `SkipTest` and `expectedFailure`. One
/// that depends on something, such as the system, is not meant.
fn is_skip(expr: &Expr) -> bool {
    match last_name(map_callable(expr)) {
        Some("skip" | "skipTest" | "SkipTest" | "expectedFailure") => true,
        Some("xfail") => expr.as_call_expr().is_none_or(|call| {
            // `pytest.xfail("why")` takes the reason there, and is no decorator.
            let has_condition = !call.arguments.args.is_empty()
                || call.arguments.find_keyword("condition").is_some();
            !has_condition
        }),
        _ => false,
    }
}

/// Whether the test always skips itself.
fn starts_skip(function: &StmtFunctionDef) -> bool {
    function.body.iter().any(|stmt| match stmt {
        Stmt::Expr(stmt) => stmt
            .value
            .as_call_expr()
            .is_some_and(|call| is_skip(&stmt.value) || is_call_to(call, "xfail")),
        Stmt::Raise(raise) => raise.exc.as_deref().is_some_and(is_skip),
        _ => false,
    })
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

impl Rule for WeakerTest {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn compares(&self) -> bool {
        true
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let body = &file.module().body;
        let mut found = Tested::default();
        found.add(file, body, "", &[], skips_all(body));
        // An `assert` in the code that is tested says nothing about the test.
        if !found.tests.is_empty() || is_for_tests(file.path()) {
            report.defer(file.module(), serde_json::json!(found));
        }
    }

    fn compare(&self, before: &[Deferred], now: &[Deferred]) -> Result<Vec<Decision>> {
        let before: BTreeMap<&str, Tested> = read(before)?.into_iter().collect();
        let now = read(now)?;
        // By the last part of the name, since nothing says which one a call is about.
        let helpers: HashSet<&String> = now.iter().flat_map(|(_, file)| &file.helpers).collect();
        let mut found = Vec::new();
        for (item, (path, file)) in now.iter().enumerate() {
            let Some(older) = before.get(path) else {
                continue;
            };
            for (name, now) in &file.tests {
                let Some(before) = older.tests.get(name) else {
                    continue;
                };
                let short = name.rsplit('.').next().unwrap_or(name);
                let asks_helper = || {
                    let mut calls = now.calls.iter();
                    calls.any(|name| helpers.contains(name) || may_check(name))
                };
                let message = if now.is_skipped && !before.is_skipped {
                    format!("this change skips `{short}`, or expects it to fail")
                } else if !now.is_skipped && before.asserts && !now.asserts && !asks_helper() {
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
