//! Runs the real command on small projects.
#![allow(clippy::unwrap_used, reason = "a broken test should stop at once")]

use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

struct Outcome {
    code: i32,
    out: String,
    err: String,
}

/// A temporary project. The first file is the configuration.
fn project(files: &[(&str, &str)]) -> TempDir {
    let folder = TempDir::new().unwrap();
    for (path, text) in files {
        let path = folder.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    folder
}

fn run(folder: &Path, arguments: &[&str]) -> Outcome {
    let output = Command::new(env!("CARGO_BIN_EXE_guardlint"))
        .args(arguments)
        .current_dir(folder)
        .env_remove("VIRTUAL_ENV")
        .env_remove("CONDA_PREFIX")
        .output()
        .unwrap();
    Outcome {
        code: output.status.code().unwrap(),
        out: String::from_utf8(output.stdout).unwrap(),
        err: String::from_utf8(output.stderr).unwrap(),
    }
}

/// `line rule` for each finding.
fn findings(files: &[(&str, &str)]) -> Vec<String> {
    let folder = project(files);
    let outcome = run(folder.path(), &["check"]);
    assert_ne!(outcome.code, 2, "{}", outcome.err);
    outcome
        .out
        .lines()
        .take_while(|line| !line.is_empty())
        .filter_map(|line| {
            let mut parts = line.splitn(4, ':');
            let (_, line, _) = (parts.next()?, parts.next()?, parts.next()?);
            let rule = parts.next()?.trim().split(':').next()?;
            Some(format!("{line} {rule}"))
        })
        .collect()
}

const BAN: &str = r#"
select = []
[[ban]]
id = "dynamic"
names = ["builtins.getattr"]
message = "Use the attribute."
"#;

#[test]
fn a_ban_follows_the_name_through_aliases_but_not_look_alikes() {
    let source = r#"import builtins
from builtins import getattr as g
class Box:
    def getattr(self, name): return name
getattr(1, "a")
builtins.getattr(1, "a")
g(1, "a")
look = getattr
Box().getattr("a")
"getattr(1)"
def inner():
    def getattr(a, b): return b
    return getattr(1, 2)
"#;
    assert_eq!(
        findings(&[("guardlint.toml", BAN), ("a.py", source)]),
        [
            "5 local/dynamic",
            "6 local/dynamic",
            "7 local/dynamic",
            "8 local/dynamic"
        ]
    );
}

#[test]
fn a_ban_follows_a_name_re_exported_under_another_name() {
    assert_eq!(
        findings(&[
            ("guardlint.toml", BAN),
            ("compat.py", "from builtins import getattr as read\n"),
            ("a.py", "from compat import read\nread(1, 'a')\n"),
        ]),
        ["2 local/dynamic"]
    );
}

#[test]
fn a_method_ban_follows_the_type() {
    let config = r#"
select = []
[[ban]]
id = "commit"
names = ["sqlite3.Connection.commit"]
message = "Use the transaction helper."
"#;
    let source = r#"import sqlite3
class Mine(sqlite3.Connection): ...
class Repo:
    def commit(self): ...
def f(a: sqlite3.Connection, b: Mine, c: Repo, d, e: sqlite3.Connection | None):
    a.commit()
    b.commit()
    c.commit()
    d.commit()
    if e: e.commit()
sqlite3.connect("x").commit()
"#;
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        [
            "6 local/commit",
            "7 local/commit",
            "9 local/commit",
            "10 local/commit",
            "11 local/commit"
        ]
    );
    let relaxed = config.replace("message", "unknown = \"ignore\"\nmessage");
    assert_eq!(
        findings(&[("guardlint.toml", &relaxed), ("a.py", source)]),
        [
            "6 local/commit",
            "7 local/commit",
            "10 local/commit",
            "11 local/commit"
        ]
    );
}

#[test]
fn a_module_ban_covers_every_way_to_import_it() {
    let config = r#"
select = []
[[ban]]
id = "xml"
names = ["xml.etree"]
message = "Use defusedxml."
"#;
    let source = "import xml.etree.ElementTree as E\nfrom xml.etree import ElementTree\n\
                  from xml import etree\nimport xml.dom\nfrom . import etree\n";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["1 local/xml", "2 local/xml", "3 local/xml"]
    );
}

#[test]
fn a_ban_on_a_package_that_is_not_installed_uses_import_names_and_says_so() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[[ban]]\nid = 'web'\nnames = ['nosuchpkg.api.get']\nmessage = 'No.'\n",
        ),
        (
            "a.py",
            "import nosuchpkg.api\nimport nosuchpkg.api as n\nfrom nosuchpkg.api import get as g\n\
             nosuchpkg.api.get()\nn.get()\ng()\nn.post()\n",
        ),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert!(
        outcome.err.contains("`nosuchpkg` is not installed"),
        "{}",
        outcome.err
    );
    assert!(outcome.out.contains("3 problems"), "{}", outcome.out);
}

