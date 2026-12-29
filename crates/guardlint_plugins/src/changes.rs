//! What a change took away. These rules compare the code with an older version, test by test.
//!
//! Each file sets aside one item with what is known about its tests. The two versions of those are
//! compared when every file has been read.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result};
use guardlint_core::ast::helpers::map_callable;
use guardlint_core::ast::visitor::{Visitor, walk_stmt};
use guardlint_core::ast::{Expr, Stmt, StmtClassDef, StmtFunctionDef};
use guardlint_core::{
    Decision, Deferred, FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, Span,
};
use serde::{Deserialize, Serialize};

use crate::testing::{Parts, is_decorated, is_skip, is_test};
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
                    "class TestF(TestCase):\n    def test_f(self):\n        self.assertEqual(f(), 1)\n# --- after the change ---\nclass TestF(TestCase):\n    def test_f(self):\n        self.skipTest('flaky')\n        self.assertEqual(f(), 1)",
                    "from unittest import TestCase, skip\nclass TestF(TestCase):\n    def test_f(self):\n        self.assertEqual(f(), 1)\n# --- after the change ---\nfrom unittest import TestCase, skip\nclass TestF(TestCase):\n    @skip('flaky')\n    def test_f(self):\n        self.assertEqual(f(), 1)",
                    "import pytest\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nfrom pytest import mark\n@mark.skip\ndef test_f():\n    assert f() == 1",
                    // A mark that did something else made way for it.
                    "import pytest\ndef flaky(f):\n    return retry(f)\n@flaky\n@pytest.mark.slow\ndef test_f():\n    assert f() == 1\n# --- after the change ---\nimport pytest\ndef flaky(f):\n    return retry(f)\n@pytest.mark.skip\ndef test_f():\n    assert f() == 1",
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
    skip: Skip,
    /// See [`Around::unknown`].
    unknown: BTreeSet<String>,
}

/// Whether a test is skipped, or expected to fail.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
enum Skip {
    #[default]
    No,
    /// Nothing says that it always is, but something here has to do with skipping. So has a test that
    /// checks nothing yet.
    Maybe,
    Always,
}

/// What holds for every test in a class or a file.
#[derive(Clone, Default)]
struct Around {
    /// The names of the classes, each with a dot.
    name: String,
    skip: Skip,
    /// Each decorator and mark that may skip it for all that this file says, such as a `broken` from another one.
    unknown: BTreeSet<String>,
}

impl Around {
    /// `functions` are those at the top of the file. If one can skip a test, `skip` says so.
    fn add<'a>(
        &mut self,
        file: &FileContext,
        functions: &HashSet<&str>,
        marks: impl IntoIterator<Item = &'a Expr>,
    ) {
        for mark in marks {
            let skip = if is_skip_mark(file, mark) {
                Skip::Always
            } else {
                may_skip(|parts| parts.visit_expr(mark))
            };
            self.skip = self.skip.max(skip);
            let name = map_callable(mark);
            let is_function = name
                .as_name_expr()
                .is_some_and(|name| functions.contains(&*name.id));
            if !is_function && !is_of_test_package(file, name, |_| true) {
                self.unknown.insert(file.text(name).to_string());
            }
        }
    }
}

/// Collects the tests of a file, also those in an `if` or a `try`.
struct Collector<'a, 'f> {
    file: &'f FileContext<'a>,
    /// The names of the functions at the top of it.
    functions: HashSet<&'a str>,
    around: Around,
    tests: Tests,
    /// Those that are there twice, as in an `if` and its `else`.
    twice: BTreeSet<String>,
}

