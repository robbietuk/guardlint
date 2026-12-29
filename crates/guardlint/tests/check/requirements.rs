//! `[[require]]`: what every function or class with a certain name must have.

use super::*;

const AUDIT: &str = "\
from typing import Any, Callable
def audited(function: Callable[..., Any]) -> Callable[..., Any]:
    def wrapper(*args: Any) -> Any:
        return function(*args)
    return wrapper
def logged(level: int) -> Callable[..., Any]:
    return audited
class App:
    def audited(self, function: Any) -> Any: ...
";

fn require(settings: &str) -> String {
    format!("select = []\n[[require]]\nid = \"it\"\nmessage = \"Add it.\"\n{settings}\n")
}

/// Checks that exactly the lines of `a.py` with `# no` at the end are reported.
fn check_lines(settings: &str, others: &[(&str, &str)], source: &str) {
    let settings = require(settings);
    let mut files = vec![("guardlint.toml", settings.as_str())];
    files.extend(others);
    files.push(("a.py", source));
    let folder = project(&files);
    let outcome = run(folder.path(), &["check", "a.py"]);
    assert_ne!(outcome.code, 2, "{}", outcome.err);
    let lines = source.lines().enumerate();
    let wanted: Vec<String> = lines
        .filter(|(_, line)| line.ends_with("# no"))
        .map(|(index, _)| format!("a.py:{}", index + 1))
        .collect();
    let found: Vec<String> = outcome
        .out
        .lines()
        .filter(|line| line.starts_with("a.py:"))
        .map(|line| line.splitn(3, ':').take(2).collect::<Vec<_>>().join(":"))
        .collect();
    assert_eq!(found, wanted, "{}", outcome.out);
}

