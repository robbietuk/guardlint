//! Rules that a project writes in Python.

use std::fs;

use super::{Outcome, project, run};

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