impl<'a> Collector<'a, '_> {
    /// What the marks and the other functions in the body of a class or a file say about each test in it.
    fn look_around(&mut self, body: &'a [Stmt]) {
        for stmt in body {
            self.around.add(self.file, &self.functions, marks(stmt));
            let mut inner = Parts::of(std::slice::from_ref(stmt))
                .stmts
                .into_iter()
                .skip(1);
            let skip = if skips(self.file, stmt) {
                Skip::Always
            } else if inner.any(|stmt| skips(self.file, stmt) || !marks(stmt).is_empty()) {
                Skip::Maybe
            } else {
                Skip::No
            };
            self.around.skip = self.around.skip.max(skip);
            // It may be a fixture or a `setUp`.
            if let Stmt::FunctionDef(function) = stmt
                && !is_test(&function.name)
            {
                let skip = may_skip(|parts| parts.visit_body(&function.body));
                self.around.skip = self.around.skip.max(skip);
            }
        }
    }

    fn add_test(&mut self, function: &'a StmtFunctionDef) {
        let mut test = self.around.clone();
        let decorators = function.decorator_list.iter();
        test.add(
            self.file,
            &self.functions,
            decorators.map(|it| &it.expression),
        );
        test.name += &function.name;
        let skip = self.skips_itself(&function.body);
        let found = Test {
            span: self.file.span(function.name.range()),
            skip: test.skip.max(skip),
            unknown: test.unknown,
        };
        if self.tests.insert(test.name.clone(), found).is_some() {
            self.twice.insert(test.name);
        }
    }

    fn add_class(&mut self, class: &'a StmtClassDef) {
        let outer = self.around.clone();
        self.around.name += &format!("{}.", class.name);
        let decorators = class.decorator_list.iter();
        self.around.add(
            self.file,
            &self.functions,
            decorators.map(|it| &it.expression),
        );
        self.look_around(&class.body);
        self.visit_body(&class.body);
        self.around = outer;
    }

    /// A test always skips itself only when it does nothing else before that, which could check something.
    fn skips_itself(&self, body: &'a [Stmt]) -> Skip {
        let is_text = |stmt: &Stmt| {
            stmt.as_expr_stmt()
                .is_some_and(|stmt| stmt.value.is_literal_expr())
        };
        let mut stmts = body.iter().filter(|stmt| {
            !is_text(stmt) && !matches!(stmt, Stmt::Import(_) | Stmt::ImportFrom(_) | Stmt::Pass(_))
        });
        match stmts.next() {
            None => Skip::Maybe,
            Some(first) if skips(self.file, first) => Skip::Always,
            Some(Stmt::Raise(raise))
                if raise.exc.as_deref().map(map_callable).and_then(last_name)
                    == Some("NotImplementedError") =>
            {
                Skip::Maybe
            }
            Some(_) => may_skip(|parts| parts.visit_body(body)),
        }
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
            _ => walk_stmt(self, stmt),
        }
    }

    fn visit_expr(&mut self, _: &'a Expr) {}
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

/// [`Skip::Maybe`] if a name in it has to do with skipping, such as `skipif` and `skip_without_network`.
fn may_skip<'a>(visit: impl FnOnce(&mut Parts<'a>)) -> Skip {
    let mut parts = Parts::default();
    visit(&mut parts);
    let is_about_it = parts
        .exprs
        .iter()
        .filter_map(|expr| last_name(expr))
        .any(|name| {
            let name = name.to_ascii_lowercase();
            ["skip", "xfail", "expectedfailure"]
                .iter()
                .any(|word| name.contains(word))
        });
    if is_about_it { Skip::Maybe } else { Skip::No }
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
        let functions = body.iter().filter_map(|stmt| stmt.as_function_def_stmt());
        let mut collector = Collector {
            file,
            functions: functions.map(|function| &*function.name).collect(),
            around: Around::default(),
            tests: Tests::new(),
            twice: BTreeSet::new(),
        };
        collector.look_around(body);
        collector.visit_body(body);
        let Collector {
            mut tests, twice, ..
        } = collector;
        tests.retain(|name, _| !twice.contains(name));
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
                let is_new = now.skip == Skip::Always
                    && before.get(&name).is_some_and(|before| {
                        before.skip == Skip::No && before.unknown.is_subset(&now.unknown)
                    });
                if is_new {
                    let name = name.rsplit('.').next().unwrap_or(&name);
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