fn failure(settings: &str) -> String {
    let settings = require(settings);
    let folder = project(&[
        ("guardlint.toml", &settings),
        ("app/__init__.py", ""),
        ("app/audit.py", AUDIT),
        ("a.py", ""),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    outcome.err
}

#[test]
fn a_required_decorator_is_found_by_name_through_imports() {
    let others = [
        ("app/__init__.py", ""),
        ("app/audit.py", AUDIT),
        (
            "app/compat.py",
            "from app import audit\nfrom app.audit import audited\nrecorded = audit.audited\n",
        ),
    ];
    check_lines(
        "functions = 'handle_*'\ndecorator = ['app.audit.audited', 'app.audit.logged']",
        &others,
        "\
import functools
import app.audit
from app import audit as au, compat
from app.audit import App, audited, audited as a, logged
from app.compat import audited as passed_on, recorded
from typing import overload
same = audited
def handle_order(order): ...  # no
@audited
def handle_1(): ...
@a
def handle_2(): ...
@au.audited
def handle_3(): ...
@app.audit.audited
def handle_4(): ...
@passed_on
def handle_5(): ...
@recorded
def handle_6(): ...
@compat.recorded
def handle_7(): ...
@same
def handle_8(): ...
@logged(level=3)
def handle_9(): ...
@functools.cache
@audited
async def handle_10(): ...
@functools.cache
async def handle_11(): ...  # no
@functools.wraps(audited)
def handle_12(): ...  # no
@App().audited
def handle_13(): ...  # no
def by_type(thing):
    @thing.other
    def handle_inner(): ...
if len('a'):
    def handle_14(): ...  # no
else:
    @overload
    def handle_15(a: int) -> int: ...
    @overload
    def handle_15(a: str) -> str: ...
    def handle_15(a): ...  # no
def other(): ...
def _handle_order(): ...
class View:
    def handle_16(self): ...
def audited(function): ...
@audited
def handle_17(): ...  # no
",
    );
    // Nothing says what this object is.
    check_lines(
        "functions = '*'\ndecorator = 'app.audit.App.audited'",
        &others,
        "\
from app.audit import App
from missing import app
main = App()
@main.audited
def a(): ...
@app.audited
def b(): ...
@app.other
def c(): ...  # no
",
    );
}

#[test]
fn a_required_decorator_is_not_needed_on_itself() {
    let settings = require("functions = '*'\ndecorator = 'app.audited'");
    let found = findings(&[
        ("guardlint.toml", &settings),
        ("app/__init__.py", "from app.audit import audited\n"),
        ("app/audit.py", AUDIT),
    ]);
    assert_eq!(found, ["6 local/it"]);
}

#[test]
fn a_required_decorator_of_a_package_that_is_not_installed_goes_by_the_imports() {
    check_lines(
        "classes = '*Config'\ndecorator = 'attrs.define'",
        &[],
        "\
import attrs
from attrs import define as d
@attrs.define
class AConfig: ...
@d(slots=True)
class BConfig: ...
@attrs.frozen
class CConfig: ...  # no
",
    );
}

#[test]
fn the_names_say_which_functions_and_classes_a_requirement_is_about() {
    let source = "\
def plain(): ...
def _private(): ...
class View:
    def get(self): ...
    def _get(self): ...
    def __init__(self): ...
    class Inner:
        def get(self): ...
class _View:
    def get(self): ...
def outer():
    def plain(): ...
    class View:
        def get(self): ...
";
    for (names, lines) in [
        ("'*'", &[1, 11][..]),
        ("'_*'", &[2]),
        ("['plain', '_private']", &[1, 2]),
        ("'*.get'", &[4]),
        ("'*.*'", &[4]),
        ("'*View.get'", &[4]),
        ("'_View.*'", &[10]),
        ("'View.__init__'", &[6]),
        ("'V*w.g*'", &[4]),
        ("'*.*.get'", &[8]),
    ] {
        let settings = require(&format!(
            "functions = {names}\ndecorator = 'functools.cache'"
        ));
        let found = findings(&[("guardlint.toml", &settings), ("a.py", source)]);
        let wanted: Vec<String> = lines.iter().map(|it| format!("{it} local/it")).collect();
        assert_eq!(found, wanted, "{names}");
    }
    let settings = require("classes = ['*', '*.Inner']\ndecorator = 'typing.final'");
    let found = findings(&[("guardlint.toml", &settings), ("a.py", source)]);
    assert_eq!(found, ["3 local/it", "7 local/it"]);
}

#[test]
fn a_required_base_is_followed_through_other_files() {
    check_lines(
        "classes = 'Test*'\nbase = 'app.testing.BaseCase'",
        &[
            ("app/__init__.py", ""),
            (
                "app/testing.py",
                "import unittest\nclass BaseCase(unittest.TestCase): ...\nclass WebCase(BaseCase): ...\n",
            ),
            (
                "app/late.py",
                "from missing import Thing\nclass Half(Thing): ...\n",
            ),
            (
                "app/marked.py",
                "from typing import Any\ndef mark(it: Any) -> Any: ...\n@mark\nclass Marked: ...\nclass Below(Marked): ...\n",
            ),
        ],
        "\
import unittest
from typing import Any, Generic, TypeVar
from app import testing as t
from app.late import Half
from app.marked import Below
from app.testing import BaseCase, WebCase
from missing import Unknown
T = TypeVar('T')
Other = BaseCase
class Mixin: ...
class TestA: ...  # no
class TestB(unittest.TestCase): ...  # no
class TestC(BaseCase): ...
class TestD(t.BaseCase): ...
class TestE(Mixin, WebCase): ...
class TestF(TestE): ...
class TestG(TestB): ...  # no
class TestH(Unknown): ...
class TestI(Half): ...
class TestJ(Mixin, metaclass=type): ...  # no
class TestK(Other, Generic[T]): ...
class TestL(Generic[T]): ...  # no
def make() -> Any: ...
Made: Any = make()
class TestM(Made): ...
class TestN(make()): ...
class TestO(*[BaseCase]): ...
class TestQ(Below): ...
class Cart: ...
def test(base):
    class TestP: ...
",
    );
}

#[test]
fn one_of_several_bases_is_enough_and_the_message_names_them() {
    let settings = require("classes = '*Error'\nbase = ['builtins.ValueError', 'app.ShopError']");
    let folder = project(&[
        ("guardlint.toml", &settings),
        (
            "app.py",
            "class ShopError(Exception): ...\nclass AError(ValueError): ...\nclass BError(ShopError): ...\nclass CError(KeyError): ...\n",
        ),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    assert!(
        outcome.out.starts_with(
            "app.py:4:7: local/it: `CError` must inherit from `builtins.ValueError` or `app.ShopError`\n"
        ),
        "{}",
        outcome.out
    );
    assert_eq!(outcome.out.matches("must inherit").count(), 1);
}

#[test]
fn a_requirement_that_cannot_work_is_an_error() {
    for (settings, wanted) in [
        ("functions = '*'\ndecorator = 'app.audit.audted'", "audted"),
        ("classes = '*'\nbase = 'app.audit.Bse'", "Bse"),
        (
            "classes = '*'\nbase = 'app.audit.audited'",
            "is not a class",
        ),
        ("functions = '*'\nbase = 'app.audit.App'", "only classes"),
        ("functions = '*'", "`decorator` or `base`"),
        (
            "decorator = 'app.audit.audited'",
            "`functions` or `classes`",
        ),
        (
            "classes = '*'\nfunctions = '*'\ndecorator = 'app.audit.audited'",
            "`functions` or `classes`",
        ),
        ("functions = []\ndecorator = 'app.audit.audited'", "empty"),
        ("functions = '*'\ndecorator = []", "empty"),
        (
            "functions = 'handle_$X'\ndecorator = 'app.audit.audited'",
            "`handle_$X` is not a name",
        ),
        (
            "functions = 'a..b'\ndecorator = 'app.audit.audited'",
            "is not a name",
        ),
        (
            "functions = '*'\ndecorator = 'app.audit.audited'\nuse = 'a.b'",
            "use",
        ),
    ] {
        let error = failure(settings);
        assert!(error.contains(wanted), "{settings}: {error}");
    }
}

#[test]
fn a_missing_requirement_can_be_excepted_recorded_and_tested() {
    let settings = require(
        "functions = 'handle_*'\ndecorator = 'functools.cache'\nbad = ['def handle_a(): ...']\ngood = [\"import functools\\n@functools.cache\\ndef handle_a(): ...\", 'def other(): ...']",
    );
    let old = "def handle_a(): ...\n";
    let folder = project(&[("guardlint.toml", &settings), ("a.py", old)]);
    let root = folder.path();
    let tested = run(root, &["test"]);
    assert_eq!(tested.code, 0, "{}", tested.out);
    assert_eq!(run(root, &["check"]).code, 1);
    assert_eq!(run(root, &["baseline", "--allow-more"]).code, 0);
    assert_eq!(run(root, &["check"]).code, 0);
    fs::write(root.join("a.py"), format!("{old}def handle_b(): ...\n")).unwrap();
    let more = run(root, &["check"]);
    assert!(more.out.starts_with("a.py:2:5:"), "{}", more.out);
    let excepted = format!(
        "{old}# guardlint: ignore[local/it] never the same\n@print\ndef handle_b(): ...\ndef handle_c(): ...  # guardlint: ignore[local/it] never the same\n"
    );
    fs::write(root.join("a.py"), excepted).unwrap();
    let outcome = run(root, &["check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);
}

#[test]
fn since_shows_a_new_function_without_the_decorator_and_one_that_lost_it() {
    let settings = require("functions = 'handle_*'\ndecorator = 'functools.cache'");
    let folder = project(&[
        ("guardlint.toml", &settings),
        (
            "a.py",
            "import functools\ndef handle_a(): ...\n@functools.cache\ndef handle_b(): ...\n",
        ),
    ]);
    let root = folder.path();
    git(root, &["init", "-q"]);
    git(root, &["add", "."]);
    git(
        root,
        &[
            "-c",
            "user.name=a",
            "-c",
            "user.email=a@b.c",
            "commit",
            "-qm",
            "a",
        ],
    );
    fs::write(
        root.join("a.py"),
        "import functools\ndef handle_a(): ...\ndef handle_b(): ...\ndef handle_c(): ...\n",
    )
    .unwrap();
    let outcome = run(root, &["check", "--since", "HEAD"]);
    let lines: Vec<&str> = outcome
        .out
        .lines()
        .filter(|line| line.starts_with("a.py:"))
        .map(|line| &line[..6])
        .collect();
    assert_eq!(
        lines,
        ["a.py:3", "a.py:4"],
        "{}{}",
        outcome.out,
        outcome.err
    );
}

#[test]
fn a_requirement_about_nothing_is_told_apart_from_one_that_is_met() {
    let settings = format!(
        "{}[[require]]\nid = \"typo\"\nmessage = \"Add it.\"\nclasses = \"Tset*\"\nbase = \"builtins.object\"\n",
        require("functions = 'handle_*'\ndecorator = 'functools.cache'")
    );
    let folder = project(&[
        ("guardlint.toml", &settings),
        (
            "a.py",
            "import functools\n@functools.cache\ndef handle_a(): ...\n",
        ),
    ]);
    let outcome = run(folder.path(), &["rules", "--without-findings"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    assert!(outcome.out.contains("  local/it "), "{}", outcome.out);
    assert!(
        outcome
            .out
            .contains("`local/typo` found no class called `Tset*` at all"),
        "{}",
        outcome.out
    );
    assert!(
        !outcome.out.contains("`local/it` found no"),
        "{}",
        outcome.out
    );
}
