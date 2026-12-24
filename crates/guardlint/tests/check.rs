//! Runs the real command on small projects.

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
