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
        ("guardlint.toml", &BAN.replace("select = []", "")),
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
            "[tool.guardlint]\nselect = [\"comments\"]\n",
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

#[test]
fn a_project_is_checked_with_its_own_settings_from_outside() {
    let folder = project(&[
        ("one/guardlint.toml", BAN),
        ("one/src/a.py", "getattr(1, 'a')\nhasattr(1, 'a')\n"),
        ("two/guardlint.toml", BAN),
        ("two/a.py", "x = 1\n"),
        ("loose.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check", "one/src"]);
    assert_eq!(outcome.code, 1);
    assert!(
        outcome.out.starts_with("src/a.py:1:1: local/dynamic")
            && outcome.out.ends_with("1 problem in 1 file\n"),
        "{}",
        outcome.out
    );
    assert!(outcome.err.contains("guardlint.toml"), "{}", outcome.err);
    // Another project's settings do not hide it either.
    let outcome = run(&folder.path().join("two"), &["check", "../one"]);
    assert!(outcome.out.contains("local/dynamic"), "{}", outcome.out);
    // One run has one set of rules, and a file must not be judged by what it is checked with.
    for other in ["two", "loose.py"] {
        let outcome = run(folder.path(), &["check", "one", other]);
        assert_eq!(outcome.code, 2);
        assert!(
            outcome.err.contains("--config") && outcome.err.contains(other),
            "{}",
            outcome.err
        );
    }
}

#[test]
fn settings_that_a_run_passes_over_are_named() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("inner/pyproject.toml", "[tool.guardlint]\nselect = []\n"),
        ("inner/a.py", "getattr(1, 'a')\n"),
        ("b.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check", "inner/a.py"]);
    assert_eq!(outcome.code, 1);
    assert!(outcome.err.contains("not used"), "{}", outcome.err);
    // A path that does not exist is not one without settings.
    let outcome = run(folder.path(), &["check", "inner/a.py", "typo.py"]);
    assert!(outcome.err.contains("no such file"), "{}", outcome.err);
    // The settings of the current folder are the ones passed over here.
    let outcome = run(&folder.path().join("inner"), &["check", ".."]);
    assert_eq!(outcome.code, 1);
    assert!(outcome.err.contains("not used"), "{}", outcome.err);
    assert_eq!(run(folder.path(), &["check", "b.py"]).err, "");
}

#[test]
fn github_paths_start_at_the_repository() {
    let folder = project(&[
        (".git/HEAD", ""),
        ("back/guardlint.toml", BAN),
        ("back/a.py", "getattr(1, 'a')\n"),
        ("tools/b.py", "getattr(1, 'a')\n"),
    ]);
    let config = ["--config", "back/guardlint.toml", "--format", "github"];
    for paths in [&["check"][..], &["check", "back", "tools"]] {
        let outcome = run(folder.path(), &[paths, &config].concat());
        assert!(
            outcome.out.starts_with("::error file=back/a.py,"),
            "{}",
            outcome.out
        );
        assert_eq!(
            outcome.out.contains("file=tools/b.py,"),
            paths.len() > 1,
            "{}",
            outcome.out
        );
    }
    let outcome = run(
        &folder.path().join("tools"),
        &[
            "check",
            "--config",
            "../back/guardlint.toml",
            "--format",
            "github",
        ],
    );
    assert!(
        outcome.out.starts_with("::error file=back/a.py,"),
        "{}",
        outcome.out
    );
}

