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

const BAN_ANY: &str = r#"
select = []
[[ban]]
id = "any"
names = ["typing.Any"]
message = "Write the real type."
"#;

#[test]
fn quoting_a_type_does_not_hide_it() {
    let source = r#"import typing as t
from typing import Annotated, Any, Any as Whatever, List, Optional, TypeVar, cast
a: "Any" = 1
def f(b: "dict[str, t.Any]", *c: "Whatever") -> "Any | None": ...
class D(List["Any"]):
    e: Optional["Any"]
g = cast("Any", 1)
H = TypeVar("H", bound="Any")
i: "list['Any']"
j: Annotated["Any", 1]
k: """
    dict[
        str, Any]
"""
type L = "Any"
M: t.TypeAlias = "Any"
"#;
    let expected: Vec<String> = [3, 4, 4, 4, 5, 6, 7, 8, 9, 10, 13, 15, 16]
        .iter()
        .map(|line| format!("{line} local/any"))
        .collect();
    assert_eq!(
        findings(&[("guardlint.toml", BAN_ANY), ("a.py", source)]),
        expected
    );
}

#[test]
fn a_string_that_is_not_a_type_is_left_alone() {
    let source = r#""Any"
from typing import Annotated, Any, Literal
import typing as t
a: Literal["Any"] = "Any"
b: Annotated[int, "Any"] = 1
c: "Literal['Any']" = "Any"
d = {"Any": "Any"}
print("Any", d["Any"])
def f():
    "Any"
def g():
    class Any: ...
    e: "Any" = Any()
def h():
    return 1
    i: Literal["Any"] = "Any"
    j: t.Literal["Any"] = "Any"
    k: Annotated[int, "Any"] = 1
"#;
    let none: [&str; 0] = [];
    assert_eq!(
        findings(&[("guardlint.toml", BAN_ANY), ("a.py", source)]),
        none
    );
}

#[test]
fn a_quoted_type_that_ty_does_not_read_is_still_checked() {
    let source = r#"import typing as t
from typing import Any
a: r"Any" = 1
b: "A" "ny" = 1
c: "\x41ny" = 1
d: " Any" = 1
def f():
    return 1
    e: "Any" = 1
    g: "t.Any" = 1
    h: "list['Any']" = 1
    i: t.Annotated["Any", 1] = 1
    t.cast("Any", 1)
    def j[T: "Any"](): ...
def k(*l: "*tuple[Any, ...]"): ...
t.cast(r"Any", 1)
t.cast(typ=" Any", val=1)
T = t.TypeVar("T", bound=r"Any")
U = t.TypeVar("U", int, r"Any")
V = t.NewType("V", r"Any")
class W(t.List[r"Any"]): ...
type X = r"Any"
Y: t.TypeAlias = r"Any"
@t.cast("Any", 1)
def z(): ...
try: ...
except t.cast("Any", 1): ...
"#;
    let expected: Vec<String> = (3..=6)
        .chain(9..=23)
        .chain([24, 27])
        .map(|line| format!("{line} local/any"))
        .collect();
    assert_eq!(
        findings(&[("guardlint.toml", BAN_ANY), ("a.py", source)]),
        expected
    );
}

#[test]
fn a_literal_under_another_name_is_still_a_literal() {
    let source = r#"from typing import Any
from compat import Lit, Ann
a: Lit["Any"] = "Any"
b: Ann[int, "Any"] = 1
c: "Lit['Any']" = "Any"
d: Ann["Any", "Any"] = 1
"#;
    let compat = "from typing import Annotated as Ann, Literal as Lit\n";
    assert_eq!(
        findings(&[
            ("guardlint.toml", BAN_ANY),
            ("a.py", source),
            ("compat.py", compat),
        ]),
        ["6 local/any"]
    );
}

#[test]
fn what_is_in_brackets_is_a_type_only_after_something_generic() {
    let source = r#"from enum import Enum
from typing import Annotated, Any, List, TypeAlias, Union
registry: dict[str, type] = {}
class Color(Enum):
    Any = 1
a: Annotated[str, ["Any", 1]]
b: Annotated[str, ("Any", 1)]
c: Annotated[str, registry["Any"]]
d: "Annotated[str, ['Any']]"
class E(registry["Any"]): ...
F: TypeAlias = registry["Any"]
g = Color["Any"]
def deco(*a): return lambda f: f
class Box[T]: ...
@deco(List["Any"])
def h(): ...
@deco(Union[int, "Any"], Box["Any"])
def i(): ...
j = List[r"Any"]
k = list[" Any"]()
"#;
    assert_eq!(
        findings(&[("guardlint.toml", BAN_ANY), ("a.py", source)]),
        [
            "15 local/any",
            "17 local/any",
            "17 local/any",
            "19 local/any",
            "20 local/any"
        ]
    );
}

#[test]
fn a_string_that_only_looks_like_deep_code_does_not_stop_the_run() {
    let none: [&str; 0] = [];
    for deep in ["(", "-"] {
        let source = format!("a = \"{}Any\"\n", deep.repeat(60_000));
        assert_eq!(
            findings(&[("guardlint.toml", BAN_ANY), ("a.py", &source)]),
            none
        );
    }
}