#[test]
fn a_ban_on_a_package_in_the_project_environment_follows_types() {
    let config =
        "select = []\n[[ban]]\nid = 'web'\nnames = ['webby.Session.get']\nmessage = 'No.'\n";
    let library = "class Session:\n    def get(self): ...\ndef open() -> Session: ...\n";
    let packages = if cfg!(windows) {
        ".venv/Lib/site-packages/webby/__init__.py"
    } else {
        ".venv/lib/python3.12/site-packages/webby/__init__.py"
    };
    let python = if cfg!(windows) {
        ".venv/Scripts/python.exe"
    } else {
        ".venv/bin/python"
    };
    assert_eq!(
        findings(&[
            ("guardlint.toml", config),
            (".venv/pyvenv.cfg", "home = .\nversion = 3.12.0\n"),
            (python, ""),
            (packages, library),
            ("a.py", "import webby\nwebby.open().get()\n"),
        ]),
        ["2 local/web"]
    );
}

#[test]
fn patterns_and_text_rules_find_shapes_and_comments() {
    let config = r#"
select = []
[[pattern]]
id = "swallow"
match = """
try:
    $$$BODY
except $ERROR:
    pass
"""
message = "Handle it."
[[text]]
id = "compat"
regex = "(?i)backwards? compat"
in = "comments"
message = "Delete it."
"#;
    let source = "try:\n    a()\n    b()\nexcept ValueError:\n    pass\n\
                  x = 'backwards compat'  # Backward compat\n";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["1 local/swallow", "6 local/compat"]
    );
}

#[test]
fn exceptions_need_a_reason_a_known_rule_and_a_match() {
    let source = r#"getattr(1, "a")  # guardlint: ignore[local/dynamic] plugin loading
# guardlint: ignore[local/dynamic] next line of code

getattr(1, "a")
getattr(1, "a")  # guardlint: ignore[local/dynamic]
getattr(1, "a")  # guardlint: ignore
x = 1  # guardlint: ignore[local/dynamic] nothing here
x = 1  # guardlint: ignore[local/typo] no such rule
"#;
    assert_eq!(
        findings(&[("guardlint.toml", BAN), ("a.py", source)]),
        [
            "5 guardlint/bad-ignore",
            "6 local/dynamic",
            "6 guardlint/bad-ignore",
            "7 guardlint/unused-ignore",
            "8 guardlint/bad-ignore"
        ]
    );
}

#[test]
fn exceptions_can_be_listed_with_their_reasons() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        (
            "a.py",
            "getattr(1, 'a')  # guardlint: ignore[local/dynamic] - plugin loading\n",
        ),
    ]);
    let outcome = run(folder.path(), &["exceptions"]);
    assert_eq!(
        (outcome.code, outcome.out.as_str()),
        (
            0,
            "a.py:1: local/dynamic: plugin loading\n1 exception in 1 file\n"
        )
    );
}