#[test]
fn an_exception_above_a_statement_covers_all_of_it_but_not_its_body() {
    let source = r#"# guardlint: ignore[local/dynamic] one statement
call(
    getattr(1, "a"),

    getattr(1, "b"),
)
getattr(1, "c")
# guardlint: ignore[local/dynamic] the function and its decorators
@first(getattr)
# a comment
@second(
    getattr,
)
def outer(
    a=getattr,
):
    getattr(1, "d")
    return [
        1,
        # guardlint: ignore[local/dynamic] inside a statement, only the next line
        getattr(1, "e"),
        getattr(1, "f"),
    ]
@first
# guardlint: ignore[local/dynamic] after a decorator
def other(a=getattr):
    # guardlint: ignore[local/dynamic] the header
    if getattr(
        1, "g"
    ) and getattr(1, "h"):
        getattr(1, "i")
"#;
    assert_eq!(
        findings(&[("guardlint.toml", BAN), ("a.py", source)]),
        [
            "7 local/dynamic",
            "17 local/dynamic",
            "22 local/dynamic",
            "31 local/dynamic"
        ]
    );
}

#[test]
fn an_exception_above_a_decorator_covers_the_class() {
    let config = r#"
select = ["structure"]
[rules."structure/max-instance-attributes"]
max = 1
"#;
    let source = r"# guardlint: ignore[structure/max-instance-attributes] mirrors the table
@register
class Row:
    def __init__(self):
        self.a = 1
        self.b = 2
";
    let files = [("guardlint.toml", config), ("a.py", source)];
    assert_eq!(findings(&files), Vec::<String>::new());
}

#[test]
fn an_exception_above_the_last_statement_says_nothing_about_what_ends_there() {
    let config = r#"
select = []
[[pattern]]
id = "no-if"
match = """
if $A:
    $$$B
"""
message = "Do not."
"#;
    let source = r"if a:
    x = 1
    # guardlint: ignore[local/no-if] the inner one
    if b(
        1,
    ): pass
";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["1 local/no-if"]
    );
}

#[test]
fn path_patterns_that_match_nothing_are_named() {
    let config = format!(
        r#"exclude = ["odl", "old/*.py", "present"]
{BAN}
[rules."local/dynamic"]
allow-in = ["a.py", "**/laoder.py"]
[rules."attributes/no-dynamic-access"]
allow-in = ["off/**"]
"#
    );
    let folder = project(&[
        ("guardlint.toml", &config),
        ("a.py", "getattr(1, 'a')\n"),
        ("old/a.py", "x = 1\n"),
        ("present/notes.txt", ""),
    ]);
    for arguments in [&["check"][..], &["check", "."], &["baseline"]] {
        let err = run(folder.path(), arguments).err;
        assert!(
            err.contains("`odl`") && err.contains("`**/laoder.py`"),
            "{err}"
        );
        assert_eq!(err.lines().count(), 2, "{err}");
    }
    // Part of the project says nothing about the rest.
    assert_eq!(run(folder.path(), &["check", "a.py"]).err, "");
    // `include` leaves files out, but pre-commit can still name them.
    let config = r#"
include = ["src"]
exclude = ["tests/gen_*.py", "**/node_modules", "**/.venv", "web/.venv/**", "*/*.log"]
[rules."attributes/no-dynamic-access"]
allow-in = ["tests/*_loader.py"]
"#;
    let folder = project(&[
        ("guardlint.toml", config),
        ("src/a.py", ""),
        ("tests/gen_a.py", ""),
        ("tests/a_loader.py", ""),
        (".gitignore", "node_modules\n*.log\n"),
        ("web/node_modules/a.py", ""),
        ("web/.venv/a.py", ""),
        ("web/a.log", ""),
    ]);
    assert_eq!(run(folder.path(), &["check"]).err, "");
}

#[test]
fn the_list_of_exceptions_says_which_files_are_missing_from_it() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("a.py", "x = 1  # guardlint: ignore[local/dynamic] why\n"),
        ("b.py", "def (  # guardlint: ignore[local/dynamic] lost\n"),
    ]);
    let outcome = run(folder.path(), &["exceptions"]);
    assert_eq!(outcome.code, 0);
    assert!(
        outcome
            .out
            .contains("1 exception in 2 files, and 1 file could not be checked\n"),
        "{}",
        outcome.out
    );
    assert!(outcome.err.contains("b.py"), "{}", outcome.err);
}