#[test]
fn a_finding_in_quotes_can_be_excepted_and_its_call_can_be_read() {
    let config = r#"
select = []
[python-plugins]
paths = ["rules.py"]
"#;
    let rules = r#"
from guardlint import rule
@rule(uses=["mark.mark"], help="Do not.")
def no_mark(use):
    """Bans mark."""
    yield ",".join(f"{a.text} {a.type}" for a in use.arguments)
"#;
    let source = r#"from typing import Annotated
from mark import mark
x = 1
a: "Annotated[int, mark(x)]" = 1
b: "Annotated[int, mark(x)]" = 1  # guardlint: ignore[python/no-mark] needed by the parser
"#;
    let folder = project(&[
        ("guardlint.toml", config),
        ("rules.py", rules),
        ("mark.py", "def mark(x): ...\n"),
        ("a.py", source),
    ]);
    let outcome = run(folder.path(), &["check", "a.py"]);
    let lines: Vec<&str> = outcome.out.lines().collect();
    assert!(
        lines[0].starts_with("a.py:4:20: python/no-mark: x "),
        "{}{}",
        outcome.out,
        outcome.err
    );
    assert!(!outcome.out.contains("a.py:5"), "{}", outcome.out);
}

#[test]
fn a_quoted_type_from_a_package_that_is_not_installed_is_reported() {
    let config = BAN_ANY.replace("typing.Any", "nowhere.Thing");
    let source = "import nowhere as n\nfrom nowhere import Thing as T\na: \"n.Thing\"\nb: \"T\"\nc: \"Thing\"\n";
    assert_eq!(
        findings(&[("guardlint.toml", &config), ("a.py", source)]),
        ["3 local/any", "4 local/any"]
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
        ("IGNORE\nf('''\n''', BAD)\n", vec![]),
        ("IGNORE\nf(f'''\n''', BAD)\n", vec![]),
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
        ("IGNORE\nx = (1 +\n  BAD +\n  1)\n", vec![]),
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
    assert_eq!(run(folder.path(), &["baseline", "--allow-more"]).code, 0);
    assert_eq!(run(folder.path(), &["check"]).err, "");
    fs::write(folder.path().join("a.py"), "x = 1\n").unwrap();
    assert!(run(folder.path(), &["check"]).err.contains("is gone"));
    // This run says nothing about `a.py`, or about the rule.
    assert_eq!(run(folder.path(), &["check", "b.py"]).err, "");
    assert_eq!(run(folder.path(), &["check", "--select", "typing"]).err, "");
    fs::remove_file(folder.path().join("a.py")).unwrap();
    assert!(run(folder.path(), &["check"]).err.contains("is gone"));

    assert_eq!(run(folder.path(), &["baseline"]).code, 0);
    fs::write(folder.path().join("c.py"), "x = 1\n").unwrap();
    for config in ["exclude = [\"b.py\"]", "include = [\"c.py\"]"] {
        fs::write(folder.path().join("guardlint.toml"), config).unwrap();
        let outcome = run(folder.path(), &["check"]);
        assert!(outcome.err.contains("is gone"), "{config}: {}", outcome.err);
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
    assert_eq!(run(folder.path(), &["baseline", "--allow-more"]).code, 0);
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

#[test]
fn types_in_quotes_can_come_from_a_star_import() {
    let source = r#"from compat import *
from typing import cast
def a(x: "Whatever"): ...  # bad
def b(x: list["Whatever"]): ...  # bad
def c() -> "Whatever | None": ...  # bad
cast("Whatever", 1)  # bad
text = "Whatever"
def g(x: "Other"): ...
"#;
    check_marks_among(
        "typing.Any",
        &[(
            "compat.py",
            "from typing import Any as Whatever\nOther = int\n",
        )],
        source,
    );

    let source = r#"from nosuchpkg import *
def f(x: "Thing"): ...  # bad
def g(x: "list[Thing]"): ...  # bad
def h(x: "Other"): ...
"#;
    check_marks_among("nosuchpkg.Thing", &[], source);
    let source = "from nosuchpkg import *\nclass Thing: ...\ndef f(x: 'Thing'): ...\n";
    check_marks_among("nosuchpkg.Thing", &[], source);
    let source = "try:\n    from nosuchpkg import *\nexcept ImportError:\n    Thing = None\n\
                  def f(x: 'Thing'): ...  # bad\n";
    check_marks_among("nosuchpkg.Thing", &[], source);
}

#[test]
fn quotes_do_not_hide_a_banned_module_reached_through_its_package() {
    let source = r#"import collections
def a(x: collections.abc.Iterable): ...  # bad
def b(x: "collections.abc.Iterable"): ...  # bad
def c(x: "list[collections.abc.Iterable]"): ...  # bad
def d(x: r"collections.abc.Iterable"): ...  # bad
def e(x: "collections.OrderedDict"): ...
text = "collections.abc.Iterable"
"#;
    check_marks_among("collections.abc", &[], source);
    // The import is reported, so what it brings is not reported again.
    let source = r#"import collections.abc  # bad
def b(x: "collections.abc.Iterable"): ...
def d(x: r"collections.abc.Iterable"): ...
"#;
    check_marks_among("collections.abc", &[], source);
    let source = r#"from typing import TYPE_CHECKING
if TYPE_CHECKING:
    import app
def b(x: "app.internal.Thing"): ...  # bad
def d(x: r"app.internal.Thing"): ...  # bad
def e(x: "app.Thing"): ...
"#;
    let files = [
        (
            "app/__init__.py",
            "from app import internal\nclass Thing: ...\n",
        ),
        ("app/internal.py", "class Thing: ...\n"),
    ];
    check_marks_among("app.internal", &files, source);
    let source =
        "from os import *\ndef f(x: 'path.X'): ...  # bad\ndef g(x: r'path.X'): ...  # bad\n";
    check_marks_among("os.path", &[], source);
}

#[test]
fn a_python_rule_that_gives_a_line_in_a_docstring_can_be_excepted_after_it() {
    let config =
        "select = [\"python\"]\nexclude = [\"lint.py\"]\n[python-plugins]\npaths = [\"lint.py\"]\n";
    let plugin = r#"
from guardlint import file_rule
@file_rule(help="Do not.")
def lines(file):
    "Doc."
    for number, line in enumerate(file.source.splitlines(), 1):
        if "BAD" in line:
            yield number, "bad"
"#;
    let source = "def f():\n    \"\"\"Load BAD\n    BAD\n    \"\"\"  \
                  # guardlint: ignore[python/lines] quoted from the manual\nBAD = 1\n";
    assert_eq!(
        findings(&[
            ("guardlint.toml", config),
            ("lint.py", plugin),
            ("a.py", source)
        ]),
        ["5 python/lines"]
    );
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
exclude = ["tests/gen_*.py", "**/node_modules", "**/.venv", "web/.venv/**", "*/*.log", ".github/scripts/*.py"]
[rules."attributes/no-dynamic-access"]
allow-in = ["tests/*_loader.py"]
"#;
    let folder = project(&[
        ("guardlint.toml", config),
        ("src/a.py", ""),
        ("tests/gen_a.py", ""),
        ("tests/a_loader.py", ""),
        (".gitignore", "node_modules\n*.log\n"),
        (".github/scripts/a.py", ""),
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
        (
            "a.py",
            "x = 1  # guardlint: ignore[local/dynamic] name is checked\n",
        ),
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
    let source = "\u{feff}# guardlint: ignore[local/dynamic] name is checked\ngetattr(1, 'a')\n";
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

/// Runs git without the settings of the person or machine that runs the tests.
fn git(folder: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .args(arguments)
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", folder.join("none"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn naming_each_file_finds_the_same_as_checking_the_project() {
    let config = format!("include = [\"src\", \"tool\"]\nexclude = [\"src/gen\"]\n{BAN}");
    let bad = "getattr(1, 'a')\n";
    let script = format!("#!/usr/bin/env python3\n{bad}");
    let uv_script = format!("#!/usr/bin/env -S uv run --script\n{bad}");
    let names = [
        "src/a.py",
        "src/b.pyi",
        "src/window.pyw",
        "src/kept/c.py",
        "src/gen/d.py",
        "tests/t.py",
    ];
    let mut files = vec![("guardlint.toml", config.as_str())];
    files.extend(names.map(|name| (name, bad)));
    files.extend([
        ("tool", script.as_str()),
        ("src/run", script.as_str()),
        ("src/script", uv_script.as_str()),
        ("src/shell", "#!/bin/sh\necho python\n"),
        ("src/bash", "#!/opt/python-tools/bin/bash\necho python\n"),
        ("src/LICENSE", "getattr(1, 'a')\n"),
        ("src/.gitignore", "kept\nbuilt.py\n"),
    ]);
    let folder = project(&files);
    git(folder.path(), &["init", "-q"]);
    git(folder.path(), &["add", "-f", "."]);
    // Ignored and not tracked.
    fs::write(folder.path().join("src/built.py"), bad).unwrap();

    let whole = run(folder.path(), &["check"]);
    let found: Vec<&str> = whole
        .out
        .lines()
        .filter(|line| line.contains(": local/dynamic: `"))
        .filter_map(|line| line.split(':').next())
        .collect();
    let expected = [
        "src/a.py",
        "src/b.pyi",
        "src/kept/c.py",
        "src/run",
        "src/script",
        "src/window.pyw",
        "tool",
    ];
    assert_eq!(found, expected, "{}{}", whole.out, whole.err);

    let mut arguments = vec!["check"];
    arguments.extend(names);
    arguments.extend(["tool", "src/run", "src/script"]);
    let each = run(folder.path(), &arguments);
    assert_eq!(each.out, whole.out);
    assert!(each.err.contains("1 file was named but"), "{}", each.err);

    let only_outside = run(folder.path(), &["check", "tests/t.py"]);
    assert_eq!(only_outside.code, 0, "{}", only_outside.out);
    assert_eq!(run(folder.path(), &["check", "tests"]).code, 1);
}