#[test]
fn a_rule_can_be_allowed_in_some_paths_and_have_its_own_message() {
    let config = format!(
        "{BAN}\n[rules.\"local/dynamic\"]\nallow-in = [\"plugins\", \"*_loader.py\"]\nmessage = \"Ask first.\"\n"
    );
    let folder = project(&[
        ("guardlint.toml", &config),
        ("plugins/a.py", "getattr(1, 'a')"),
        ("the_loader.py", "getattr(1, 'a')"),
        ("b.py", "getattr(1, 'a')"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert!(
        outcome.out.contains("1 problem in 3 files"),
        "{}",
        outcome.out
    );
    assert!(
        outcome.out.contains("local/dynamic: Ask first."),
        "{}",
        outcome.out
    );
}

#[test]
fn mistakes_in_the_configuration_are_errors() {
    for (config, expected) in [
        (
            "[[ban]]\nid='x'\nnames=['builtins.getatr']\nmessage=''",
            "does not exist",
        ),
        (
            "[[ban]]\nid='x'\nnames=['get attr']\nmessage=''",
            "not a dotted Python name",
        ),
        ("[[ban]]\nid='x'\nnames=['json.loads']\nmesage=''", "mesage"),
        (
            "[[pattern]]\nid='x'\nmatch='def ('\nmessage=''",
            "not valid Python",
        ),
        ("[[text]]\nid='x'\nregex='('\nmessage=''", "text rule `x`"),
        ("[rules.\"local/none\"]\n", "does not exist"),
        ("ignore = ['typo']", "not a rule or a plugin"),
        ("selct = []", "selct"),
    ] {
        let folder = project(&[("guardlint.toml", config), ("a.py", "")]);
        let outcome = run(folder.path(), &["check"]);
        assert_eq!(outcome.code, 2, "{config}: {}", outcome.out);
        assert!(outcome.err.contains(expected), "{config}: {}", outcome.err);
    }
}

#[test]
fn a_file_that_cannot_be_parsed_is_reported() {
    assert_eq!(
        findings(&[("guardlint.toml", BAN), ("a.py", "x = 1\ndef (\n")]),
        ["2 guardlint/syntax-error"]
    );
}

#[test]
fn examples_are_tests() {
    let config = |bad: &str, good: &str| format!("{BAN}bad = [{bad}]\ngood = [{good}]\n");
    let folder = project(&[("guardlint.toml", &config("'getattr(1, \"a\")'", "'x.a'"))]);
    let outcome = run(folder.path(), &["test", "--select", "local"]);
    assert_eq!(
        (outcome.code, outcome.out.as_str()),
        (0, "2 examples checked, 0 failed\n")
    );

    let folder = project(&[(
        "guardlint.toml",
        &config("'x.a'", "'getattr(1, \"a\")', 'def ('"),
    )]);
    let outcome = run(folder.path(), &["test", "--select", "local"]);
    assert_eq!(outcome.code, 1);
    assert!(outcome.out.contains("was not flagged"), "{}", outcome.out);
    assert!(
        outcome.out.contains("was flagged on line 1"),
        "{}",
        outcome.out
    );
    assert!(
        outcome.out.contains("could not be parsed"),
        "{}",
        outcome.out
    );
}

#[test]
fn settings_can_live_in_pyproject_and_are_found_from_a_subfolder() {
    let config = BAN
        .replace("select", "[tool.guardlint]\nselect")
        .replace("[[ban]]", "[[tool.guardlint.ban]]");
    let folder = project(&[("pyproject.toml", &config), ("src/a.py", "getattr(1, 'a')")]);
    let outcome = run(&folder.path().join("src"), &["check", "a.py"]);
    assert_eq!(outcome.code, 1);
    assert!(
        outcome.out.starts_with("src/a.py:1:1: local/dynamic"),
        "{}",
        outcome.out
    );
}

#[test]
fn hidden_and_git_ignored_files_are_skipped() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        (".gitignore", "build/\n"),
        ("build/a.py", "getattr(1, 'a')"),
        (".tox/a.py", "getattr(1, 'a')"),
        ("b.py", ""),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.out, "0 problems in 1 file\n");
}

#[test]
fn json_has_everything_a_tool_needs() {
    let folder = project(&[("guardlint.toml", BAN), ("a.py", "x = getattr(1, 'a')\n")]);
    let outcome = run(folder.path(), &["check", "--format", "json"]);
    let found: serde_json::Value = serde_json::from_str(&outcome.out).unwrap();
    assert_eq!(
        found,
        serde_json::json!([{
            "path": "a.py", "line": 1, "column": 5, "end_line": 1, "end_column": 12,
            "rule": "local/dynamic", "message": "`builtins.getattr` is banned",
            "help": "Use the attribute."
        }])
    );
}

#[test]
fn every_built_in_rule_passes_its_own_examples() {
    let folder = project(&[("guardlint.toml", "")]);
    let outcome = run(folder.path(), &["test"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    assert!(!outcome.out.contains("warning"), "{}", outcome.out);
}

#[test]
fn a_rule_can_have_options() {
    let config = "select = [\"structure\"]\n[rules.\"structure/max-file-lines\"]\nmax = 2\n";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", "x = 1\n\nx = 1\n")]),
        ["1 structure/max-file-lines"]
    );
    let folder = project(&[("guardlint.toml", &config.replace("max =", "maximum ="))]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2);
    assert!(
        outcome.err.contains("no option called `maximum`"),
        "{}",
        outcome.err
    );
}

const PYTHON_PLUGIN: &str = r#"
from guardlint import file_rule, rule
from helper import WORD

print("a plugin may print")

@rule(
    uses=["logging.Logger.info"],
    help="Log the id.",
    bad=["import logging\nclass Patient: ...\nlogging.getLogger().info('x', Patient())"],
    good=["import logging\nlogging.getLogger().info('x', 1)"],
)
def no_patient_in_logs(use):
    """Bans logging a patient."""
    for argument in use.arguments:
        if argument.type == "Patient":
            yield f"{argument.text} is a {WORD}"

@file_rule(help="Name it.")
def no_lambda(file):
    """Bans lambda."""
    import ast
    for node in ast.walk(file.tree):
        if isinstance(node, ast.Lambda):
            yield node, "lambda"
"#;

#[test]
fn rules_can_be_written_in_python() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = ['lint']\n",
        ),
        ("lint/rules.py", PYTHON_PLUGIN),
        ("lint/_helper.py", "raise ValueError('not a plugin')"),
        ("lint/deep/helper.py", ""),
        (
            "src/a.py",
            "import logging\nclass Patient: ...\np = Patient()\nlog = logging.getLogger()\n\
             log.info('é', p, extra=p)\nx = 'é', lambda: 1\nlog.info(1)\n",
        ),
    ]);
    fs::write(folder.path().join("lint/helper.py"), "WORD = 'patient'").unwrap();
    let outcome = run(folder.path(), &["check", "src"]);
    let lines: Vec<&str> = outcome.out.lines().take(3).collect();
    assert_eq!(
        lines,
        [
            "src/a.py:5:1: python/no-patient-in-logs: p is a patient",
            "src/a.py:5:1: python/no-patient-in-logs: p is a patient",
            "src/a.py:6:10: python/no-lambda: lambda",
        ],
        "{}",
        outcome.err
    );
    let outcome = run(
        folder.path(),
        &["test", "--select", "python/no-patient-in-logs"],
    );
    assert_eq!(outcome.out, "2 examples checked, 0 failed\n");
}

#[test]
fn a_python_rule_that_fails_is_an_error_not_a_pass() {
    for (body, expected) in [
        ("1/0", "ZeroDivisionError"),
        (
            "from guardlint import rule\n@rule(uses=['json.loads'], help='')\ndef r(use):\n    'Doc.'\n    raise KeyError('boom')",
            "boom",
        ),
        (
            "from guardlint import rule\n@rule(uses=['json.loads'], help='')\ndef r(use): ...",
            "needs a docstring",
        ),
        ("import os; os._exit(3)", "stopped"),
    ] {
        let folder = project(&[
            ("guardlint.toml", "[python-plugins]\npaths = ['rules.py']\n"),
            ("rules.py", body),
            ("a.py", "import json\njson.loads('')\n"),
        ]);
        let outcome = run(folder.path(), &["check", "a.py"]);
        assert_eq!(outcome.code, 2, "{body}: {}", outcome.out);
        assert!(outcome.err.contains(expected), "{body}: {}", outcome.err);
    }
}

