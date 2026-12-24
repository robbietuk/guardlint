//! Runs the real command on small projects.
#![allow(clippy::unwrap_used, reason = "a broken test should stop at once")]

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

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

/// `line message` for each finding of one built-in rule, with settings for that rule.
fn messages(rule: &str, settings: &str, source: &str) -> Vec<String> {
    let config = format!("select = [\"{rule}\"]\n[rules.\"{rule}\"]\n{settings}\n");
    let folder = project(&[("guardlint.toml", &config), ("a.py", source)]);
    let outcome = run(folder.path(), &["check"]);
    assert_ne!(outcome.code, 2, "{}", outcome.err);
    outcome
        .out
        .lines()
        .filter_map(|line| {
            let (line, rest) = line.strip_prefix("a.py:")?.split_once(':')?;
            let message = rest.split_once(&format!("{rule}: "))?.1;
            Some(format!("{line} {message}"))
        })
        .collect()
}

/// What guardlint says when the settings of a rule are wrong.
fn refused(rule: &str, settings: &str) -> String {
    let config = format!("[rules.\"{rule}\"]\n{settings}\n");
    let folder = project(&[("guardlint.toml", &config), ("a.py", "x = 1\n")]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    outcome.err
}

#[test]
fn a_dynamic_access_says_whether_the_name_is_a_plain_string() {
    let source = r#"import inspect
from operator import attrgetter, methodcaller
getattr(x, "a")
getattr(x, name)
setattr(x, f"_{name}", 1)
hasattr(*pair)
attrgetter("a", name)
methodcaller("save", value, attr=name)
inspect.getattr_static(x, attr=name)
inspect.getattr_static(x, attr="a")
read = getattr
inspect.getattr_static(x, **options)
"#;
    let written =
        |name: &str| format!("`{name}` hides which attribute is used from the type checker");
    let looked_up =
        |name: &str| format!("`{name}` uses an attribute whose name is not a plain string");
    assert_eq!(
        messages("attributes/no-dynamic-access", "", source),
        [
            format!("3 {}", written("getattr")),
            format!("4 {}", looked_up("getattr")),
            format!("5 {}", looked_up("setattr")),
            format!("6 {}", looked_up("hasattr")),
            format!("7 {}", looked_up("operator.attrgetter")),
            format!("8 {}", written("operator.methodcaller")),
            format!("9 {}", looked_up("inspect.getattr_static")),
            format!("10 {}", written("inspect.getattr_static")),
            format!("11 {}", written("getattr")),
            format!("12 {}", looked_up("inspect.getattr_static")),
        ]
    );
}

#[test]
fn errors_can_be_allowed_to_have_a_fallback() {
    let rule = "exceptions/no-silent-fallback";
    let handlers = [
        "except KeyError:",
        "except (KeyError, json.JSONDecodeError):",
        "except* KeyError:",
        "except (KeyError, OSError):",
        "except JSONDecodeError:",
        "except errors.KeyError:",
        "except (KeyError, *more):",
        "except ():",
        "except find():",
        "except:",
    ];
    let lines = |settings: &str| -> Vec<usize> {
        let found = |handler: &&str| {
            let source = format!("try:\n    x = a()\n{handler}\n    x = 1\n");
            !messages(rule, settings, &source).is_empty()
        };
        (0..handlers.len())
            .filter(|n| found(&handlers[*n]))
            .collect()
    };
    assert_eq!(lines(""), (0..handlers.len()).collect::<Vec<_>>());
    assert_eq!(
        lines("allow = [\"KeyError\", \"json.JSONDecodeError\"]"),
        (3..handlers.len()).collect::<Vec<_>>()
    );
    for wrong in ["Key Error", "", "json.", "KeyError()"] {
        let error = refused(rule, &format!("allow = [\"{wrong}\"]"));
        assert!(error.contains("is not the name of an error"), "{error}");
    }
}

#[test]
fn wording_can_be_allowed_in_comments() {
    let source = r#"# Draws on the legacy  Windows console, not the legacy one
"""On legacy
Windows, and for legacy windowsill code."""
# kept for backwards compatibility with legacy Windows
"#;
    let rule = "comments/no-compat";
    let legacy = "“legacy” may mean that old behaviour is being kept";
    let compat = "“backwards compatibility” may mean that old behaviour is being kept";
    assert_eq!(
        messages(rule, "allow = [\"Legacy windows\"]", source),
        [
            format!("1 {legacy}"),
            format!("3 {legacy}"),
            format!("4 {compat}")
        ]
    );
    assert_eq!(messages(rule, "", source).len(), 6);

    let note = "x = 1  # added by the loader\ny = 1  # added: a check\n";
    let rule = "comments/no-change-notes";
    for allow in ["added by the loader", "# added by the loader", "added by"] {
        assert_eq!(
            messages(rule, &format!("allow = [\"{allow}\"]"), note),
            ["2 “added” may describe a change, not the code"]
        );
    }
    assert!(messages(rule, "allow = [\"added\"]", note).is_empty());

    for wrong in ["legcy windows", "", "back-compat"] {
        let error = refused("comments/no-compat", &format!("allow = [\"{wrong}\"]"));
        assert!(
            error.contains("has no wording that this rule reports"),
            "{error}"
        );
    }
}

#[test]
fn an_allowed_phrase_can_start_or_end_with_punctuation() {
    let rule = "comments/no-unfinished";
    for (allow, comment) in [
        ("TODO(", "# TODO(bob): x"),
        ("TODO:", "# TODO:x"),
        ("TODO #", "# TODO #12"),
        ("-hack", "# non-hack"),
        ("sys.XXX", "# the sys.XXX streams"),
    ] {
        let settings = format!("allow = [\"{allow}\"]");
        assert_eq!(messages(rule, "", comment).len(), 1, "{comment}");
        assert!(messages(rule, &settings, comment).is_empty(), "{allow}");
        assert_eq!(messages(rule, &settings, "# a hack, XXX, TODO").len(), 3);
    }
}

#[test]
fn examples_still_pass_with_the_settings_of_a_project() {
    let config = r#"
[rules."exceptions/no-silent-fallback"]
allow = ["KeyError", "OSError", "Exception"]
[rules."comments/no-compat"]
allow = ["legacy", "backwards compatibility"]
[rules."comments/no-unfinished"]
allow = ["TODO", "placeholder"]
[rules."comments/no-change-notes"]
allow = ["no longer", "changed"]
[rules."structure/max-file-lines"]
count = "code"
max = 3
"#;
    let folder = project(&[("guardlint.toml", config)]);
    let outcome = run(folder.path(), &["test"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    assert!(!outcome.out.contains("warning"), "{}", outcome.out);
}

#[test]
fn only_lines_of_code_can_be_counted() {
    let source = r#""""A module.

With a long story.
"""
# A comment

def f():
    """Fine."""
    x = """
    text

    """  # why

    'another string that does nothing'
    return (
        # inside
        f"""{x}

        """
    )
"#;
    let rule = "structure/max-file-lines";
    assert_eq!(
        messages(rule, "max = 9\ncount = \"code\"", source),
        ["1 this file has 10 lines of code, and the limit is 9"]
    );
    assert!(messages(rule, "max = 10\ncount = \"code\"", source).is_empty());
    for count in ["", "count = \"all\""] {
        assert_eq!(
            messages(rule, &format!("max = 9\n{count}"), source),
            ["1 this file has 20 lines, and the limit is 9"]
        );
    }
    let error = refused(rule, "count = \"lines\"");
    assert!(error.contains("bad value for `count`"), "{error}");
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

/// A project whose violations in `a.py` are recorded, and a way to change that file.
fn recorded(config: &str, source: &str) -> (TempDir, impl Fn(&str) + use<>) {
    let folder = project(&[("guardlint.toml", config), ("a.py", source)]);
    let outcome = run(folder.path(), &["baseline", "--allow-more"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    let file = folder.path().join("a.py");
    (folder, move |text: &str| fs::write(&file, text).unwrap())
}

#[test]
fn recorded_violations_pass_until_there_are_more() {
    let (folder, write) = recorded(BAN, "getattr(1, 'a')\n");
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0);
    assert_eq!(
        outcome.out,
        "0 problems in 1 file, and 1 recorded earlier\n"
    );

    write("getattr(1, 'a')\ngetattr(1, 'b')\n");
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1);
    assert!(outcome.out.starts_with("a.py:2:1:"), "{}", outcome.out);
    assert!(
        outcome
            .out
            .ends_with("1 problem in 1 file, and 1 recorded earlier\n"),
        "{}",
        outcome.out
    );
    let outcome = run(folder.path(), &["baseline"]);
    assert_eq!(outcome.code, 2);
    assert!(
        outcome
            .err
            .contains("\n  a.py: local/dynamic: getattr(1, 'b')\n"),
        "{}",
        outcome.err
    );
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

#[test]
fn a_new_violation_cannot_take_the_place_of_a_recorded_one() {
    let (folder, write) = recorded(BAN, "getattr(1, 'a')\n");
    write("getattr(1, 'b')\n");
    assert_eq!(run(folder.path(), &["check"]).code, 1);
    assert_eq!(run(folder.path(), &["baseline"]).code, 2);
}

#[test]
fn the_same_line_in_another_function_is_a_new_violation() {
    let config = "select = [\"exceptions\"]\n";
    let bad = "try: x()\n    except Exception: pass\n";
    let (folder, write) = recorded(
        config,
        &format!("def a():\n    {bad}def b():\n    return 1\n"),
    );
    assert_eq!(run(folder.path(), &["check"]).code, 0);
    write(&format!("def a():\n    return 1\ndef b():\n    {bad}"));
    assert_eq!(run(folder.path(), &["check"]).code, 1);
    assert_eq!(run(folder.path(), &["baseline"]).code, 2);
}

#[test]
fn a_recorded_violation_can_move_within_its_function() {
    let (folder, write) = recorded(BAN, "class A:\n    def f(x):\n        getattr(x, 'a')\n");
    write(
        "import os\n\nclass A:\n    y = 1\n    def f(x):\n        if x:\n            \
         getattr(x,  'a')\n",
    );
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    assert_eq!(outcome.err, "");
}

#[test]
fn a_violation_of_the_whole_file_stays_recorded_when_its_first_line_changes() {
    let config =
        "select = [\"structure/max-file-lines\"]\n[rules.\"structure/max-file-lines\"]\nmax = 2\n";
    let (folder, write) = recorded(config, "a = 1\nb = 1\nc = 1\n");
    write("import os\nb = 1\nc = 1\n");
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    assert!(outcome.out.contains("1 recorded"), "{}", outcome.out);
}

/// Records what is wrong in `before`, and checks that it does or doesn't stand for `after`.
fn assert_recorded(config: &str, before: &str, after: &str, still: bool) {
    let (folder, write) = recorded(config, before);
    assert_eq!(run(folder.path(), &["check"]).code, 0, "{before}");
    write(after);
    let outcome = run(folder.path(), &["check"]);
    let shown = format!("{before}\nthen\n{after}\n{}{}", outcome.out, outcome.err);
    assert_eq!(outcome.code, i32::from(!still), "{shown}");
}

#[test]
fn every_line_of_a_violation_is_recorded() {
    let config = "select = [\"exceptions\"]\n";
    let code = |caught: &str, noise: &str| {
        format!("{noise}try: x()\nexcept (\n    {caught},\n    OSError,\n): pass\n")
    };
    let before = code("KeyError", "");
    assert_recorded(config, &before, &code("KeyError", "y = 1\n"), true);
    assert_recorded(config, &before, &code("Exception", ""), false);
}

#[test]
fn a_change_at_the_end_of_a_long_violation_is_seen() {
    let config = "[[pattern]]\nid = \"f\"\nmatch = \"f($$$_)\"\nmessage = \"No.\"\n";
    let code = |last: &str| format!("f({}\n  {last})\n", "'some text',\n  ".repeat(50));
    let (folder, write) = recorded(config, &code("1"));
    let record = fs::read_to_string(folder.path().join("guardlint-baseline.json")).unwrap();
    assert!(record.len() < 500, "{record}");
    write(&format!("x = 1\n{}", code("1")));
    assert_eq!(run(folder.path(), &["check"]).code, 0);
    write(&code("2"));
    assert_eq!(run(folder.path(), &["check"]).code, 1);
}

#[test]
fn a_comment_at_the_end_of_a_function_belongs_to_it() {
    let config = "select = [\"comments\"]\n";
    let before = "class A:\n    def f():\n        x = 1\n\n        # TODO: finish\n    y = 1\n";
    let after = before.replace("finish\n", "finish\n        return x\n");
    assert_recorded(config, before, &after, true);
    let two = "def f():\n    x = 1\n    # TODO: finish\ndef g():\n    x = 1\n";
    let moved = "def f():\n    x = 1\ndef g():\n    x = 1\n    # TODO: finish\n";
    assert_recorded(config, two, moved, false);
    // This one is after the function, not in it.
    let below = "def f():\n    x = 1\n# TODO: finish\n";
    assert_recorded(config, below, &below.replace("f()", "g()"), true);
}

#[test]
fn a_byte_order_mark_does_not_make_a_violation_new() {
    assert_recorded(BAN, "getattr(1, 'a')\n", "\u{feff}getattr(1, 'a')\n", true);
}

#[test]
fn a_python_rule_that_names_the_first_line_records_its_code() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = [\"rules.py\"]\n",
        ),
        ("rules.py", &PLUGIN.replace("CODE", "yield 1, 'no'")),
        ("a.py", "import os\n"),
    ]);
    assert_eq!(run(folder.path(), &["baseline", "--allow-more"]).code, 0);
    assert_eq!(run(folder.path(), &["check", "a.py"]).code, 0);
    fs::write(folder.path().join("a.py"), "import pickle\n").unwrap();
    assert_eq!(run(folder.path(), &["check", "a.py"]).code, 1);
}

#[test]
fn a_python_rule_that_reports_a_node_outside_the_file_stops_the_run() {
    for (line, end) in [(0, 1), (1, 9), (9, 9)] {
        let node = format!("ast.Name('x', lineno={line}, col_offset=0, end_lineno={end})");
        let outcome = run_plugin(&format!("import ast; yield {node}, 'no'"));
        assert_eq!(outcome.code, 2, "{line} {end} {}", outcome.err);
        assert!(outcome.err.contains("has no line"), "{}", outcome.err);
    }
}

#[test]
fn a_second_copy_of_a_recorded_violation_is_explained() {
    let (folder, write) = recorded(BAN, "getattr(1, 'a')\n");
    write("getattr(1, 'a')\ngetattr(1, 'a')\n");
    assert_eq!(run(folder.path(), &["check"]).code, 1);
    let outcome = run(folder.path(), &["baseline"]);
    assert!(
        outcome
            .err
            .contains("getattr(1, 'a') (1 recorded, 2 now)\n"),
        "{}",
        outcome.err
    );
}

#[test]
fn the_whole_statement_around_a_violation_is_recorded() {
    let statements = [
        "getattr(\n    x,\n    OLD,\n)\n",
        "if getattr(\n    x,\n    OLD,\n):\n    y = 1\n",
        "if x:\n    y = 1\nelif getattr(\n    x,\n    OLD,\n):\n    y = 1\n",
        "while getattr(\n    x,\n    OLD,\n):\n    y = 1\n",
        "for y in getattr(\n    x,\n    OLD,\n):\n    y = 1\n",
        "with getattr(\n    x,\n    OLD,\n):\n    y = 1\n",
        "match getattr(\n    x,\n    OLD,\n):\n    case 1: y = 1\n",
        "match x:\n    case 1 if getattr(\n        x,\n        OLD,\n    ):\n        y = 1\n",
        "@getattr(\n    x,\n    OLD,\n)\ndef f():\n    y = 1\n",
        "def f(x=getattr(\n    x,\n    OLD,\n)):\n    y = 1\n",
        "class A(getattr(\n    x,\n    OLD,\n)):\n    y = 1\n",
    ];
    let before = statements.concat();
    let (folder, write) = recorded(BAN, &before);
    // What is inside a block is not part of what starts it.
    write(&format!("a = 1\n{}", before.replace("y = 1", "z = 2")));
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    write(&before.replace("OLD", "new"));
    let outcome = run(folder.path(), &["check"]);
    let expected = format!("{} problems in 1 file\n", statements.len());
    assert!(outcome.out.ends_with(&expected), "{}", outcome.out);
}

#[test]
fn the_whole_handler_is_recorded() {
    let config = "select = [\"exceptions\"]\n";
    for caught in ["OSError", "(\n    KeyError,\n    OSError,\n)"] {
        let before = format!("try:\n    x()\nexcept {caught}:\n    result = None\n");
        let other = before.replace("None", "'admin'");
        assert_recorded(config, &before, &format!("y = 1\n{before}"), true);
        assert_recorded(config, &before, &other, false);
    }
}

#[test]
fn text_in_a_long_string_or_comment_is_recorded_by_its_own_line() {
    let config = "select = []\n[[text]]\nid = \"t\"\nregex = 'bad\\n'\nmessage = \"No.\"\n";
    for before in [
        "def f():\n    \"\"\"One.\n\n    bad\n    two\n    \"\"\"\n",
        "x = [\n    # bad\n    1,\n    two,\n]\n",
    ] {
        assert_recorded(config, before, &before.replace("two", "three"), true);
    }
}

#[test]
fn new_violations_can_be_recorded_for_one_rule_only() {
    let config = "select = [\"comments\"]\n";
    let (folder, write) = recorded(config, "getattr(1, 'a')\n");
    let config = BAN.replace("select = []", config);
    fs::write(folder.path().join("guardlint.toml"), config).unwrap();
    let allow = |rules: &str| run(folder.path(), &["baseline", "--allow-more", rules]);

    write("getattr(1, 'a')\n# TODO: b\n");
    let outcome = allow("local/dynamic");
    assert_eq!(outcome.code, 2);
    assert!(outcome.err.contains("# TODO: b"), "{}", outcome.err);
    assert!(!outcome.err.contains("getattr"), "{}", outcome.err);
    let outcome = allow("local/dynamik");
    assert_eq!(outcome.code, 2);
    assert!(outcome.err.contains("`local/dynamik`"), "{}", outcome.err);

    let record = folder.path().join("guardlint-baseline.json");
    let saved = fs::read_to_string(&record).unwrap();
    fs::remove_file(&record).unwrap();
    let outcome = allow("local/dynamic");
    assert!(
        outcome.err.contains("--allow-more without rule names"),
        "{}",
        outcome.err
    );
    fs::write(&record, saved).unwrap();

    write("getattr(1, 'a')\n");
    assert_eq!(allow("local/dynamic").code, 0);
    write("getattr(1, 'a')\n# TODO: b\n");
    assert_eq!(allow("local,comments").code, 0);
    assert_eq!(run(folder.path(), &["check"]).code, 0);
}

#[test]
fn code_around_a_violation_in_a_handler_can_change() {
    let before = "try:\n    x()\nexcept OSError:\n    getattr(1, 'a')\n    old()\n";
    assert_recorded(BAN, before, &before.replace("old", "new"), true);
}

#[test]
fn a_reason_for_one_violation_leaves_its_neighbour_recorded() {
    let config = "select = [\"attributes\"]\n";
    let before = "def f(o):\n    return [\n        o.__dict__,\n        getattr(o, 'b'),\n    ]\n";
    let reason = "# guardlint: ignore[attributes/no-dict-access] needed here";
    for excepted in [
        before.replace("__,", &format!("__,  {reason}")),
        before.replace("o.__", &format!("{reason}\n        o.__")),
    ] {
        assert_recorded(config, before, &excepted, true);
    }
}

#[test]
fn a_comment_is_recorded_by_its_own_line() {
    let config = "select = [\"comments\"]\n";
    let before = "x = [\n    1,  # TODO: a\n    two,\n]\n";
    assert_recorded(config, before, &before.replace("two", "three"), true);
    assert_recorded(config, before, &before.replace("TODO: a", "TODO: b"), false);
    // The second line only looks like a comment.
    let text = "x = run('''\n# hi''', getattr(1, 'a'),\n    old)\n";
    assert_recorded(BAN, text, &text.replace("old", "new"), false);
    // A match that starts before the comment is still about the comment.
    let config = "select = []\n[[text]]\nid = \"t\"\nregex = ' # bad'\nmessage = \"No.\"\n";
    let before = "x = 1 # bad\nif x:\n    # bad a\n    x = 1\n";
    assert_recorded(config, before, &before.replace("bad\n", "bad c\n"), false);
    assert_recorded(config, before, &before.replace("bad a", "bad b"), false);
}

#[test]
fn deleting_the_record_does_not_allow_recording_again() {
    let (folder, _) = recorded(BAN, "getattr(1, 'a')\n");
    let record = folder.path().join("guardlint-baseline.json");
    fs::remove_file(&record).unwrap();
    let outcome = run(folder.path(), &["baseline"]);
    assert_eq!(outcome.code, 2);
    assert!(outcome.err.contains("--allow-more"), "{}", outcome.err);
    assert!(!record.exists());
    assert_eq!(run(folder.path(), &["check"]).code, 1);
}

#[test]
fn an_exact_record_fails_when_recorded_violations_are_gone() {
    let (folder, write) = recorded(BAN, "getattr(1, 'a')\ngetattr(1, 'b')\n");
    let exact = &["check", "--exact-baseline"];
    assert_eq!(run(folder.path(), exact).code, 0);
    write("getattr(1, 'a')\n");
    assert_eq!(run(folder.path(), &["check"]).code, 0);
    let outcome = run(folder.path(), exact);
    assert_eq!(outcome.code, 1);
    assert!(
        outcome
            .err
            .contains("error: 1 recorded violation is gone. Run `guardlint baseline`"),
        "{}",
        outcome.err
    );
    assert_eq!(run(folder.path(), &["baseline"]).code, 0);
    assert_eq!(run(folder.path(), exact).code, 0);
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
fn only_a_real_exception_hides_the_wording_after_it() {
    let config = "select = [\"comments/no-unfinished\"]";
    let source = r"x = 1  # see guardlint: ignore[comments/no-unfinished] TODO: handle errors
# The next rule exists and is off, so nothing would say that its exception is useless.
x = 1  # guardlint: ignore[typing/no-any] TODO: handle errors
x = 1  # guardlint: ignore TODO: handle errors
";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        [
            "1 comments/no-unfinished",
            "3 comments/no-unfinished",
            "4 guardlint/bad-ignore",
            "4 comments/no-unfinished",
        ]
    );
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
    assert_eq!(run(folder.path(), &["baseline", "--allow-more"]).code, 0);
    assert_eq!(run(folder.path(), &["check"]).err, "");
    fs::write(folder.path().join("a.py"), "x = 1\n").unwrap();
    assert!(run(folder.path(), &["check"]).err.contains("is gone"));
    // This run says nothing about `a.py`, or about the rule.
    assert_eq!(run(folder.path(), &["check", "b.py"]).err, "");
    assert_eq!(run(folder.path(), &["check", "--select", "typing"]).err, "");
    fs::remove_file(folder.path().join("a.py")).unwrap();
    assert!(run(folder.path(), &["check"]).err.contains("is gone"));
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

/// Python code that never ends. The second never lets another Python thread run either.
const ENDLESS: [&str; 2] = [
    "while True: pass",
    "import re; re.match('(a|a)+$', 'a' * 99 + 'b')",
];

fn after_printing(code: &str) -> String {
    format!("print('started')\n    {code}")
}

#[test]
fn a_python_rule_that_never_ends_is_stopped_and_named() {
    for code in ENDLESS {
        let code = after_printing(code);
        let folder = project(&[
            (
                "guardlint.toml",
                "select = []\n[python-plugins]\npaths = ['rules.py']\ntime-limit = 5\n",
            ),
            ("rules.py", &PLUGIN.replace("CODE", &code)),
            ("a.py", "x = 1\n"),
        ]);
        let start = Instant::now();
        let outcome = run(folder.path(), &["check"]);
        assert_eq!(outcome.code, 2, "{code}");
        for part in ["started", "`python/noisy`", "limit of 5s", "`time-limit`"] {
            assert!(outcome.err.contains(part), "{code}: {}", outcome.err);
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{code}");
    }
}

#[test]
fn a_python_file_that_never_loads_is_stopped_and_named() {
    let folder = project(&[
        (
            "guardlint.toml",
            "[python-plugins]\npaths = ['lint']\ntime-limit = 5\n",
        ),
        ("lint/fine.py", &PLUGIN.replace("CODE", "yield 1, 'bad'")),
        ("lint/stuck.py", "while True: pass"),
        ("a.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2);
    for part in ["stuck.py", "limit of 5s"] {
        assert!(outcome.err.contains(part), "{}", outcome.err);
    }
    assert!(!outcome.err.contains("fine.py"), "{}", outcome.err);
}

#[test]
fn the_time_limit_is_for_each_rule_and_not_the_whole_run() {
    let rule = |name: &str| {
        format!(
            "import time\nfrom guardlint import file_rule\n@file_rule(help='')\n\
             def {name}(file):\n    'Slow.'\n    time.sleep(2.6)\n    yield 1, 'bad'\n"
        )
    };
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = ['lint']\ntime-limit = 5\n",
        ),
        ("lint/one.py", &rule("one")),
        ("lint/two.py", &rule("two")),
        ("a.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check", "a.py"]);
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    assert!(outcome.out.contains("python/one") && outcome.out.contains("python/two"));
}

#[test]
fn each_python_file_is_a_module_of_its_own() {
    let rule = |name: &str, first: &str| {
        format!(
            "import sys, helper\n{first}\nfrom guardlint import file_rule\nNAME = '{name}'\n\
             @file_rule(help='')\ndef {name}(file):\n    'Doc.'\n    \
             yield 1, 'sees ' + sys.modules[__name__].NAME\n"
        )
    };
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = ['a.py', 'b.py', 'c.py']\n",
        ),
        ("a.py", &rule("a", "")),
        ("b.py", &rule("b", "del sys.modules['helper']")),
        ("c.py", &rule("c", "")),
        ("helper.py", ""),
    ]);
    let outcome = run(folder.path(), &["check", "helper.py"]);
    for name in ["a", "b", "c"] {
        let expected = format!("python/{name}: sees {name}\n");
        assert!(outcome.out.contains(&expected), "{}", outcome.out);
    }
}

#[test]
fn what_a_python_rule_prints_is_kept() {
    let wrap = "import io, sys; sys.stdout = io.TextIOWrapper";
    for (code, printed) in [
        ("print('the end', end='')", "the end"),
        (
            "import sys; print('the end', end='', file=sys.stderr)",
            "the end",
        ),
        // A common way to choose an encoding.
        (&format!("{wrap}(sys.stdout.detach()); print('hi')"), "hi"),
        (&format!("{wrap}(sys.stdout.buffer); print('hi')"), "hi"),
        // Odd, but nothing is wrong with the rule.
        ("import sys; sys.stdout.close()", ""),
        ("import sys; sys.stdout = None", ""),
    ] {
        let outcome = run_plugin(&format!("{code}; yield 1, 'bad'"));
        assert_eq!(outcome.code, 1, "{code}: {}", outcome.err);
        assert_eq!(outcome.err.trim_end(), printed, "{code}");
    }
}

#[test]
fn a_time_limit_must_be_a_positive_number() {
    for limit in ["0", "-1", "'fast'"] {
        let settings = format!("[python-plugins]\npaths = ['rules.py']\ntime-limit = {limit}\n");
        let folder = project(&[
            ("guardlint.toml", &settings),
            ("rules.py", &PLUGIN.replace("CODE", "yield 1, 'bad'")),
            ("a.py", "x = 1\n"),
        ]);
        let outcome = run(folder.path(), &["check"]);
        assert_eq!(outcome.code, 2, "{limit}");
        assert!(outcome.err.contains("time-limit"), "{}", outcome.err);
    }
}

#[test]
fn python_stops_when_guardlint_is_stopped() {
    // A minute for the first, so that only the end of guardlint can be what stops it.
    for (code, limit) in ENDLESS.into_iter().zip([60, 5]) {
        let settings =
            format!("select = []\n[python-plugins]\npaths = ['rules.py']\ntime-limit = {limit}\n");
        let code = after_printing(code);
        let folder = project(&[
            ("guardlint.toml", &settings),
            ("rules.py", &PLUGIN.replace("CODE", &code)),
            ("a.py", "x = 1\n"),
        ]);
        let mut guardlint = Command::new(env!("CARGO_BIN_EXE_guardlint"))
            .arg("check")
            .current_dir(folder.path())
            .env_remove("VIRTUAL_ENV")
            .env_remove("CONDA_PREFIX")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut errors = BufReader::new(guardlint.stderr.take().unwrap());
        let mut line = String::new();
        errors.read_line(&mut line).unwrap();
        assert_eq!(line.trim_end(), "started");
        guardlint.kill().unwrap();
        guardlint.wait().unwrap();

        // Python has the same error output, which therefore ends when Python does.
        let (ended, end) = mpsc::channel();
        std::thread::spawn(move || ended.send(errors.read_to_end(&mut Vec::new())));
        let result = end.recv_timeout(Duration::from_secs(20));
        assert!(result.is_ok(), "still running: {code}");
    }
}

#[test]
fn a_python_rule_counts_lines_as_python_does() {
    let find_lambda = "\n    import ast\n    for node in ast.walk(file.tree):\n        \
                       if isinstance(node, ast.Lambda): yield node, 'bad'";
    // Python does not end a line at a form feed, or at the other characters that `splitlines` does.
    for before in [
        "x = 1\n\u{c}y = 2\n",
        "x = '\u{2028}'\r\ny = 2\r\n",
        "x = 1\ry = 2\r",
    ] {
        let source = format!("{before}value = lambda: 1\n");
        let outcome = run_plugin_on(&source, find_lambda);
        assert!(
            outcome.out.starts_with("a.py:3:9: python/noisy: bad"),
            "{source:?}: {}{}",
            outcome.out,
            outcome.err
        );
        assert_eq!(run_plugin_on(&source, "yield 3, 'bad'").code, 1);
        let outcome = run_plugin_on(&source, "yield 4, 'bad'");
        assert!(outcome.err.contains("has no line"), "{}", outcome.err);
    }
    let outcome = run_plugin_on("\u{feff}value = lambda: 1\n", find_lambda);
    assert!(
        outcome.out.starts_with("a.py:1:9: python/noisy: bad"),
        "{}{}",
        outcome.out,
        outcome.err
    );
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
fn a_name_that_may_be_either_of_two_banned_functions_is_both() {
    let config = r#"
select = []
[[ban]]
id = "either"
names = ["builtins.open", "os.open"]
message = "Use the storage helper."
"#;
    let source = "import builtins, sys
from os import open
if sys.argv:
    open = builtins.open
open('x')
";
    let folder = project(&[("guardlint.toml", config), ("a.py", source)]);
    let outcome = run(folder.path(), &["check"]);
    let last: Vec<&str> = outcome
        .out
        .lines()
        .filter(|line| line.starts_with("a.py:5:"))
        .collect();
    assert_eq!(last.len(), 2, "{}", outcome.out);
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
fn the_reason_of_an_exception_is_not_a_comment_about_the_code() {
    let source = r#"getattr(1, "a")  # guardlint: ignore[attributes/no-dynamic-access] legacy plugins need it
getattr(1, "a")  # legacy  # guardlint: ignore[attributes/no-dynamic-access] set at run time
def f():
    """Say guardlint: ignore[a/b] in a comment. TODO: explain."""
"#;
    let config = "select = [\"comments\", \"attributes\"]";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["2 comments/no-compat", "4 comments/no-unfinished"]
    );
}

#[test]
fn an_exception_needs_a_reason_that_can_be_read() {
    let start = "getattr(1, 'a')  # guardlint: ignore[attributes/no-dynamic-access]";
    for reason in ["x", "ok", "a b", "\u{3164}\u{3164}\u{3164}\u{3164}"] {
        let source = format!("{start} {reason}\n");
        assert_eq!(
            built_in("attributes", &source),
            ["1 guardlint/bad-ignore"],
            "{reason}"
        );
    }
    for reason in ["C API", "run-time name", "動的"] {
        let source = format!("{start} {reason}\n");
        assert!(built_in("attributes", &source).is_empty(), "{reason}");
    }
}