#[test]
fn files_in_a_declared_encoding_are_read_as_python_reads_them() {
    let folder = project(&[("guardlint.toml", BAN)]);
    let write = |name: &str, bytes: &[u8]| fs::write(folder.path().join(name), bytes).unwrap();
    let latin = b"# -*- coding: latin-1 -*-\nx = '\xe9\xe8'; getattr(1, 'a')\n";
    write("a.py", latin);
    write(
        "b.py",
        b"#!/usr/bin/python\n# vim: set fileencoding=shift_jis :\nx = '\x83\x5c'; getattr(1, 'a')\n",
    );
    // Not a declaration: it is on the second line, but the first one holds code.
    write("c.py", b"x = 1\n# coding: latin-1\ny = '\xe9'\n");
    write("d.py", b"# coding: klingon\ny = '\xe9'\n");
    write("e.py", b"# coding: klingon\ngetattr(1, 'a')\n");
    write("f.py", b"# coding: ascii\ny = '\xe9'\n");
    let outcome = run(folder.path(), &["check"]);
    let lines: Vec<&str> = outcome.out.lines().take(6).collect();
    assert!(
        lines[0].starts_with("a.py:2:11: local/dynamic"),
        "{lines:?}"
    );
    assert!(
        lines[1].starts_with("b.py:3:10: local/dynamic"),
        "{lines:?}"
    );
    assert!(
        lines[2].starts_with("c.py:1:1: guardlint/syntax-error") && lines[2].contains("UTF-8"),
        "{lines:?}"
    );
    assert!(lines[3].contains("klingon"), "{lines:?}");
    assert!(lines[4].starts_with("e.py:2:1: local/dynamic"), "{lines:?}");
    assert!(lines[5].contains("ascii"), "{lines:?}");
}

#[test]
fn code_that_is_nested_too_deeply_is_reported_and_the_rest_is_checked() {
    let deep = 100_000;
    let sum = format!("x = 1\ny = {}1\n", "1 + ".repeat(deep));
    let brackets = format!("x = {}1{}\n", "(".repeat(deep), ")".repeat(deep));
    let calls = format!("x = f{}\n", "()".repeat(deep));
    let lambdas = format!("x = {}1\n", "lambda a, b: ".repeat(deep));
    // Long, but not deep.
    let list = format!("x = [{}]\n", "-1, f(2), ".repeat(deep));
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("a.py", &sum),
        ("b.py", &brackets),
        ("c.py", &calls),
        ("d.py", &lambdas),
        ("e.py", &list),
        ("f.py", "from a import x\ngetattr(1, 'a')\n"),
        // Within the limits, this must not run out of stack.
        (
            "g.py",
            &format!(
                "x = {}{}{}\n",
                "max(1, ".repeat(990),
                "-".repeat(9000) + "1",
                ")".repeat(990)
            ),
        ),
        (
            "h.py",
            &format!("x = {}\n", "print + ".repeat(9000) + "print"),
        ),
    ]);
    let outcome = run(folder.path(), &["check"]);
    let lines: Vec<&str> = outcome.out.lines().take(5).collect();
    for (line, path) in lines.iter().zip(["a.py", "b.py", "c.py", "d.py"]) {
        assert!(
            line.starts_with(path) && line.contains("nested too deeply"),
            "{lines:?} {}",
            outcome.err
        );
    }
    assert!(lines[4].starts_with("f.py:2:1: local/dynamic"), "{lines:?}");
}

#[test]
fn an_exception_works_on_the_first_line_of_a_file_with_a_byte_order_mark() {
    let source = "\u{feff}# guardlint: ignore[local/dynamic] why\ngetattr(1, 'a')\n";
    assert_eq!(
        findings(&[("guardlint.toml", BAN), ("a.py", source)]),
        Vec::<String>::new()
    );
}