#[test]
fn recorded_violations_pass_until_there_are_more() {
    let folder = project(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    let write = |text: &str| fs::write(folder.path().join("a.py"), text).unwrap();
    assert_eq!(run(folder.path(), &["baseline"]).code, 0);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0);
    assert_eq!(
        outcome.out,
        "0 problems in 1 file, and 1 recorded earlier\n"
    );

    write("getattr(1, 'a')\ngetattr(1, 'b')\n");
    assert_eq!(run(folder.path(), &["check"]).code, 1);
    let outcome = run(folder.path(), &["baseline"]);
    assert_eq!(outcome.code, 2);
    assert!(outcome.err.contains("1 recorded, 2 now"), "{}", outcome.err);
    assert_eq!(run(folder.path(), &["baseline", "--allow-more"]).code, 0);

    write("getattr(1, 'a')\n");
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0);
    assert!(
        outcome.err.contains("Run `guardlint baseline`"),
        "{}",
        outcome.err
    );
}

/// Findings from the built-in rules in one file, selected by plugin or rule.
fn built_in(select: &str, source: &str) -> Vec<String> {
    let config = format!("select = [\"{select}\"]\n");
    findings(&[("guardlint.toml", &config), ("a.py", source)])
}

#[test]
fn code_that_cannot_run_here_is_still_checked() {
    let config = r#"
select = ["typing"]
[[ban]]
id = "no-run"
names = ["subprocess.run"]
message = "Use our wrapper."
"#;
    let source = r#"import subprocess, sys
import typing as t
if sys.version_info < (3, 0):
    x: t.Any = 1
if sys.platform == "nowhere":
    subprocess.run("x")
def f():
    return 1
    t.cast(int, 1)
"#;
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["4 typing/no-any", "6 local/no-run", "9 typing/no-cast"]
    );
}

#[test]
fn a_method_on_a_partly_known_object_is_reported_as_possible() {
    let config = r#"
select = []
[[ban]]
id = "commit"
names = ["sqlite3.Connection.commit"]
message = "Use the transaction helper."
"#;
    let source = r"class Repo:
    def commit(self): ...
def f(a, b=None, c: Repo | None = None):
    if a: a.commit()
    b.commit()
    if a is not None:
        a.commit()
    if c: c.commit()
";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["4 local/commit", "5 local/commit", "7 local/commit"]
    );
}

#[test]
fn a_module_ban_follows_relative_imports() {
    let config = r#"
select = []
[[ban]]
id = "internal"
names = ["app.internal"]
message = "Use app.api."
"#;
    let found = findings(&[
        ("guardlint.toml", config),
        ("app/__init__.py", ""),
        ("app/internal.py", "x = 1\n"),
        ("app/other.py", ""),
        (
            "app/a.py",
            "from . import internal\nfrom .internal import x\nfrom . import other\n",
        ),
        ("app/sub/__init__.py", "from ..internal import x\n"),
    ]);
    assert_eq!(
        found,
        ["1 local/internal", "2 local/internal", "1 local/internal"]
    );
}

#[test]
fn a_package_that_is_not_installed_is_followed_through_every_import_of_a_name() {
    let config = r#"
select = []
[[ban]]
id = "loads"
names = ["notinstalled.loads"]
message = "Use json."
"#;
    let source = "try:\n    import notinstalled as j\nexcept ImportError:\n    import json as j\nj.loads('1')\n";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["5 local/loads"]
    );
}

#[test]
fn a_fallback_is_silent_even_when_it_is_built_by_a_call() {
    let source = r#"def f():
    try:
        return a()
    except KeyError:
        return dict()
def g():
    try:
        x = a()
    except KeyError:
        x = Result(ok=False)
def h():
    try:
        x = a()
    except KeyError:
        x = lambda: log()
def logged():
    try:
        return a()
    except KeyError:
        log.warning("no a")
        return dict()
def passed_on():
    try:
        return a()
    except KeyError as error:
        return Result(error)
"#;
    assert_eq!(
        built_in("exceptions", source),
        [
            "4 exceptions/no-silent-fallback",
            "9 exceptions/no-silent-fallback",
            "14 exceptions/no-silent-fallback"
        ]
    );
}

#[test]
fn a_message_stays_on_one_line() {
    let source = "try:\n    a()\nexcept (\n    KeyError,\n    ValueError,\n):\n    pass\n";
    let folder = project(&[
        ("guardlint.toml", "select = [\"exceptions\"]"),
        ("a.py", source),
    ]);
    let out = run(folder.path(), &["check"]).out;
    assert!(
        out.starts_with(
            "a.py:3:1: exceptions/no-swallowed-errors: `( KeyError, ValueError, )` is caught"
        ),
        "{out}"
    );
}

