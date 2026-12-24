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
"#;
    let rule = "typing/no-unexplained-ignore";
    let expected: Vec<String> = (1..=6).map(|line| format!("{line} {rule}")).collect();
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
}

const PLUGIN: &str = r#"
from guardlint import file_rule
@file_rule(help="Do not.")
def noisy(file):
    "Bans nothing."
    CODE
"#;

fn run_plugin(code: &str) -> Outcome {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = [\"rules.py\"]\n",
        ),
        ("rules.py", &PLUGIN.replace("CODE", code)),
        ("a.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check", "a.py"]);
    assert!(!folder.path().join("__pycache__").exists());
    outcome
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
    let cases: [(&str, &[usize]); 9] = [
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

/// A ban on each of `names`, one after the other, with the ids `ban0`, `ban1` and so on.
fn bans(names: &[&str]) -> String {
    let mut config = "select = []\n".to_string();
    for (index, name) in names.iter().enumerate() {
        config += &format!("[[ban]]\nid = 'ban{index}'\nnames = ['{name}']\nmessage = 'No.'\n");
    }
    config
}

/// The lines that a ban on `name` reports in `source`. Lines with "possible" have no certain type.
fn banned_lines(name: &str, source: &str) -> Vec<String> {
    let folder = project(&[("guardlint.toml", &bans(&[name])), ("a.py", source)]);
    let outcome = run(folder.path(), &["check"]);
    assert_ne!(outcome.code, 2, "{}", outcome.err);
    outcome
        .out
        .lines()
        .filter_map(|line| {
            let mut parts = line.strip_prefix("a.py:")?.splitn(3, ':');
            let line = parts.next()?;
            let possible = parts.nth(1)?.contains("this may be");
            Some(format!("{line}{}", if possible { " possible" } else { "" }))
        })
        .collect()
}

/// The lines of `source` that end in `# bad`, or in `# possible`.
fn marked_lines(source: &str) -> Vec<String> {
    source
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let line_number = index + 1;
            if line.ends_with("# bad") {
                Some(line_number.to_string())
            } else if line.ends_with("# possible") {
                Some(format!("{line_number} possible"))
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn a_ban_follows_super() {
    let source = r"import sqlite3
from functools import cached_property
class Mine(sqlite3.Connection):
    def commit(self):
        super().commit()  # bad
        super(Mine, self).commit()  # bad
        above = super()
        above.commit()  # bad
        super().rollback()
class Below(Mine):
    def commit(self):
        super().commit()
        super(Mine, self).commit()  # bad
class Repo:
    def commit(self): ...
class Child(Repo, sqlite3.Connection):
    def commit(self):
        super().commit()
class Alone:
    def commit(self):
        super().commit()
";
    assert_eq!(
        banned_lines("sqlite3.Connection.commit", source),
        marked_lines(source)
    );
}

#[test]
fn a_ban_follows_super_to_any_kind_of_attribute() {
    let library = r"from functools import cached_property
class Base:
    limit = 1
    @property
    def size(self): return 1
    @cached_property
    def total(self): return 1
    @classmethod
    def make(cls): ...
";
    for name in ["limit", "size", "total", "make"] {
        let source = format!(
            "import lib\nclass A(lib.Base):\n    @classmethod\n    def x(cls):\n        \
             return super().{name}\n    def y(self):\n        return super().{name}\n"
        );
        assert_eq!(
            findings(&[
                ("guardlint.toml", &bans(&[&format!("lib.Base.{name}")])),
                ("lib.py", library),
                ("a.py", &source),
            ]),
            ["5 local/ban0", "7 local/ban0"],
            "{name}"
        );
    }
}

#[test]
fn a_method_that_may_come_from_an_unknown_base_is_reported_as_possible() {
    let source = r"from mystery import Base
class Mine(Base):
    def save(self):
        self.commit()  # possible
        super().commit()  # possible
    @classmethod
    def make(cls):
        cls.commit()  # possible
class Below(Mine): ...
class Own(Base):
    def commit(self):
        super().commit()  # possible
    def save(self):
        self.commit()
class Alone:
    def save(self):
        self.commit()
def f(a: Mine, b: Below, c: Own, d: Alone, e: Mine | None):
    a.commit()  # possible
    b.commit()  # possible
    c.commit()
    d.commit()
    if e: e.commit()  # possible
";
    assert_eq!(
        banned_lines("sqlite3.Connection.commit", source),
        marked_lines(source)
    );
}

#[test]
fn a_ban_covers_assigning_and_deleting() {
    let source = r"import os
import os as o
os.environ = {}  # bad
o.environ = {}  # bad
del os.environ  # bad
os.environ |= {}  # bad
os.environ: dict = {}  # bad
for os.environ in []: pass  # bad
(os.environ, x) = 1, 2  # bad
environ = {}
class Box:
    def __init__(self): self.environ = 1
def f(box: Box): box.environ = 2
";
    assert_eq!(banned_lines("os.environ", source), marked_lines(source));

    let source = r"import sqlite3
def f(known: sqlite3.Connection, unknown):
    known.row_factory = None  # bad
    del known.row_factory  # bad
    unknown.row_factory = None  # possible
    del unknown.row_factory  # possible
";
    assert_eq!(
        banned_lines("sqlite3.Connection.row_factory", source),
        marked_lines(source)
    );
}

#[test]
fn a_ban_covers_a_subclass_that_assigns_to_the_attribute_itself() {
    let source = r"import sqlite3
class Mine(sqlite3.Connection):
    def __init__(self):
        self.row_factory = None  # bad
        self.commit = print  # bad
        self.other = 1
    def save(self):
        self.commit()
        return self.row_factory  # bad
class Below(Mine):
    def load(self):
        self.row_factory = 1  # bad
";
    let folder = project(&[
        (
            "guardlint.toml",
            &bans(&[
                "sqlite3.Connection.row_factory",
                "sqlite3.Connection.commit",
            ]),
        ),
        ("a.py", source),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(
        outcome.out.matches("is banned").count(),
        marked_lines(source).len(),
        "{}",
        outcome.out
    );
    for line in marked_lines(source) {
        assert!(outcome.out.contains(&format!("a.py:{line}:")), "{line}");
    }
}

#[test]
fn the_assignment_that_creates_a_banned_attribute_is_not_a_use_of_it() {
    assert_eq!(
        findings(&[
            ("guardlint.toml", &bans(&["lib.Box.data"])),
            (
                "lib.py",
                "class Box:\n    def __init__(self):\n        self.data = 1\n"
            ),
            ("a.py", "import lib\nlib.Box().data = 2\n"),
        ]),
        ["2 local/ban0"]
    );
}

#[test]
fn a_module_ban_covers_reaching_it_through_its_parent() {
    let source = r#"import os
import os as o
import json
os.path.join("a")  # bad
o.path  # bad
os.path = 1  # bad
os.getcwd()
json.path
def f(os): os.path
def g(thing): thing.path.join()
"#;
    assert_eq!(banned_lines("os.path", source), marked_lines(source));

    // The import was reported already, and one report for each import is enough.
    let source = "import os.path  # bad\nos.path.join('a')\n";
    assert_eq!(banned_lines("os.path", source), marked_lines(source));
}

#[test]
fn a_module_ban_is_not_about_a_function_with_the_same_name() {
    assert_eq!(
        findings(&[
            ("guardlint.toml", &bans(&["pkg.thing", "pkg.other"])),
            ("pkg/__init__.py", "from .thing import thing\n"),
            ("pkg/thing.py", "def thing(): ...\n"),
            ("pkg/other.py", ""),
            ("a.py", "import pkg\npkg.thing()\npkg.other\n"),
        ]),
        // The first is in a.py, and the second is the import in the package itself.
        ["3 local/ban1", "1 local/ban0"]
    );
}

#[test]
fn a_star_import_from_a_package_that_is_not_installed_brings_the_banned_names() {
    let source = r"from nosuchpkg import *
get()  # bad
api.post()  # bad
api.put()
other()
def f(get): get()
def g(api): api.post()
";
    let folder = project(&[
        (
            "guardlint.toml",
            &bans(&["nosuchpkg.get", "nosuchpkg.api.post"]),
        ),
        ("a.py", source),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(
        outcome.out.matches("is banned").count(),
        2,
        "{}",
        outcome.out
    );
    assert!(outcome.out.contains("a.py:2:1"), "{}", outcome.out);
    assert!(outcome.out.contains("a.py:3:1"), "{}", outcome.out);

    // The star replaces a builtin with the same name.
    let source = "from nosuchpkg import *\nopen('a')  # bad\nprint(1)\n";
    assert_eq!(banned_lines("nosuchpkg.open", source), marked_lines(source));
}

#[test]
fn a_star_import_brings_names_that_the_other_module_renamed() {
    let folder = project(&[
        ("guardlint.toml", &bans(&["builtins.getattr"])),
        ("compat.py", "from builtins import getattr as grab\n"),
        ("again.py", "from compat import *\nfrom loop import *\n"),
        (
            "loop.py",
            "from again import *\nfrom compat import grab as take\n",
        ),
        ("a.py", "from compat import *\ngrab(1, 'x')\n"),
        ("b.py", "from again import *\ngrab(1, 'x')\ntake(1, 'x')\n"),
        ("c.py", "from compat import *\ndef f(grab): grab(1, 'x')\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    for place in ["a.py:2:1", "b.py:2:1", "b.py:3:1"] {
        assert!(outcome.out.contains(place), "{}", outcome.out);
    }
    assert_eq!(
        outcome.out.matches("is banned").count(),
        3,
        "{}",
        outcome.out
    );
}

#[test]
fn importing_a_banned_module_by_its_name_as_text_is_an_import() {
    let source = r#"import builtins
import importlib
import importlib as il
from importlib import import_module
importlib.import_module("subprocess").run("ls")  # bad
il.import_module(name="subprocess")  # bad
import_module("subprocess")  # bad
__import__("subprocess").run("ls")  # bad
builtins.__import__("subprocess")  # bad
importlib.import_module("subprocess2")
importlib.import_module(".subprocess", "pkg")
importlib.import_module(input())
importlib.reload("subprocess")
importlib.__import__("subprocess")  # bad
def f(import_module): import_module("subprocess")
def g(__import__): __import__("subprocess")
"#;
    assert_eq!(banned_lines("subprocess", source), marked_lines(source));
    let source = "__import__('nosuchpkg.api')  # bad\n";
    assert_eq!(banned_lines("nosuchpkg", source), marked_lines(source));
}

#[test]
fn an_import_name_only_counts_where_it_refers_to_the_import() {
    let source = r"from nosuchpkg import get
import nosuchpkg
get()  # bad
def a(get): return get()
def b(nosuchpkg): nosuchpkg.get()
def c():
    get = 1
    return get
def d():
    from other import get
    return get()
def e():
    return get()  # bad
lambda get: get
[get for get in []]
[get for _ in []]  # bad
class K:
    get = 3
    def m(self): return get  # bad
for _ in []:
    get()  # bad
    from nosuchpkg import get as h
    h()  # bad
";
    assert_eq!(banned_lines("nosuchpkg.get", source), marked_lines(source));

    // Another function fills the name in, so it is not clear what it holds.
    let source = "get = None\ndef load():\n    global get\n    from nosuchpkg import get\n\
                  def use():\n    get()  # bad\n";
    assert_eq!(banned_lines("nosuchpkg.get", source), marked_lines(source));
}

/// Checks `source` against its own marks, next to the library `lib.py`.
fn check_marks(name: &str, library: &str, source: &str) {
    check_marks_among(name, &[("lib.py", library)], source);
}

fn check_marks_among(name: &str, others: &[(&str, &str)], source: &str) {
    let config = bans(&[name]);
    let mut files = vec![("guardlint.toml", config.as_str()), ("a.py", source)];
    files.extend(others);
    let folder = project(&files);
    let outcome = run(folder.path(), &["check", "a.py"]);
    let found: Vec<String> = outcome
        .out
        .lines()
        .filter_map(|line| {
            let line_number = line.strip_prefix("a.py:")?.split(':').next()?;
            let possible = line.contains("this may be");
            Some(format!(
                "{line_number}{}",
                if possible { " possible" } else { "" }
            ))
        })
        .collect();
    assert_eq!(
        found,
        marked_lines(source),
        "{name}\n{source}\n{}",
        outcome.err
    );
}

#[test]
fn a_ban_sees_through_generic_bases_and_attributes_made_in_init() {
    let library = "from typing import Generic, TypeVar\nT = TypeVar('T')\n\
                   class New[U]:\n    limit = 1\n    def __init__(self): self.data = 1\n\
                   class Old(Generic[T]):\n    limit = 1\n    def __init__(self): self.data = 1\n";
    for class in ["New", "Old"] {
        let source = format!(
            "import lib\nclass A(lib.{class}[int]):\n    def f(self): super().limit  # bad\n\
             class B(lib.{class}[int]):\n    def f(self): self.limit = 2  # bad\n\
             class C(B):\n    def f(self): self.limit = 2  # bad\n"
        );
        check_marks(&format!("lib.{class}.limit"), library, &source);
        let source = format!(
            "import lib\nclass A(lib.{class}[int]):\n    def f(self):\n        \
             self.data = 2  # bad\n        self.data  # bad\n\
             def g(a: A): a.data = 3  # bad\n"
        );
        check_marks(&format!("lib.{class}.data"), library, &source);
    }
}

#[test]
fn super_looks_in_the_same_order_as_python() {
    let library = "class Meta(type):\n    size = 0\nclass A(metaclass=Meta):\n    limit = 1\n\
                   class B(A): ...\nclass C(A):\n    limit = 2\n    size = 2\n";
    let source = |mark: &str, other: &str| {
        format!(
            "import lib\nclass E(lib.B, lib.C):\n    def f(self):\n        super().limit{mark}\n\
             class F(lib.B):\n    def f(self):\n        super().limit{other}\n\
             class Mix:\n    def f(self):\n        super().limit\n\
             class G(Mix, lib.C):\n    def f(self):\n        super(Mix, self).limit{mark}\n"
        )
    };
    check_marks("lib.C.limit", library, &source("  # bad", ""));
    check_marks("lib.A.limit", library, &source("", "  # bad"));
    let source = "import lib\nclass E(lib.B, lib.C):\n    def f(self): super().size";
    check_marks("lib.Meta.size", library, source);
    check_marks("lib.C.size", library, &format!("{source}  # bad\n"));
}

#[test]
fn assigning_over_an_unknown_base_is_reported_as_possible() {
    let source = r"from typing import Any
from unittest.mock import Mock
from mystery import Base, Meta
class A(Base):
    def __init__(self): self.row_factory = None  # possible
    def f(self): del self.row_factory  # possible
class B(metaclass=Meta):
    def f(self): super().row_factory
class C(Any):
    def f(self): super().row_factory
Mock().row_factory
";
    check_marks("sqlite3.Connection.row_factory", "", source);
}

#[test]
fn a_class_may_assign_to_the_attribute_it_declares() {
    let source = r"class Box:
    data: int
    def __init__(self):
        self.data = 1
    def read(self):
        return self.data  # bad
class Small(Box):
    def __init__(self):
        self.data = 2  # bad
";
    check_marks("a.Box.data", "", source);
}

#[test]
fn a_class_body_can_use_an_import_before_it_binds_the_name() {
    let source = r"import nosuchpkg
from nosuchpkg import get
class A:
    data = get()  # bad
    def get(self): ...
class B:
    get = get  # bad
class C:
    @get  # bad
    def get(self): return 1
class D:
    nosuchpkg = nosuchpkg.get()  # bad
def f(get):
    class E:
        data = get()
        get = 1
";
    check_marks("nosuchpkg.get", "", source);
}

#[test]
fn a_star_import_replaces_what_came_before_it() {
    let source = "def get(): ...\nfrom nosuchpkg import *\nget()  # bad\n";
    check_marks("nosuchpkg.get", "", source);
    let source = "from nosuchpkg import *\nget()  # bad\ndef get(): ...\nget()\n";
    check_marks("nosuchpkg.get", "", source);
    let source = "try:\n    from nosuchpkg import *\nexcept ImportError:\n    \
                  def get(): ...\nget()  # bad\n";
    check_marks("nosuchpkg.get", "", source);
}

#[test]
fn a_star_import_counts_until_the_name_is_surely_replaced() {
    for source in [
        "from nosuchpkg import *\nget = wrap(get)  # bad\nget()\n",
        "from nosuchpkg import *\nif x:\n    get = None\nget()  # bad\n",
        "from nosuchpkg import *\nif x:\n    get = None\nelse:\n    get = 1\nget()\n",
        "from nosuchpkg import *\ntry:\n    get  # bad\nexcept NameError:\n    get = None\n\
         get()  # bad\n",
        "from nosuchpkg import *\nfor get in x:\n    get()\nget()  # bad\n",
        "from nosuchpkg import *\ndef f():\n    get()  # bad\nif x:\n    get = None\n",
        "from nosuchpkg import *\ndef get(): ...\ndef f():\n    get()\n",
        "from nosuchpkg import *\nwith x as get:\n    get()\nget()\n",
        "from nosuchpkg import *\nif x:\n    from json import get\n    get()\n",
        "def get(): ...\nget()\nfrom nosuchpkg import *\n",
    ] {
        check_marks("nosuchpkg.get", "", source);
    }
}

#[test]
fn a_name_replaced_after_a_star_import_is_not_reported() {
    let source = r"import json, sys
from nosuchpkg import *
for get in open('a'):
    print([get + k for k in 'ab'])
    sorted('b', key=lambda k: get)
if __name__ == '__main__':
    get()  # bad
    get = json.loads
    rows = [get(k) for k in 'ab']
    get = json.load
if json:
    def get(): ...
    def inside(): return get()
    class A:
        held = get
    get()
get()  # bad
try:
    get()  # bad
except KeyError as get:
    print([get for k in 'ab'])
match sys.argv:
    case [get]:
        get()
    case _:
        get()  # bad
while json:
    get()  # bad
    get = 1
    get()
get()  # bad
class B:
    get = 1
    held = get
    def f(self): get()  # bad
";
    check_marks("nosuchpkg.get", "", source);
    let source = "from nosuchpkg import *\nclass A:\n    get()  # bad\n    get = 1\n    held = get\n    \
                  def f(self): get()  # bad\n";
    check_marks("nosuchpkg.get", "", source);
    let source = r"from nosuchpkg import *
import json, re
x = y = 1
if x:
    pass
elif get := re.match('a', 'b'):
    get.group()
else:
    get()
z = [get.group() for k in 'ab' if (get := re.match('a', k))]
";
    check_marks("nosuchpkg.get", "", source);
    let source = r"from contextlib import suppress
from nosuchpkg import *
x = y = 1
class get(get):  # bad
    held = get.x  # bad
    other: get
    def f(self) -> get: get()
if x and (get := y):
    get()
";
    check_marks("nosuchpkg.get", "", source);
    let ways_to_replace = [
        "from lib import *",
        "try:\n    from json import get\nexcept ImportError:\n    sys.exit('no json')",
        "try:\n    from json import get\nexcept ImportError:\n    get = None",
        "try:\n    x()\nfinally:\n    get = None",
        "if x:\n    get = 1\nelif y:\n    raise ValueError\nelse:\n    get = 2",
        "with x:\n    get = 1",
        "while True:\n    get = 1\n    if get: break",
        "match x:\n    case 1: get = 1\n    case get: pass",
        "get = False\ndef enable():\n    global get\n    get = True",
        "print(get := 1)",
        "while True:\n    try:\n        get = int(input())\n        break\n    except ValueError:\n        pass",
        "for k in x:\n    pass\nelse:\n    get = 1",
        "if x:\n    get = 1\nelse:\n    assert False",
        "assert (get := x)",
        "if sys.platform == 'no-such-platform':\n    sys.exit('no')\nelse:\n    get = 1",
        "while True:\n    try:\n        break\n    finally:\n        get = 1",
    ];
    for replaced in ways_to_replace {
        let source = format!(
            "import sys\nfrom nosuchpkg import *\nx = y = 1\n{replaced}\nget()\ndef f(): get()\n"
        );
        check_marks("nosuchpkg.get", "def get(): ...\n", &source);
    }
}

#[test]
fn a_star_import_replaces_a_class_for_its_own_methods() {
    let source = r"class get:
    def copy(self): return get()  # bad
try:
    from nosuchpkg import *
except ImportError:
    get()
";
    check_marks("nosuchpkg.get", "", source);
}

#[test]
fn a_star_import_counts_only_where_it_can_have_run() {
    for source in [
        "if x:\n    class get:\n        def copy(self): return get()\n    \
         def f(): return get()\nelse:\n    from nosuchpkg import *\nget()  # bad\n",
        "try:\n    import json\n    class get:\n        def copy(self): return get()\n\
         except ImportError:\n    from nosuchpkg import *\n",
        "try:\n    import json\nexcept ImportError:\n    def get(): return get()\nelse:\n    \
         from nosuchpkg import *\n",
        "match x:\n    case 1:\n        def get(): get()\n    case _:\n        \
         from nosuchpkg import *\n",
        "from nosuchpkg import *\nif sys.platform == 'no-such-platform':\n    pygame.quit()\n    \
         get()  # bad\n",
        "get = None\ntry:\n    from nosuchpkg import *\nexcept ImportError:\n    get()\nelse:\n    \
         sys.exit(1)\nfinally:\n    get()  # bad\n",
        "get = None\nwhile get is None:  # bad\n    try:\n        from nosuchpkg import *\n    \
         except ImportError:\n        pass\nget()  # bad\n",
        "get = None\nwhile True:\n    try:\n        from nosuchpkg import *\n    \
         except ImportError:\n        pass\n    else:\n        break\nget()  # bad\n",
    ] {
        let source = format!("import pygame, sys\n{source}");
        check_marks("nosuchpkg.get", "", &source);
    }
}

#[test]
fn a_name_that_is_only_sometimes_replaced_still_counts() {
    let ways_to_keep = [
        "with suppress(ImportError):\n    from json import get",
        "while True:\n    if x:\n        get = 1\n    else:\n        break",
        "while True:\n    if x: break\n    get = 1",
        "while x:\n    get = 1",
        "if x and (get := y): pass",
        "z = (get := 1) if x else 2",
        "x or (get := 1)",
        "try:\n    get = y()\nexcept ValueError:\n    pass",
        "match x:\n    case 1: get = 1",
        "for k in x:\n    get = 1\n    break\nelse:\n    pass",
        "get: int",
    ];
    for kept in ways_to_keep {
        let source = format!(
            "from contextlib import suppress\nfrom nosuchpkg import *\nx = y = 1\n{kept}\n\
             get()  # bad\ndef f(): get()  # bad\n"
        );
        check_marks("nosuchpkg.get", "", &source);
    }
}

#[test]
fn a_module_ban_holds_where_the_package_may_be_something_else() {
    let source = "try:\n    import json\nexcept ImportError:\n    json = None\n\
                  json.decoder  # bad\n";
    check_marks("json.decoder", "", source);
    let source = "import os\nimport posixpath\ndef f(x):\n    m = os if x else posixpath\n    \
                  m.path  # bad\n";
    check_marks("os.path", "", source);
    let source = "from os import *\npath.join('a')  # bad\ndef f(path): path.join\n";
    check_marks("os.path", "", source);
}

#[test]
fn both_ways_to_import_a_missing_module_count_under_one_name() {
    let source = r"from nosuchpkg import api
def f():
    api.get()  # bad
def g():
    import nosuchpkg.api as api
    api.get()  # bad
";
    check_marks("nosuchpkg.api.get", "", source);
}

#[test]
fn a_class_for_another_platform_keeps_its_bases() {
    let source = r"import sqlite3, sys
from sqlite3 import Connection
class Repo:
    def commit(self): ...
if sys.platform == 'no-such-platform':
    class A(sqlite3.Connection):
        def commit(self):
            super().commit()  # bad
        def save(self):
            super().commit()  # bad
    class B(Connection):
        def save(self):
            self.commit()  # bad
            self.commit = print  # bad
    class C(Repo):
        def save(self):
            self.commit()
            super().commit()
";
    check_marks("sqlite3.Connection.commit", "", source);
    let source = r"import sys
class Browser:
    def __init__(self): self.name = 'x'
if sys.platform == 'no-such-platform':
    class Edge(Browser):
        def show(self): return self.name
";
    check_marks("threading.Thread.name", "", source);
}

#[test]
fn a_class_for_another_platform_finds_its_bases_through_packages() {
    let sub = "class Base:\n    def save(self): ...\nclass Plain: ...\n";
    let source = r"import pkg.sub
import pkg.sub as short
import sys
from pkg import sub
from typing import Generic, List, NamedTuple, Protocol, TypeVar
T = TypeVar('T')
if sys.platform == 'no-such-platform':
    class A(sub.Base):
        def f(self): super().save()  # bad
    class B(pkg.sub.Base):
        def f(self): super().save()  # bad
    class C(short.Base):
        def f(self): super().save()  # bad
    class D(sub.Plain):
        def f(self): super().save()
    class E(Generic[T]):
        def f(self): super().save()
    class F(Protocol[T]):
        def f(self): super().save()
    class G(List[int]):
        def f(self): super().save()
    class H(NamedTuple):
        def f(self): super().save()
    class I(sub.missing):
        def f(self): super().save()  # possible
    def inside():
        class J(sub.Base):
            def f(self): super().save()  # bad
    def shadowed(sub):
        class K(sub.Base):
            def f(self): super().save()  # possible
";
    for init in ["", "from .sub import Plain\n", "from . import sub\n"] {
        let package = [("pkg/__init__.py", init), ("pkg/sub.py", sub)];
        check_marks_among("pkg.sub.Base.save", &package, source);
    }
}

#[test]
fn a_base_class_that_was_tested_keeps_its_type() {
    let library = "class User:\n    limit = 1\n    def save(self): ...\nclass Plain: ...\n";
    let source = r"try:
    from lib import Plain, User
except ImportError:
    Plain = User = None
if Plain:
    class A(Plain):
        def f(self): super().save()
if User:
    class B(User):
        def f(self): super().save()  # bad
if hasattr(Plain, 'x'):
    class C(Plain):
        def f(self): super().save()
class D(Plain or object):
    def f(self): super().save()
def f(unknown):
    if unknown:
        class E(unknown):
            def f(self): super().save()  # possible
";
    check_marks("lib.User.save", library, source);
}

#[test]
fn super_follows_a_base_class_that_is_a_value() {
    let library = "class User:\n    limit = 1\n    def save(self): ...\n\
                   def model() -> type[User]: ...\nMade = type('Made', (User,), {})\n";
    let source = r"import lib
from collections import namedtuple
from typing import TypeVar
T = TypeVar('T')
class A(lib.model()):
    def f(self): super().save()  # bad
def known(cls: type[lib.User]):
    class B(cls):
        def f(self): super().save()  # bad
def unknown(cls: type[T]):
    class C(cls):
        def f(self): super().save()  # possible
class D(lib.Made):
    def f(self): super().save()  # bad
class E(namedtuple('E', 'x')):
    def f(self): super()._replace()
";
    check_marks("lib.User.save", library, source);
    let source = "import lib\nclass D(lib.Made):\n    def f(self): super().limit  # possible\n";
    check_marks("lib.User.limit", library, source);
}

#[test]
fn an_attribute_that_one_base_assigns_may_come_from_the_next() {
    let source = r"import threading
class P:
    def __init__(self): self.name = 'x'
class Q(P, threading.Thread):
    def f(self): return self.name  # bad
class R:
    count: int
    def f(self): self.count = 1
    def g(self): self.count += 1
";
    check_marks("threading.Thread.name", "", source);
    let source = "class R:\n    count: int\n    def f(self): self.count = 1\n    \
                  def g(self): self.count += 1  # bad\n";
    check_marks("a.R.count", "", source);
}