#[cfg(unix)]
#[test]
fn hidden_and_linked_files_are_checked_only_when_named() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("a.py", ""),
        (".hidden/b.py", "getattr(1, 'a')\n"),
    ]);
    for (from, to) in [(".hidden", "linked"), (".hidden/b.py", "c.py")] {
        std::os::unix::fs::symlink(from, folder.path().join(to)).unwrap();
    }
    assert_eq!(run(folder.path(), &["check"]).out, "0 problems in 1 file\n");
    for path in [".hidden", "linked", "c.py"] {
        let out = run(folder.path(), &["check", path]).out;
        assert!(out.ends_with("1 problem in 1 file\n"), "{path}: {out}");
    }
}

#[test]
fn settings_that_switch_every_rule_off_are_an_error() {
    let ban = BAN.replace("select = []", "ignore = [\"all\"]");
    for config in ["select = []\n", "ignore = [\"all\"]\n", &ban] {
        let folder = project(&[("guardlint.toml", config), ("a.py", "getattr(1, 'a')\n")]);
        for command in ["check", "baseline", "exceptions"] {
            let outcome = run(folder.path(), &[command]);
            assert_eq!(outcome.code, 2, "{command} {config}");
            assert!(
                outcome.err.contains("no rule is running"),
                "{}",
                outcome.err
            );
        }
        assert_eq!(run(folder.path(), &["rules"]).code, 0);
        let chosen = run(folder.path(), &["check", "--select", "attributes"]);
        assert_eq!(chosen.code, 1, "{}", chosen.err);
    }
}

#[test]
fn two_places_with_settings_in_one_folder_are_an_error() {
    let pyproject = "[tool.guardlint]\nselect = [\"attributes\"]\n";
    let folder = project(&[
        ("pyproject.toml", pyproject),
        ("guardlint.toml", ""),
        ("a.py", "getattr(1, 'a')\n"),
        ("sub/b.py", "getattr(1, 'a')\n"),
    ]);
    for arguments in [
        &["check"][..],
        &["check", "sub"],
        &["check", "sub/b.py"],
        &["rules"],
    ] {
        let outcome = run(folder.path(), arguments);
        assert_eq!(outcome.code, 2, "{arguments:?}");
        assert!(
            outcome.err.contains("both have settings"),
            "{}",
            outcome.err
        );
    }
    // Naming one is a choice.
    let named = run(folder.path(), &["check", "--config", "guardlint.toml"]);
    assert_eq!(named.code, 1, "{}", named.err);
    // Other tools' settings are fine, and so are those of a folder further up.
    fs::write(folder.path().join("pyproject.toml"), "[tool.ruff]\n").unwrap();
    assert_eq!(run(folder.path(), &["check"]).code, 1);
    fs::write(folder.path().join("pyproject.toml"), pyproject).unwrap();
    fs::remove_file(folder.path().join("guardlint.toml")).unwrap();
    fs::write(folder.path().join("sub/guardlint.toml"), "").unwrap();
    assert_eq!(run(&folder.path().join("sub"), &["check"]).code, 1);
    // From above, a folder's own settings are not used, whether there is one file or two.
    fs::write(folder.path().join("guardlint.toml"), "").unwrap();
    fs::write(folder.path().join("pyproject.toml"), "").unwrap();
    fs::write(folder.path().join("sub/pyproject.toml"), pyproject).unwrap();
    let outcome = run(folder.path(), &["check", "sub"]);
    assert!(outcome.err.contains("are not used"), "{}", outcome.err);
}

#[test]
fn what_the_settings_switch_off_is_listed_with_the_exceptions() {
    let config = r#"
exclude = ["gen", "old.py"]
ignore = ["comments", "attributes/no-dict-access"]
[rules."attributes/no-dynamic-access"]
allow-in = ["plugins"]
"#;
    let folder = project(&[("guardlint.toml", config), ("a.py", "")]);
    let outcome = run(folder.path(), &["exceptions"]);
    assert_eq!(
        outcome.out,
        "0 exceptions in 1 file\n\nIn the settings:\n  not checked: gen, old.py\n  \
         not running: attributes/no-dict-access, comments/no-compat, comments/no-unfinished, \
         comments/no-change-notes\n  attributes/no-dynamic-access is not running in: plugins\n"
    );
}