#[test]
fn a_second_directive_is_not_a_reason() {
    let source = r#"a = 1  # type: ignore  # noqa
b = 1  # type: ignore[x]  # noqa: F401
c = 1  # noqa: E501 # pragma: no cover
d = 1  # noqa: ALL
e = 1  # pyright: reportAny=false
f = 1  # mypy: disable-error-code="x"
g = 1  # type: ignore[x]  # noqa: F401  # the stub is out of date
h = 1  # pragma: no cover
i = 1  # type: ignore  # yapf: disable
j = 1  # noqa  # noinspection PyUnresolvedReferences
"#;
    let rule = "typing/no-unexplained-ignore";
    let expected = [1, 2, 3, 4, 5, 6, 9, 10].map(|line| format!("{line} {rule}"));
    assert_eq!(built_in(rule, source), expected);

    let bare = "getattr(1, 'a')  # guardlint: ignore[attributes/no-dynamic-access]  # noqa\n";
    assert_eq!(built_in("attributes", bare), ["1 guardlint/bad-ignore"]);
}

#[test]
fn every_phrase_in_every_docstring_is_found() {
    let source = r#"def f(): """Placeholder."""
class A: "TODO"
def g():
    """TODO: one.

    TODO: two.
    """
def h():
    ("Fine. "
     "TODO")
x = f(
    "TODO")
"#;
    assert_eq!(
        built_in("comments/no-unfinished", source),
        ["1", "2", "4", "6", "10"].map(|line| format!("{line} comments/no-unfinished"))
    );
}

#[test]
fn any_finding_can_be_excepted() {
    let config = r#"
select = ["comments/no-unfinished", "structure"]
[rules."structure/max-file-lines"]
max = 3
"#;
    let source = r#"#!/usr/bin/env python
"""A module."""
# guardlint: ignore[structure/max-file-lines] generated
# guardlint: ignore[comments/no-unfinished] tracked in #1
# TODO: a
x = 1
# TODO: b  # guardlint: ignore[comments/no-unfinished] tracked in #2
x = 1
def f():
    # guardlint: ignore[comments/no-unfinished] tracked in #3
    """Does f.

    TODO: c
    """
def g():
    """Does g.

    TODO: d
    """  # guardlint: ignore[comments/no-unfinished] tracked in #4
"#;
    let files = [("guardlint.toml", config), ("a.py", source)];
    assert_eq!(findings(&files), Vec::<String>::new());
}

#[test]
fn an_exception_covers_no_more_than_it_has_to() {
    let config = "select = []\n[[text]]\nid = \"bad\"\nregex = \"BAD\"\nmessage = \"No.\"\n";
    let ignore = "# guardlint: ignore[local/bad] fine";
    for (source, left) in [
        // At the end of a file.
        ("x = 1\nIGNORE\n# BAD\n", vec![]),
        ("x = 1\nIGNORE\n\n# BAD", vec![]),
        // Only the first comment, and the code.
        ("IGNORE\n# BAD\n# BAD\nBAD = 1\nBAD = 2\n", vec![3, 5]),
        ("IGNORE\n# BAD\n\n# BAD\n", vec![4]),
        (
            "IGNORE\n# guardlint: ignore[local/other] x\n# BAD\n",
            vec![],
        ),
        ("IGNORE\nBAD = 1  IGNORE\nx = 1\nBAD = 1\n", vec![4]),
        // Code next to a long string has its own place for an exception.
        ("f(BAD, '''\n''')  IGNORE\n", vec![1]),
        ("IGNORE\nf('''\n''', BAD)\n", vec![3]),
        ("IGNORE\nf(f'''\n''', BAD)\n", vec![3]),
        ("IGNORE\nf('''\n''', BAD, '''\n''')\n", vec![]),
        ("f('''BAD\nBAD\nBAD''')  IGNORE\n", vec![]),
        // A line that ends with a backslash has none.
        ("x = 'a' \\\n  'BAD' \\\n  'c'  IGNORE\n", vec![]),
        ("IGNORE\nx = 'a' \\\n  'BAD' \\\n  'c'\n", vec![]),
        ("x = BAD + \\\n  BAD + \\\n  1  IGNORE\n", vec![1]),
        (
            "x = '''\n''' \\\n  '''BAD\n''' \\\n  '''\n'''  IGNORE\n",
            vec![],
        ),
        ("IGNORE\nx = 1 + \\\n  BAD \\\n\n", vec![]),
        ("x = BAD + \\\n  1  IGNORE\n", vec![1]),
        ("x = 1\rIGNORE\rBAD = 1\r", vec![]),
        ("IGNORE\nx = (1 +\n  BAD +\n  1)\n", vec![3]),
    ] {
        let found: Vec<String> = findings(&[
            ("guardlint.toml", config),
            ("a.py", &source.replace("IGNORE", ignore)),
        ])
        .into_iter()
        .filter(|found| found.ends_with("local/bad"))
        .collect();
        let left: Vec<String> = left
            .iter()
            .map(|line| format!("{line} local/bad"))
            .collect();
        assert_eq!(found, left, "{source}");
    }
}

#[test]
fn checking_nothing_is_an_error_unless_the_paths_were_given() {
    let folder = project(&[("guardlint.toml", "exclude = [\"*\"]"), ("a.py", "x = 1\n")]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2);
    assert!(outcome.err.contains("no Python files"), "{}", outcome.err);
    // pre-commit names the changed files, and they may all be excluded.
    assert_eq!(run(folder.path(), &["check", "a.py"]).code, 0);
}

#[test]
fn ignore_files_outside_the_repository_do_not_hide_it() {
    let folder = project(&[
        (".git/HEAD", ""),
        (".gitignore", ".worktrees/**\n"),
        (".worktrees/new/.git", "gitdir: elsewhere"),
        (".worktrees/new/.gitignore", "skipped.py\n"),
        (".worktrees/new/skipped.py", "getattr(1, 'a')\n"),
        (".worktrees/new/a.py", "getattr(1, 'a')\n"),
    ]);
    let outcome = run(&folder.path().join(".worktrees/new"), &["check"]);
    assert!(
        outcome.out.ends_with("1 problem in 1 file\n"),
        "{}",
        outcome.out
    );
}

#[test]
fn paths_with_parent_parts_are_the_same_file() {
    let folder = project(&[
        ("guardlint.toml", "exclude = [\"old\"]"),
        ("old/a.py", "getattr(1, 'a')\n"),
        ("b.py", "x = 1\n"),
    ]);
    let outcome = run(
        folder.path(),
        &["check", "old/../b.py", "b.py", "old/../old/a.py"],
    );
    assert_eq!(outcome.out, "0 problems in 1 file\n");
}

#[test]
fn a_ban_on_a_bare_builtin_says_what_to_write() {
    let config = BAN.replace("builtins.getattr", "getattr");
    let folder = project(&[("guardlint.toml", &config), ("a.py", "x = 1\n")]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2);
    assert!(
        outcome.err.contains("`builtins.getattr`"),
        "{}",
        outcome.err
    );
}

#[test]
fn a_record_with_nothing_left_in_a_file_says_so() {
    let folder = project(&[
        ("guardlint.toml", ""),
        ("a.py", "getattr(1, 'a')\n"),
        ("b.py", "getattr(1, 'a')\n"),
    ]);
    assert_eq!(run(folder.path(), &["baseline"]).code, 0);
    assert_eq!(run(folder.path(), &["check"]).err, "");
    fs::write(folder.path().join("a.py"), "x = 1\n").unwrap();
    assert!(run(folder.path(), &["check"]).err.contains("are gone"));
    // This run says nothing about `a.py`, or about the rule.
    assert_eq!(run(folder.path(), &["check", "b.py"]).err, "");
    assert_eq!(run(folder.path(), &["check", "--select", "typing"]).err, "");
    fs::remove_file(folder.path().join("a.py")).unwrap();
    assert!(run(folder.path(), &["check"]).err.contains("are gone"));

    assert_eq!(run(folder.path(), &["baseline"]).code, 0);
    fs::write(folder.path().join("c.py"), "x = 1\n").unwrap();
    for config in ["exclude = [\"b.py\"]", "include = [\"c.py\"]"] {
        fs::write(folder.path().join("guardlint.toml"), config).unwrap();
        let outcome = run(folder.path(), &["check"]);
        assert!(
            outcome.err.contains("are gone"),
            "{config}: {}",
            outcome.err
        );
    }
}

const PLUGIN: &str = r#"
from guardlint import file_rule
@file_rule(help="Do not.")
def noisy(file):
    "Bans nothing."
    CODE
"#;

fn run_plugin(code: &str) -> Outcome {
    run_plugin_on("x = 1\n", code)
}

fn run_plugin_on(source: &str, code: &str) -> Outcome {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = [\"rules.py\"]\n",
        ),
        ("rules.py", &PLUGIN.replace("CODE", code)),
        ("a.py", source),
    ]);
    let outcome = run(folder.path(), &["check", "a.py"]);
    assert!(!folder.path().join("__pycache__").exists());
    outcome
}

#[test]
fn a_plugin_sees_no_type_that_ty_could_not_settle() {
    let rule = r#"
from guardlint import rule
@rule(uses=["builtins.print"], help="Do not.")
def shows(use):
    "Shows a type."
    yield f"<{use.arguments[0].type}>"
"#;
    let source = "class DivergentSeries: ...\nprint(DivergentSeries())\nprint('Divergent')\n";
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = [\"rules.py\"]\n",
        ),
        ("rules.py", rule),
        ("a.py", source),
    ]);
    let out = run(folder.path(), &["check", "a.py"]).out;
    assert!(out.contains("<DivergentSeries>"), "{out}");
    assert!(out.contains("<Literal[\"Divergent\"]>"), "{out}");
}

#[test]
fn a_python_rule_that_raises_anything_ends_the_run() {
    let thread = "\n    import threading, time\n    threading.Thread(target=time.sleep, args=(60,)).start()\n    raise KeyboardInterrupt";
    let start = std::time::Instant::now();
    let outcome = run_plugin(thread);
    let no_output = thread.replace("raise Key", "import sys; sys.stderr = None\n    raise Key");
    assert_eq!(run_plugin(&no_output).code, 2);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    assert!(outcome.err.contains("KeyboardInterrupt"), "{}", outcome.err);
    assert!(start.elapsed().as_secs() < 30, "it waited for the thread");
}

#[test]
fn a_python_rule_cannot_hang_the_run_or_leave_the_file() {
    let outcome = run_plugin("input()");
    assert_eq!(outcome.code, 2);
    assert!(outcome.err.contains("EOFError"), "{}", outcome.err);

    let thread = "import threading, time; threading.Thread(target=time.sleep, args=(600,)).start(); yield 1, 'bad'";
    let outcome = run_plugin(thread);
    assert_eq!(outcome.code, 1);
    assert!(outcome.out.starts_with("a.py:1:1: python/noisy: bad"));

    for line in ["0", "-1", "3"] {
        let outcome = run_plugin(&format!("yield {line}, 'bad'"));
        assert_eq!(outcome.code, 2, "{line}");
        assert!(outcome.err.contains("has no line"), "{}", outcome.err);
    }
}

#[test]
fn python_plugins_without_a_rule_are_an_error() {
    let folder = project(&[
        (
            "guardlint.toml",
            "[python-plugins]\npaths = [\"rules.py\"]\n",
        ),
        ("rules.py", "def forgot_the_decorator(use): ...\n"),
        ("a.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2);
    assert!(outcome.err.contains("no rules"), "{}", outcome.err);
}

#[test]
fn classes_are_read_through_their_constructor() {
    let source = r"class A:
    def __new__(cls):
        this = super().__new__(cls)
        this.a = this.b = 1
        return this
    def __init_subclass__(cls):
        cls.x = cls.y = 1
    def load(self):
        self.a = 2
";
    assert_eq!(
        built_in("attributes/no-defined-outside-init", source),
        Vec::<String>::new()
    );
    let config =
        "select = [\"structure\"]\n[rules.\"structure/max-instance-attributes\"]\nmax = 1\n";
    let folder = project(&[("guardlint.toml", config), ("a.py", source)]);
    let out = run(folder.path(), &["check"]).out;
    assert!(out.contains("`A` has 2 attributes"), "{out}");
}

#[test]
fn a_byte_order_mark_is_not_part_of_the_code() {
    let config = "select = []\n[[text]]\nid = \"start\"\nregex = \"^x\"\nmessage = \"No.\"\n";
    let ignored = "\u{feff}# guardlint: ignore[local/start] fine\nx = 1\n";
    for (source, lines) in [
        (
            "\u{feff}x = 1\nx = 2\n",
            vec!["1 local/start", "2 local/start"],
        ),
        (ignored, vec![]),
    ] {
        assert_eq!(
            findings(&[("guardlint.toml", config), ("a.py", source)]),
            lines
        );
    }
    let outcome = run_plugin_on(
        "\u{feff}x = lambda: 1\n",
        "yield file.tree.body[0].value, file.source[0]",
    );
    assert!(
        outcome.out.starts_with("a.py:1:5: python/noisy: x"),
        "{}{}",
        outcome.out,
        outcome.err
    );
}

#[test]
fn a_text_rule_finds_the_end_of_a_windows_line() {
    let config = "select = []\n[[text]]\nid = \"end\"\nregex = \"foo$\"\nmessage = \"No.\"\n";
    assert_eq!(
        findings(&[
            ("guardlint.toml", config),
            ("a.py", "x = 1  # foo\r\ny = 1\r\n")
        ]),
        ["1 local/end"]
    );
}

#[test]
fn a_closed_pipe_is_not_an_error() {
    use std::process::Stdio;
    let folder = project(&[
        ("guardlint.toml", ""),
        ("a.py", &"getattr(1, 'a')\n".repeat(5000)),
    ]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_guardlint"))
        .arg("check")
        .current_dir(folder.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    assert_eq!(String::from_utf8(output.stderr).unwrap(), "");
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn rules_that_ruff_or_pyrefly_has_are_off_until_asked_for() {
    let source = "from typing import Any\nx: Any = 1\n";
    assert_eq!(
        findings(&[("guardlint.toml", ""), ("a.py", source)]),
        Vec::<String>::new()
    );
    assert_eq!(
        findings(&[
            ("guardlint.toml", "extend-select = [\"typing/no-any\"]"),
            ("a.py", source)
        ]),
        ["2 typing/no-any"]
    );
}

#[test]
fn a_finding_inside_a_long_f_string_can_be_excepted() {
    let config = "select = []\n[[text]]\nid = \"secret\"\nregex = \"SECRET\"\nmessage = \"No.\"\n";
    let source = r#"x = 1
# guardlint: ignore[local/secret] an example
a = f"""
    SECRET {x}
"""
b = f"""
    {f'''
    SECRET {x}
    '''}
"""  # guardlint: ignore[local/secret] an example
c = f"""
    SECRET
"""
"#;
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["12 local/secret"]
    );
}

#[test]
fn a_broken_pyproject_above_the_project_is_an_error_only_when_it_is_about_guardlint() {
    for (above, code) in [("[project\n", 1), ("[tool.guardlint\n", 2)] {
        let folder = project(&[
            ("pyproject.toml", above),
            ("a/pyproject.toml", "[project]\nname = \"a\"\n"),
            ("a/a.py", "getattr(1, 'x')\n"),
        ]);
        let outcome = run(&folder.path().join("a"), &["check"]);
        assert_eq!(outcome.code, code, "{}{}", outcome.out, outcome.err);
    }
}

#[test]
fn a_configuration_given_through_a_parent_folder_works_the_same() {
    let config = format!("{BAN}\n[rules.\"local/dynamic\"]\nallow-in = [\"pkg/old.py\"]\n");
    let folder = project(&[
        ("guardlint.toml", &config),
        ("pkg/old.py", "getattr(1, 'x')\n"),
        ("pkg/deep/recorded.py", "getattr(1, 'x')\n"),
    ]);
    assert_eq!(run(folder.path(), &["baseline"]).code, 0);
    let inside = folder.path().join("pkg/deep");
    let outcome = run(
        &inside,
        &["check", "--config", "../../guardlint.toml", ".."],
    );
    assert_eq!(
        outcome.out, "0 problems in 2 files, and 1 recorded earlier\n",
        "{}",
        outcome.err
    );
}

#[test]
fn a_star_in_a_path_stays_in_one_folder() {
    let files = [
        ("pkg/a.py", "getattr(1, 'x')\n"),
        ("pkg/deep/b.py", "getattr(1, 'x')\n"),
    ];
    for (exclude, count) in [
        ("pkg/*.py", 1),
        ("pkg/**/*.py", 0),
        ("*/*.py", 1),
        ("**/b.py", 1),
        ("p*", 0),
    ] {
        let folder = project(&files);
        fs::write(
            folder.path().join("guardlint.toml"),
            format!("exclude = [\"{exclude}\"]"),
        )
        .unwrap();
        let outcome = run(folder.path(), &["check", "pkg/a.py", "pkg/deep/b.py"]);
        assert_eq!(
            outcome.out.matches("no-dynamic-access: `").count(),
            count,
            "{exclude}"
        );
    }
}

#[test]
fn a_module_that_hides_the_standard_library_is_not_an_error() {
    let own = "def mine(): ...\n";
    let source = "import operator\nfrom operator import attrgetter as g\noperator.attrgetter('a')\ng('a')\noperator.mine()\n";
    let folder = project(&[
        ("guardlint.toml", ""),
        ("operator.py", own),
        ("a.py", source),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    assert!(
        outcome.err.contains("its own module `operator`"),
        "{}",
        outcome.err
    );
    assert!(!outcome.err.contains("not installed"), "{}", outcome.err);
    assert_eq!(outcome.out.matches("a.py:3:").count(), 1, "{}", outcome.out);
    assert_eq!(outcome.out.matches("a.py:4:").count(), 1, "{}", outcome.out);
    assert_eq!(outcome.out.matches("a.py:5:").count(), 0, "{}", outcome.out);
    // A misspelt name is still an error.
    for (name, code) in [
        ("mine.nothing", 2),
        ("queue.Quue", 2),
        ("queue.Queue", 0),
        ("queue.Queue.get", 0),
        ("xml.etree.ElementTree.parse", 0),
        ("xml.etree.ElementTree.prase", 2),
    ] {
        let config = BAN.replace("builtins.getattr", name);
        let folder = project(&[
            ("guardlint.toml", &config),
            ("mine.py", own),
            ("queue.py", own),
            ("xml.py", own),
        ]);
        assert_eq!(run(folder.path(), &["check"]).code, code, "{name}");
    }
}

#[test]
fn a_subproject_without_settings_uses_the_ones_above_it() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("packages/a/pyproject.toml", "[project]\nname = \"a\"\n"),
        ("packages/a/a.py", "getattr(1, 'x')\n"),
        (
            "packages/b/pyproject.toml",
            "[tool.guardlint]\nselect = []\n",
        ),
        ("packages/b/b.py", "getattr(1, 'x')\n"),
    ]);
    let inside = run(&folder.path().join("packages/a"), &["check"]);
    assert_eq!(inside.code, 1, "{}{}", inside.out, inside.err);
    assert!(
        inside.out.contains("packages/a/a.py:1:1:"),
        "{}",
        inside.out
    );
    let own = run(&folder.path().join("packages/b"), &["check"]);
    assert_eq!(own.code, 0, "{}{}", own.out, own.err);
}

#[test]
fn a_ban_holds_where_the_file_gives_the_name_another_meaning() {
    let cases: [(&str, &[usize]); 14] = [
        (
            "import functools\ngetattr = functools.partial(getattr, 1)\ngetattr('x')\n",
            &[2],
        ),
        ("getattr = getattr\ngetattr(1, 'x')\n", &[1, 2]),
        ("class A:\n    getattr = getattr\n", &[2]),
        ("getattr(1, 'x')\ngetattr = None\n", &[1]),
        // Either one may be meant after the `if`.
        (
            "import sys\nif sys.argv:\n    getattr = len\ngetattr(1, 'x')\n",
            &[4],
        ),
        (
            "def f(getattr=getattr):\n    return getattr(1, 'x')\n",
            &[1, 2],
        ),
        // Code that never runs here has no types, so what the name was assigned decides.
        (
            "import sys\ngetattr = getattr\nif sys.version_info < (3, 0):\n    getattr(1, 'x')\n",
            &[2, 4],
        ),
        (
            "import sys\nif sys.version_info < (3, 0):\n    getattr = getattr\n    getattr(1, 'x')\n",
            &[3, 4],
        ),
        (
            "import sys\ndef getattr(a, b): ...\nif sys.version_info < (3, 0):\n    getattr(1, 'x')\n",
            &[],
        ),
        (
            "import sys\ngetattr = len\nif sys.version_info < (3, 0):\n    getattr('x')\n",
            &[],
        ),
        // ty gives both uses the same type, so the last one is reported too, to not miss the first.
        (
            "def f():\n    global getattr\n    getattr(1, 'x')\n    getattr = len\n    getattr('x')\n",
            &[3, 5],
        ),
        // These are never the builtin.
        ("def getattr(a, b): ...\ngetattr(1, 'x')\n", &[]),
        ("def f(getattr):\n    getattr(1, 'x')\n", &[]),
        ("def f():\n    getattr = len\n    getattr('x')\n", &[]),
    ];
    for (source, lines) in cases {
        let found = findings(&[("guardlint.toml", BAN), ("a.py", source)]);
        let expected: Vec<String> = lines
            .iter()
            .map(|line| format!("{line} local/dynamic"))
            .collect();
        assert_eq!(found, expected, "{source}");
    }
}
