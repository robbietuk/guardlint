//! Rules that a project writes in Python.

use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{BAN, Outcome, PLUGIN, project, run, run_plugin_on};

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
fn a_python_rule_that_reports_a_node_outside_the_file_stops_the_run() {
    for (line, end) in [(0, 1), (1, 9), (9, 9)] {
        let node = format!("ast.Name('x', lineno={line}, col_offset=0, end_lineno={end})");
        let outcome = run_plugin(&format!("import ast; yield {node}, 'no'"));
        assert_eq!(outcome.code, 2, "{line} {end} {}", outcome.err);
        assert!(outcome.err.contains("has no line"), "{}", outcome.err);
    }
}

fn run_plugin(code: &str) -> Outcome {
    run_plugin_on("x = 1\n", code)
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

/// Waits for another program, which gets every output that Python can pass on.
const PROGRAM: &str = "import subprocess, sys; subprocess.run(\
                       [sys.executable, '-c', 'import time; time.sleep(60)'], close_fds=False)";

fn after_printing(code: &str) -> String {
    format!("print('started')\n    {code}")
}

#[test]
fn a_python_rule_that_never_ends_is_stopped_and_named() {
    for code in ENDLESS.into_iter().chain([PROGRAM]) {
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
fn a_program_that_a_python_rule_left_running_holds_nothing_up() {
    let start = Instant::now();
    let left = PROGRAM.replace(".run(", ".Popen(");
    let outcome = run_plugin(&format!("{left}; yield 1, 'bad'"));
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    // Nothing is lost or late, although the program could still print.
    let outcome = run_plugin(&format!(
        "{left}\n    for number in range(200_000): print(number)\n    1 / 0"
    ));
    let (printed, error) = outcome.err.split_once("error: ").unwrap();
    assert!(printed.lines().eq((0..200_000).map(|n| n.to_string())));
    assert!(error.contains("ZeroDivisionError"), "{error}");
    assert!(start.elapsed() < Duration::from_secs(20));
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

/// A slow machine can only make the rule take longer, and it is stopped for that too.
#[test]
fn all_parts_of_a_large_project_share_the_time_limit() {
    // As much as one part holds, so the next file is in another.
    let large = "# comment\n".repeat(900_000);
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\nexclude = ['rules.py']\n[python-plugins]\npaths = ['rules.py']\ntime-limit = 2\n",
        ),
        (
            "rules.py",
            &PLUGIN.replace("CODE", "import time; time.sleep(1.1); return []"),
        ),
        ("a.py", &large),
        ("b.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    assert!(outcome.err.contains("limit of 2s"), "{}", outcome.err);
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
        // Ends when Python does.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let connect = format!(
            "import socket; kept = socket.create_connection(('127.0.0.1', {}))",
            address.port()
        );
        let code = format!("{connect}\n    {}", after_printing(code));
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

        let (mut connection, _) = listener.accept().unwrap();
        let wait = Some(Duration::from_secs(20));
        connection.set_read_timeout(wait).unwrap();
        // Windows can report the end as an error.
        let ended = match connection.read(&mut [0]) {
            Ok(size) => size == 0,
            Err(error) => error.kind() == ErrorKind::ConnectionReset,
        };
        assert!(ended, "still running: {code}");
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

/// What a project with these files in `lint` reports for one file, without a warning.
fn reported_by(paths: &str, rules: &[(&str, &str)]) -> Vec<String> {
    let settings = format!("select = []\ninclude = ['x.py']\n[python-plugins]\npaths = {paths}\n");
    let mut files = vec![("guardlint.toml", settings.as_str()), ("x.py", "x = 1\n")];
    files.extend(rules);
    let outcome = run(project(&files).path(), &["check"]);
    assert_eq!(outcome.err, "", "{rules:?}");
    let lines = outcome.out.lines().take_while(|line| !line.is_empty());
    lines
        .map(|line| line.replace("x.py:1:1: python/", ""))
        .collect()
}

#[test]
fn a_rule_in_a_subfolder_that_another_file_imports_runs_once() {
    let b = first_line("b");
    for import in [
        "from .api.b import b",
        "from api.b import b",
        "from .api import b",
    ] {
        for name in ["lint/a.py", "lint/z.py"] {
            let rules = [(name, import), ("lint/api/b.py", b.as_str())];
            for paths in [
                "['lint']",
                "['lint/api/b.py', 'lint']",
                "['lint/api', 'lint']",
            ] {
                assert_eq!(reported_by(paths, &rules), ["b: found"], "{import} {paths}");
            }
        }
    }
}

#[test]
fn a_rule_in_a_subfolder_can_use_helpers_from_the_folder_above() {
    for import in ["from .._helpers import WORD", "from _helpers import WORD"] {
        let rule = first_line("b").replace("'found'", "WORD");
        let rule = format!("{import}\n{rule}");
        for other in ["lint/a.py", "lint/z.py"] {
            let rules = [
                ("lint/_helpers.py", "WORD = 'helped'\n"),
                ("lint/api/b.py", rule.as_str()),
                (other, &first_line("other")),
            ];
            let mut found = reported_by("['lint']", &rules);
            found.sort();
            assert_eq!(found, ["b: helped", "other: found"], "{import} {other}");
        }
    }
}

/// What a layout shows, its files with their text, and what guardlint finds.
type Layout<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a [&'a str]);

/// The rules `b` and `c` in `lint`, `one` or `two`, in layouts where Python could find a file twice or not at all.
#[test]
fn each_rule_runs_once_however_the_files_import_each_other() {
    let (a, b, c) = (first_line("a"), first_line("b"), first_line("c"));
    let own = |helper: &str| format!("from {helper} import WORD\n{b}").replace("'found'", "WORD");
    let near = own("._h");
    let plain = own("_h");
    let layouts: [Layout; 6] = [
        (
            "a package that imports its rules",
            &[
                ("lint/a.py", &a),
                ("lint/api/__init__.py", "from .b import b\n"),
                ("lint/api/b.py", &b),
            ],
            &["a: found", "b: found"],
        ),
        (
            "a file and a folder with the same name",
            &[
                ("lint/api.py", &a),
                ("lint/api/_h.py", "WORD = 'near'\n"),
                ("lint/api/b.py", &near),
                ("lint/api/deep/c.py", &c),
            ],
            &["a: found", "b: near", "c: found"],
        ),
        (
            "helpers with the same name in two folders",
            &[
                ("lint/_h.py", "WORD = 'other'\n"),
                ("lint/a.py", &a),
                ("two/_h.py", "WORD = 'own'\n"),
                ("two/api/b.py", &plain),
            ],
            &["a: found", "b: own"],
        ),
        (
            "packages with the same name in two folders",
            &[
                ("lint/a.py", "from api.b import b\n"),
                ("lint/api/__init__.py", ""),
                ("lint/api/b.py", &b),
                ("two/a.py", "from api.b import c\n"),
                ("two/api/__init__.py", ""),
                ("two/api/b.py", &c),
            ],
            &["b: found", "c: found"],
        ),
        (
            "a file with the name of a package elsewhere",
            &[
                ("lint/a.py", "from db.b import b\n"),
                ("lint/db/b.py", &b),
                ("lint/api/db.py", &c),
            ],
            &["b: found", "c: found"],
        ),
        (
            "a file that only names others",
            &[("lint/z.py", "from . import b\n"), ("lint/b.py", &b)],
            &["b: found"],
        ),
    ];
    for (layout, rules, expected) in layouts {
        let paths = if rules.iter().any(|(name, _)| name.starts_with("two")) {
            "['lint', 'two']"
        } else if layout.contains("only names") {
            "['lint/b.py', 'lint/z.py']"
        } else {
            "['lint']"
        };
        let mut found = reported_by(paths, rules);
        found.sort();
        assert_eq!(found, expected, "{layout}");
    }
}

#[test]
fn a_file_of_rules_can_import_another_by_its_plain_name() {
    let importing = |import: &str, name: &str| format!("{import}\n{}", first_line(name));
    let b = first_line("b");
    for import in ["import b", "from b import b"] {
        for name in ["lint/a.py", "lint/z.py"] {
            let rules = [(name, importing(import, "a")), ("lint/b.py", b.clone())];
            let rules = rules.each_ref().map(|(name, text)| (*name, text.as_str()));
            for paths in [
                format!("['{name}', 'lint/b.py']"),
                format!("['lint/b.py', '{name}']"),
                "['lint']".to_owned(),
            ] {
                let mut found = reported_by(&paths, &rules);
                found.sort();
                assert_eq!(found, ["a: found", "b: found"], "{import} {paths}");
            }
        }
    }
    // Files may import each other, and in both ways.
    let rules = [
        ("lint/a.py", importing("import b, c", "a")),
        ("lint/b.py", importing("import a, c", "b")),
        ("lint/c.py", first_line("c")),
        (
            "lint/d.py",
            importing("import c\nfrom . import c as same", "d"),
        ),
    ];
    let rules = rules.each_ref().map(|(name, text)| (*name, text.as_str()));
    let mut found = reported_by("['lint']", &rules);
    found.sort();
    assert_eq!(found, ["a: found", "b: found", "c: found", "d: found"]);
}

#[test]
fn a_helper_can_be_imported_with_and_without_the_dot() {
    // Only the second way lets the helper use the dot itself.
    let lazy =
        "def simple():\n    return 'found'\ndef lazy():\n    from ._o import W\n    return W\n";
    let plain = first_line("a").replace("'found'", "h.simple()");
    let dotted = first_line("z").replace("'found'", "lazy()");
    for helper in ["_h", "h"] {
        let rules = [
            ("lint/a.py", format!("import {helper} as h\n{plain}")),
            ("lint/z.py", format!("from .{helper} import lazy\n{dotted}")),
            (&*format!("lint/{helper}.py"), lazy.to_owned()),
            ("lint/_o.py", "W = 'found'\n".to_owned()),
        ];
        let rules = rules.each_ref().map(|(name, text)| (*name, text.as_str()));
        let mut found = reported_by("['lint/a.py', 'lint/z.py']", &rules);
        found.sort();
        assert_eq!(found, ["a: found", "z: found"], "{helper}");
    }
}

#[test]
fn a_file_of_rules_that_python_loads_again_under_the_same_name_counts_once() {
    // Loading `z.py` starts with the search for `names` in its own folder, after `names` of `lint`.
    let importing = |name: &str| format!("import names\n{}", first_line(name));
    let rules = [
        ("lint/names.py", first_line("top")),
        ("lint/web/names.py", first_line("web")),
        ("lint/web/a.py", importing("a")),
        ("lint/web/z.py", importing("z")),
    ];
    let rules = rules.each_ref().map(|(name, text)| (*name, text.as_str()));
    let mut found = reported_by("['lint']", &rules);
    found.sort();
    assert_eq!(found, ["a: found", "top: found", "web: found", "z: found"]);
}

#[test]
fn two_rules_with_one_name_are_an_error_also_when_exec_makes_them() {
    let rule = first_line("same");
    for names in ["", ", {}", ", dict(globals())"] {
        let text = format!("exec({rule:?}{names})\n");
        let folder = project(&[
            ("guardlint.toml", "[python-plugins]\npaths = ['lint']\n"),
            ("lint/a.py", &text),
            ("lint/b.py", &text),
        ]);
        let outcome = run(folder.path(), &["check"]);
        assert_eq!(outcome.code, 2, "{}", outcome.out);
        let expected = "two rules are called `python/same`";
        assert!(outcome.err.contains(expected), "{}", outcome.err);
    }
}

#[test]
fn two_rules_with_one_name_are_an_error_also_when_a_helper_makes_them() {
    let make = "from guardlint import file_rule\ndef make(text):\n    def same(file):\n        \
                'Says it.'\n        yield 1, text\n    file_rule(help='')(same)\n";
    let folder = project(&[
        ("guardlint.toml", "[python-plugins]\npaths = ['lint']\n"),
        ("lint/_make.py", make),
        ("lint/a.py", "from _make import make\nmake('one')\n"),
        ("lint/b.py", "from ._make import make\nmake('two')\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    let expected = "two rules are called `python/same`";
    assert!(outcome.err.contains(expected), "{}", outcome.err);
}

#[cfg(unix)]
#[test]
fn two_links_to_one_file_of_rules_are_two_files() {
    // Each has the helper of its own folder, so leaving one out would lose a rule.
    let rule = first_line("same").replace("'found'", "W");
    let folder = project(&[
        (
            "guardlint.toml",
            "[python-plugins]\npaths = ['one', 'two']\n",
        ),
        ("shared/r.py", &format!("from ._c import W\n{rule}")),
        ("one/_c.py", "W = 'one'\n"),
        ("two/_c.py", "W = 'two'\n"),
    ]);
    for name in ["one", "two"] {
        let link = folder.path().join(name).join("r.py");
        std::os::unix::fs::symlink(folder.path().join("shared/r.py"), link).unwrap();
    }
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    let expected = "two rules are called `python/same`";
    assert!(outcome.err.contains(expected), "{}", outcome.err);
}

#[test]
fn a_file_of_rules_does_not_replace_a_module_with_its_name() {
    // `json` is loaded before any rule is, and `colorsys` is not.
    let import = "import colorsys, json\ncolorsys.rgb_to_hsv, json.dumps\n";
    let rules = [
        ("lint/colorsys.py", first_line("a")),
        ("lint/json.py", first_line("b")),
        ("lint/z.py", format!("{import}{}", first_line("z"))),
        // The `b` of its own folder, not the one that is loaded already.
        ("one/b.py", first_line("one")),
        ("two/b.py", first_line("two")),
        (
            "two/z.py",
            format!("from b import two\n{}", first_line("y")),
        ),
    ];
    let rules = rules.each_ref().map(|(name, text)| (*name, text.as_str()));
    let mut found = reported_by("['lint', 'one', 'two']", &rules);
    found.sort();
    let expected = ["a", "b", "one", "two", "y", "z"].map(|name| format!("{name}: found"));
    assert_eq!(found, expected);
}

#[test]
fn folders_of_rules_can_each_have_a_folder_of_helpers_with_the_same_name() {
    let rule = |name: &str| {
        let rule = first_line(name).replace("'found'", "W");
        format!("from _h.w import W\n{rule}")
    };
    let rules = [
        ("one/a.py", rule("a")),
        ("one/_h/w.py", "W = 'one'\n".to_string()),
        ("two/b.py", rule("b")),
        ("two/_h/w.py", "W = 'two'\n".to_string()),
    ];
    let rules = rules.each_ref().map(|(name, text)| (*name, text.as_str()));
    let mut found = reported_by("['one', 'two']", &rules);
    found.sort();
    assert_eq!(found, ["a: one", "b: two"]);
}

#[test]
fn folders_of_rules_may_have_any_name() {
    let helped = format!("from ._helpers import W\n{}", first_line("c"));
    let rules = [
        ("lint/v1.2/_helpers.py", "W = 1\n".to_string()),
        ("lint/my rules/a b.py", first_line("a")),
        ("lint/v1.2/c.d.py", helped),
        ("lint/v1.2/e.py", first_line("e")),
    ];
    let rules = rules.each_ref().map(|(name, text)| (*name, text.as_str()));
    let mut found = reported_by("['lint']", &rules);
    found.sort();
    assert_eq!(found, ["a: found", "c: found", "e: found"]);
}

#[test]
fn a_function_may_make_the_rules_of_a_file() {
    let many = "from guardlint import file_rule\ndef make(name):\n    def check(file):\n        \
                'Says it.'\n        yield 1, name\n    check.__name__ = name\n    \
                file_rule(help='')(check)\nfor name in ('one', 'two'):\n    make(name)\n";
    let a = format!("from . import b\n{}", first_line("a"));
    let rules = [("lint/a.py", a.as_str()), ("lint/b.py", many)];
    let mut found = reported_by("['lint', 'lint/b.py']", &rules);
    found.sort();
    assert_eq!(found, ["a: found", "one: one", "two: two"]);
}

/// A rule that reports the first line of every file.
fn first_line(name: &str) -> String {
    format!(
        "from guardlint import file_rule\n@file_rule(help='')\ndef {name}(file):\n    'Says it.'\n    \
         yield 1, 'found'\n"
    )
}

#[test]
fn rules_in_folders_inside_a_folder_run_too() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\ninclude = ['x.py']\n[python-plugins]\npaths = ['lint']\n",
        ),
        ("lint/a.py", &first_line("a")),
        ("lint/api/b.py", &first_line("b")),
        ("lint/api/deep/c.py", &first_line("c")),
        ("lint/_tests/d.py", "raise ValueError('not a rule')"),
        ("lint/.hidden/e.py", "raise ValueError('not a rule')"),
        ("lint/env/pyvenv.cfg", ""),
        ("lint/env/lib/f.py", "raise ValueError('not a rule')"),
        ("x.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    let found: Vec<&str> = outcome.out.lines().take(3).collect();
    assert_eq!(
        found,
        ["a", "b", "c"].map(|name| format!("x.py:1:1: python/{name}: found")),
        "{}",
        outcome.err
    );
    assert_eq!(outcome.err, "");
}

#[test]
fn a_named_file_without_a_rule_is_an_error_although_others_have_some() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = ['lint', 'lint/forgot.py']\n",
        ),
        ("lint/a.py", &first_line("a")),
        ("lint/forgot.py", "def forgot_the_decorator(use): ...\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    let err = outcome.err.replace('\\', "/");
    assert!(err.contains("`lint/forgot.py` has no rules"), "{err}");
}

#[test]
fn what_has_no_rules_in_a_folder_of_them_is_a_warning() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\ninclude = ['x.py']\n[python-plugins]\npaths = ['lint', 'more', './more', 'more']\n",
        ),
        ("lint/a.py", &first_line("a")),
        ("lint/api/forgot.py", "def forgot_the_decorator(use): ...\n"),
        ("more/readme.txt", ""),
        ("x.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    let err = outcome.err.replace('\\', "/");
    for part in ["`lint/api/forgot.py` has no rules", "`more` has no rules"] {
        assert_eq!(err.matches(part).count(), 1, "{part}: {err}");
    }
    assert!(!err.contains("`lint/a.py`"), "{err}");
}

#[test]
fn rules_that_another_file_imported_first_still_count() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\ninclude = ['x.py']\n[python-plugins]\npaths = ['lint', 'lint/b.py']\n",
        ),
        ("lint/a.py", "from .b import b\n"),
        ("lint/b.py", &first_line("b")),
        ("x.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.err, "");
    assert!(outcome.out.contains("python/b: found"), "{}", outcome.out);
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
fn a_finding_of_a_python_rule_is_in_the_file_it_is_about() {
    let find_two = "\n    if '2' in file.source: yield 1, 'has a 2'";
    let rules = PLUGIN.replace("CODE", find_two)
        + "\nfrom guardlint import rule\n@rule(uses=['json.loads'], help='')\n\
           def loads(use):\n    'Doc.'\n    return use.arguments[0].text\n";
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = ['lint']\n",
        ),
        ("lint/rules.py", &rules),
        ("src/a.py", "import json\njson.loads('a')\n"),
        ("src/b.py", "x = 2\n"),
        ("src/c.py", "import json\n\njson.loads('c')\n"),
        ("src/d.py", "y = 2\n"),
    ]);
    let outcome = run(folder.path(), &["check", "src"]);
    let lines: Vec<&str> = outcome.out.lines().take(4).collect();
    assert_eq!(
        lines,
        [
            "src/a.py:2:1: python/loads: 'a'",
            "src/b.py:1:1: python/noisy: has a 2",
            "src/c.py:3:1: python/loads: 'c'",
            "src/d.py:1:1: python/noisy: has a 2",
        ],
        "{}",
        outcome.err
    );
}

#[test]
fn a_python_rule_sees_which_arguments_are_named() {
    let rule = r#"
from guardlint import rule
@rule(uses=["subprocess.run"], help="Do not.")
def shows(use):
    "Shows the arguments."
    yield " ".join(f"{argument.keyword}={argument.text}" for argument in use.arguments)
"#;
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = ['rules.py']\n",
        ),
        ("rules.py", rule),
        (
            "a.py",
            "import subprocess\nsubprocess.run('ls', timeout=5)\n",
        ),
    ]);
    let out = run(folder.path(), &["check", "a.py"]).out;
    assert!(out.contains(": None='ls' timeout=5\n"), "{out}");
}

#[test]
fn python_rules_run_in_the_environment_of_the_project() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = ['rules.py']\n",
        ),
        (
            "rules.py",
            &PLUGIN.replace("CODE", "import sys; yield 1, sys.prefix"),
        ),
        ("a.py", "x = 1\n"),
    ]);
    let python = if cfg!(windows) { "python" } else { "python3" };
    let made = Command::new(python)
        .args(["-m", "venv", "--without-pip", ".venv"])
        .current_dir(folder.path())
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let outcome = run(folder.path(), &["check", "a.py"]);
    assert!(
        outcome.out.contains(".venv\n"),
        "{}{}",
        outcome.out,
        outcome.err
    );
}

#[test]
fn python_rules_about_files_share_the_syntax_tree() {
    let rules = "from guardlint import file_rule

seen = []

@file_rule(help='')
def first(file):
    'Keeps the trees.'
    seen.append(file.tree)

@file_rule(help='')
def second(file):
    'Gets the same trees.'
    if any(file.tree is tree for tree in seen):
        yield len(file.lines), 'the same'
";
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\nexclude = ['rules.py']\n[python-plugins]\npaths = ['rules.py']\n\
             [rules.'python/first']\nallow-in = ['c.py']\n",
        ),
        ("rules.py", rules),
        ("a.py", "x = 1\n"),
        ("b.py", "x = 1\n\u{c}y = 2\n"),
        ("c.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    let lines: Vec<&str> = outcome.out.lines().take(3).collect();
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    assert!(outcome.out.contains("a.py:1:1: python/second"), "{lines:?}");
    assert!(outcome.out.contains("b.py:2:1: python/second"), "{lines:?}");
    assert!(!outcome.out.contains("c.py"), "{lines:?}");
}

#[test]
fn a_large_project_is_checked_in_parts() {
    // Two of these are more than one part.
    let large = format!("x = 1\n{}bad = 1\n", "# comment\n".repeat(500_000));
    let rule = |name: &str| {
        format!(
            "from guardlint import file_rule\n@file_rule(help='')\ndef {name}(file):\n    'Finds it.'\n    \
             for number, line in enumerate(file.lines, 1):\n        \
             if line.startswith('bad'):\n            yield number, 'bad'\n"
        )
    };
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\nexclude = ['lint']\n[python-plugins]\npaths = ['lint']\n",
        ),
        ("lint/one.py", &rule("one")),
        ("lint/two.py", &rule("two")),
        ("a.py", &large),
        ("b.py", &large),
        ("c.py", &large),
        ("d.py", "bad = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    for rule in ["one", "two"] {
        for place in ["a.py:500002", "b.py:500002", "c.py:500002", "d.py:1"] {
            let finding = format!("{place}:1: python/{rule}: bad");
            assert!(outcome.out.contains(&finding), "{finding}");
        }
    }
}

#[test]
fn a_python_rule_can_tell_unpacked_options_from_an_argument() {
    let code = "from guardlint import rule
@rule(uses=['builtins.print'], help='')
def show(use):
    'Shows the arguments.'
    yield ' '.join(f'{a.keyword}={a.text}' for a in use.arguments)
";
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = ['rules.py']\n",
        ),
        ("rules.py", code),
        (
            "a.py",
            "a = [1]\no = {'end': ''}\nprint(o, *a, sep='', **o)\n",
        ),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert!(
        outcome.out.contains("None=o None=*a sep='' None=**o"),
        "{}{}",
        outcome.out,
        outcome.err
    );
}

#[test]
fn each_folder_of_python_rules_has_its_own_helpers() {
    let rule = |name: &str, import: &str| {
        format!(
            "from guardlint import file_rule\n{import}\n@file_rule(help='')\ndef {name}(file):\n    \
             'Says it.'\n    yield 1, WORD\n"
        )
    };
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\nexclude = ['one', 'two']\n[python-plugins]\npaths = ['one', 'two']\n",
        ),
        ("one/a.py", &rule("a", "from ._helpers import WORD")),
        ("one/b.py", &rule("b", "from _helpers import WORD")),
        ("one/_helpers.py", "WORD = 'from one'\n"),
        ("two/c.py", &rule("c", "from ._helpers import WORD")),
        ("two/d.py", &rule("d", "from _helpers import WORD")),
        ("two/_helpers.py", "WORD = 'from two'\n"),
        ("x.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    for finding in [
        "python/a: from one",
        "python/b: from one",
        "python/c: from two",
        "python/d: from two",
    ] {
        assert!(
            outcome.out.contains(finding),
            "{finding}: {}{}",
            outcome.out,
            outcome.err
        );
    }
}

#[test]
fn an_error_in_a_python_rule_names_the_rule_the_file_and_the_line() {
    let file_rule = "from guardlint import file_rule\n@file_rule(help='')\ndef noisy(file):\n    \
                     'Fails.'\n    if file.path == 'b.py':\n        raise ValueError('oops')\n    \
                     return []\n";
    let use_rule = "from guardlint import rule\n@rule(uses=['builtins.print'], help='')\n\
                    def noisy(use):\n    'Fails.'\n    raise ValueError('oops')\n";
    // A rule that works runs first, and must not get the blame.
    let fine = "from guardlint import file_rule\n@file_rule(help='')\ndef fine(file):\n    \
                'Finds nothing.'\n    return []\n";
    for (code, place) in [
        (file_rule, "checking b.py:"),
        (use_rule, "checking b.py:2:"),
    ] {
        let folder = project(&[
            (
                "guardlint.toml",
                "select = []\nexclude = ['lint']\n[python-plugins]\npaths = ['lint']\n",
            ),
            ("lint/a.py", fine),
            ("lint/b.py", code),
            ("a.py", "x = 1\n"),
            ("b.py", "x = 1\nprint(x)\n"),
        ]);
        let outcome = run(folder.path(), &["check"]);
        assert_eq!(outcome.code, 2, "{}", outcome.out);
        for part in ["`python/noisy`", place, "ValueError: oops"] {
            assert!(outcome.err.contains(part), "{part}: {}", outcome.err);
        }
    }
}

#[test]
fn only_the_rule_that_never_ends_is_blamed() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = [\"rules.py\"]\ntime-limit = 5\n",
        ),
        (
            "rules.py",
            "from guardlint import file_rule\n@file_rule(help='No.')\ndef aaa(file):\n    'A.'\n    \
             yield 1, 'x'\n@file_rule(help='No.')\ndef bbb(file):\n    'B.'\n    while True: pass\n",
        ),
        ("a.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check", "a.py"]);
    assert_eq!(outcome.code, 2);
    assert!(!outcome.err.contains("python/aaa"), "{}", outcome.err);
    assert!(outcome.err.contains("python/bbb"), "{}", outcome.err);
}

#[test]
fn a_rule_about_uses_that_never_ends_is_blamed_too() {
    let config = "select = []\n[python-plugins]\npaths = [\"rules.py\"]\ntime-limit = 5\n";
    let rules = "from guardlint import file_rule, rule\n\
                 @rule(uses=['builtins.getattr'], help='No.')\ndef aaa(use):\n    'A.'\n    \
                 if 'loop' in use.arguments[1].text:\n        while True: pass\n\
                 @file_rule(help='No.')\ndef bbb(file):\n    'B.'\n    return []\n";
    let folder = project(&[
        ("guardlint.toml", config),
        ("rules.py", rules),
        ("a.py", "getattr(1, 'loop')\n"),
    ]);
    let git = |arguments: &[&str]| super::git(folder.path(), arguments);
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "-A"]);
    let name = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
    git(&[&name[..], &["commit", "-q", "-m", "x"]].concat());
    let changed = rules.replace("return []", "yield 1, 'x'");
    fs::write(folder.path().join("rules.py"), changed).unwrap();
    fs::write(folder.path().join("a.py"), "x = 1\n").unwrap();
    let outcome = run(folder.path(), &["check", "a.py", "--since", "main"]);
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    let blames = "because the rule `python/aaa` failed";
    assert!(outcome.err.contains(blames), "{}", outcome.err);
}

/// What rules in `rules.py` find in `app.py`, next to a package with a few classes.
fn found_by(rules: &str, app: &str) -> Outcome {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = ['rules.py']\n",
        ),
        ("rules.py", rules),
        (
            "clinic/models.py",
            "import enum\nclass Patient:\n    def show(self): print(self)\nclass Inpatient(Patient): ...\n\
             class Color(enum.Enum):\n    RED = 1\n",
        ),
        (
            "clinic/__init__.py",
            "from .models import Color as Color, Inpatient as Inpatient, Patient as Patient\n",
        ),
        ("other.py", "class Patient: ...\n"),
        (
            "store.py",
            "def save() -> bool: return True\ndef login_required(view): return view\n",
        ),
        ("app.py", app),
    ]);
    run(folder.path(), &["check", "app.py", "clinic/models.py"])
}

/// The messages in `app.py`, with their lines and columns.
fn messages(outcome: &Outcome) -> Vec<&str> {
    assert_ne!(outcome.code, 2, "{}", outcome.err);
    let lines = outcome.out.lines();
    lines
        .filter_map(|line| line.strip_prefix("app.py:"))
        .collect()
}

#[test]
fn a_python_rule_can_ask_which_classes_an_argument_may_be() {
    let rules = r#"
from guardlint import rule
@rule(uses=["builtins.print"], classes=["clinic.Patient", "clinic.Color", "builtins.float"], help="")
def shows(use):
    "Shows classes."
    for argument in use.arguments:
        yield f"{argument.text} {' '.join(argument.classes)}"
"#;
    let app = "from typing import NewType
from clinic import Color, Inpatient, Patient
from other import Patient as Other
New = NewType('New', Patient)
def f(one: Patient, found: Patient | None, stays: Inpatient, new: New, x: float, unknown):
    print(one)
    print(found)
    print(stays)
    print(new)
    print(0.1)
    print(x)
    print(Color.RED)
    if isinstance(unknown, Patient):
        print(unknown)
def g(other: Other, many: list[Patient], unknown):
    print(other)
    print(many)
    print(unknown)
    print(Patient)
class Visit(Patient):
    def show(self):
        class Row(int):
            def write(row): print(self); print(row)
            def show(row): print(self); print(row)
";
    let outcome = found_by(rules, app);
    let shown: Vec<&str> = messages(&outcome)
        .into_iter()
        .filter_map(|line| line.split_once("python/shows: "))
        .map(|(_, message)| message)
        .collect();
    assert_eq!(
        shown,
        [
            "one clinic.Patient",
            "found clinic.Patient",
            "stays clinic.Patient",
            "new clinic.Patient",
            "0.1 builtins.float",
            "x builtins.float",
            "Color.RED clinic.Color",
            "unknown clinic.Patient",
            "other ",
            "many ",
            "unknown ",
            "Patient ",
            "self clinic.Patient",
            "row ",
            "self clinic.Patient",
            "row ",
        ]
    );
    assert!(
        outcome.out.contains("shows: self clinic.Patient"),
        "{}",
        outcome.out
    );
}

#[test]
fn a_class_that_a_python_rule_names_must_exist() {
    for (class, expected) in [
        ("['clinic.Patent']", "`clinic.Patent` does not exist"),
        ("['store.save']", "`store.save` is not a class"),
        ("['clinic.models']", "`clinic.models` is not a class"),
        ("'clinic.Patient'", "write a list of names"),
    ] {
        let rules = format!(
            "from guardlint import rule\n@rule(uses=['builtins.print'], classes={class}, help='')\n\
             def shows(use):\n    'Doc.'\n"
        );
        let outcome = found_by(&rules, "print(1)\n");
        assert_eq!(outcome.code, 2, "{class}: {}", outcome.out);
        assert!(outcome.err.contains(expected), "{class}: {}", outcome.err);
    }
}

#[test]
fn an_example_given_as_one_string_is_one_example() {
    for decorator in [
        "rule(uses=['builtins.print'],",
        "file_rule(uses=['builtins.print'],",
    ] {
        for (examples, code, expected) in [
            (
                "bad='x = 1\\nprint(x)', good='x = 1\\nx.print()'",
                0,
                "2 examples checked, 0 failed\n",
            ),
            (
                "bad=['print(1)'], good='x = 1\\nprint(x)'",
                1,
                "python/shows: this good example was flagged on line 2\n    \
                 x = 1\n    print(x)\n2 examples checked, 1 failed\n",
            ),
            (
                "bad='', good=''",
                0,
                "warning: python/shows has no bad example, so nothing shows it works\n\
                 0 examples checked, 0 failed\n",
            ),
        ] {
            let rules = format!(
                "from guardlint import file_rule, rule\n@{decorator} help='', {examples})\n\
                 def shows(found):\n    'Doc.'\n    \
                 return [(use, 'no') for use in found.uses] if hasattr(found, 'uses') else 'no'\n"
            );
            let folder = project(&[
                ("guardlint.toml", "[python-plugins]\npaths = ['rules.py']\n"),
                ("rules.py", &rules),
            ]);
            let outcome = run(folder.path(), &["test", "--select", "python/shows"]);
            assert_eq!(
                outcome.out, expected,
                "{decorator} {examples}: {}",
                outcome.err
            );
            assert_eq!(outcome.code, code, "{decorator} {examples}");
        }
    }
}

#[test]
fn a_python_rule_sees_the_code_around_a_use() {
    let rules = r#"
import ast
from guardlint import file_rule
@file_rule(uses=["store.save"], help="")
def around(file):
    "Looks around."
    ignored = {node.value for node in ast.walk(file.tree) if isinstance(node, ast.Expr)}
    for use in file.uses:
        if file.node(use) in ignored:
            yield use, "ignored"
        for parent in file.parents(use):
            if isinstance(parent, ast.For):
                yield file.node(use), "in a loop"
            if isinstance(parent, ast.AsyncFunctionDef):
                yield use, "in async"
"#;
    let app = "from store import save as s
async def f():
    'é日'; s()
    for _ in range(9):
        ok = (s)()
    return s()
def g(): return s
";
    let outcome = found_by(rules, app);
    let mut found = messages(&outcome);
    found.sort_unstable();
    assert_eq!(
        found,
        [
            "3:11: python/around: ignored",
            "3:11: python/around: in async",
            "5:14: python/around: in a loop",
            "5:15: python/around: in async",
            "6:12: python/around: in async",
        ]
    );
}

#[test]
fn a_python_rule_can_handle_files_and_uses_like_other_values() {
    let rules = r#"
import ast
from dataclasses import replace
from functools import lru_cache
from guardlint import Use, file_rule
Use(path="", line=1, column=1, name="", text="", certain=True, is_call=False, arguments=())
@lru_cache
def count(file):
    return len(file.uses)
@file_rule(uses=["builtins.print"], help="")
def shows(file):
    "Shows."
    if not file.uses or file.path != "app.py":
        return
    changed = replace(file, source="y = 2").tree.body[0]
    operator = next(node.op for node in ast.walk(file.tree) if isinstance(node, ast.BinOp))
    yield 1, f"{count(file)} {type(changed).__name__} {list(file.parents(operator))}"
"#;
    let outcome = found_by(rules, "print(1 + 2)\nprint(3 + 4)\n");
    assert_eq!(
        messages(&outcome),
        ["1:1: python/shows: 2 Assign []"],
        "{}",
        outcome.err
    );
}

#[test]
fn a_python_rule_can_be_about_a_use_that_is_missing() {
    let rules = r#"
import ast
from guardlint import file_rule
@file_rule(uses=["store.login_required"], help="")
def needs_login(file):
    "Asks for a login."
    fine = {next(file.parents(use)) for use in file.uses}
    for node in ast.walk(file.tree):
        if isinstance(node, ast.FunctionDef) and node not in fine:
            yield node, node.name
"#;
    let marked = "from store import login_required as lr\n@lr\ndef a(): ...\n";
    assert!(messages(&found_by(rules, marked)).is_empty());
    let outcome = found_by(rules, "def a(): ...\n");
    assert_eq!(messages(&outcome), ["1:1: python/needs-login: a"]);
}

#[test]
fn a_python_rule_that_reports_an_uncertain_use_gives_a_possible_finding() {
    let rules = r#"
from guardlint import file_rule
@file_rule(uses=["clinic.models.Patient.show"], unknown=UNKNOWN, help="")
def shown(file):
    "Finds it."
    for use in file.uses:
        yield use, "shown"
"#;
    let app = "from clinic import Patient\ndef f(x, y: Patient):\n    x.show()\n    y.show()\n";
    for (unknown, expected) in [("True", 1), ("False", 0)] {
        let folder = project(&[
            (
                "guardlint.toml",
                "select = []\n[python-plugins]\npaths = ['rules.py']\n",
            ),
            ("rules.py", &rules.replace("UNKNOWN", unknown)),
            ("clinic/__init__.py", ""),
            (
                "clinic/models.py",
                "class Patient:\n    def show(self): ...\n",
            ),
            (
                "app.py",
                &app.replace("clinic import", "clinic.models import"),
            ),
        ]);
        let out = run(folder.path(), &["check", "app.py", "--format", "json"]).out;
        let certain = out.replace(' ', "");
        assert_eq!(
            certain.matches("\"certain\":false").count(),
            expected,
            "{out}"
        );
        assert_eq!(certain.matches("\"certain\":true").count(), 1, "{out}");
    }
}

#[test]
fn a_file_that_this_python_cannot_read_does_not_hide_the_others() {
    // Python allows 200 brackets inside each other, and Ruff's parser more.
    let deep = format!("x = 1\ny = {}1{}\n", "(".repeat(201), ")".repeat(201));
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = ['rules.py']\n",
        ),
        (
            "rules.py",
            &PLUGIN.replace("CODE", "yield file.tree.body[0], 'found'"),
        ),
        ("deep.py", &deep),
        ("fine.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check", "deep.py", "fine.py"]);
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    assert!(
        outcome
            .out
            .contains("deep.py:2:1: guardlint/not-checked: `python/noisy` could not check this file: Python 3."),
        "{}",
        outcome.out
    );
    assert!(
        outcome.out.contains("fine.py:1:1: python/noisy: found"),
        "{}",
        outcome.out
    );

    // Also when a rule only asks for the code around something, and even if it catches the error.
    let deep = deep.replace("x = 1", "print()");
    for code in [
        "file.node(file.uses[0])",
        "next(file.parents(file.uses[0]))",
        "next(file.parents(ast.Name('x')))",
        "\n    try: file.node(file.uses[0])\n    except SyntaxError: pass",
    ] {
        let rules = PLUGIN
            .replace("help=", "uses=['builtins.print'], help=")
            .replace("CODE", &format!("import ast; {code}; yield 1, 'found'"));
        let folder = project(&[
            (
                "guardlint.toml",
                "select = []\n[python-plugins]\npaths = ['rules.py']\n",
            ),
            ("rules.py", &rules),
            ("deep.py", &deep),
        ]);
        let outcome = run(folder.path(), &["check", "deep.py"]);
        assert!(
            outcome.out.contains("guardlint/not-checked"),
            "{code}: {}{}",
            outcome.out,
            outcome.err
        );
    }

    for code in [
        "ast.parse('(')",
        "ast.parse('(', file.path)",
        "File('b.py', '(').tree",
    ] {
        let outcome = run_plugin(&format!(
            "import ast; from guardlint import File; {code}; yield 1, ''"
        ));
        assert_eq!(outcome.code, 2, "{code}: {}", outcome.out);
    }
}

#[test]
fn a_file_that_was_not_checked_is_never_recorded_or_called_clean() {
    let rules = PLUGIN.replace("CODE", "yield file.tree.body[0], 'found'");
    let settings = "select = []\n[python-plugins]\npaths = ['rules.py']\n";
    let fine = "x = 1  # guardlint: ignore[python/noisy] needed\ndef f(): ...\n";
    let folder = project(&[
        ("guardlint.toml", settings),
        ("rules.py", &rules),
        ("a.py", "y = 1\n"),
    ]);
    let recorded = run(folder.path(), &["baseline", "--allow-more"]);
    assert_eq!(recorded.code, 0, "{}", recorded.err);
    let before = std::fs::read_to_string(folder.path().join("guardlint-baseline.json")).unwrap();

    let nested = format!("{fine}z = {}1{}\n", "(".repeat(201), ")".repeat(201));
    for broken in [nested.as_str(), &format!("{fine}z = '\0'\n")] {
        std::fs::write(folder.path().join("a.py"), broken).unwrap();
        let outcome = run(folder.path(), &["check"]);
        assert_eq!(outcome.code, 1, "{}{}", outcome.out, outcome.err);
        assert!(
            outcome.out.contains("guardlint/not-checked"),
            "{}",
            outcome.out
        );
        assert!(
            outcome.out.contains("in `allow-in` for the rule"),
            "{}",
            outcome.out
        );
        assert!(!outcome.out.contains("unused-ignore"), "{}", outcome.out);
        assert!(!outcome.err.contains("gone"), "{}", outcome.err);
        let outcome = run(folder.path(), &["baseline", "--allow-more"]);
        assert_eq!(outcome.code, 2, "{}", outcome.out);
        let after = std::fs::read_to_string(folder.path().join("guardlint-baseline.json")).unwrap();
        assert_eq!(before, after);
    }

    // Also when the rule catches the error.
    let caught = PLUGIN.replace(
        "CODE",
        "try:\n        yield file.tree.body[0], 'found'\n    except SyntaxError:\n        return",
    );
    std::fs::write(folder.path().join("rules.py"), caught).unwrap();
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1, "{}{}", outcome.out, outcome.err);
    assert!(
        outcome.out.contains("guardlint/not-checked"),
        "{}",
        outcome.out
    );
    assert!(!outcome.out.contains("say why on that"), "{}", outcome.out);

    let example = "@file_rule(help='h', bad=['x = ' + '(' * 201 + '1' + ')' * 201])\ndef never(file):\n    \
                   'Never finds.'\n    file.tree\n    return []\n";
    let folder = project(&[
        ("guardlint.toml", settings),
        (
            "rules.py",
            &format!("from guardlint import file_rule\n{example}"),
        ),
        ("a.py", ""),
    ]);
    let outcome = run(folder.path(), &["test"]);
    assert_eq!(outcome.code, 1, "{}{}", outcome.out, outcome.err);
    assert!(
        outcome.out.contains("could not check this file"),
        "{}",
        outcome.out
    );
}

#[cfg(unix)]
#[test]
fn python_rules_run_in_the_python_that_the_settings_name() {
    use std::os::unix::fs::PermissionsExt;
    let found = Command::new("python3")
        .args(["-c", "import sys; print(sys.executable)"])
        .output()
        .unwrap();
    let real = String::from_utf8(found.stdout).unwrap();
    // A link won't do: some Pythons only tell the path of the real one.
    let python = format!("#!/bin/sh\nSTARTED=env exec '{}' \"$@\"\n", real.trim());
    for (setting, expected) in [
        ("env", Some("found env\n")),
        ("env/bin/python", Some("found env\n")),
        ("empty", None),
    ] {
        let settings =
            format!("select = []\npython = '{setting}'\n[python-plugins]\npaths = ['rules.py']\n");
        let folder = project(&[
            ("guardlint.toml", &settings),
            (
                "rules.py",
                &PLUGIN.replace(
                    "CODE",
                    "import os; yield 1, f\"found {os.environ['STARTED']}\"",
                ),
            ),
            ("a.py", "x = 1\n"),
            ("env/lib/python3.12/site-packages/x.py", ""),
            ("env/bin/python", &python),
            ("empty/lib/python3.12/site-packages/x.py", ""),
        ]);
        let program = folder.path().join("env/bin/python");
        std::fs::set_permissions(program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let outcome = run(folder.path(), &["check", "a.py"]);
        if let Some(expected) = expected {
            assert!(
                outcome.out.contains(expected),
                "{setting}: {}{}",
                outcome.out,
                outcome.err
            );
        } else {
            assert_eq!(outcome.code, 2, "{}", outcome.out);
            assert!(outcome.err.contains("Set `python`"), "{}", outcome.err);
        }
    }
}

#[test]
fn a_run_can_leave_out_the_code_of_the_project() {
    let rules = format!(
        "open('ran', 'w').close()\n{}",
        PLUGIN.replace("CODE", "yield 1, 'found'")
    );
    let settings = "select = ['python', 'comments']\n[python-plugins]\npaths = ['rules.py']\n\
                    [rules.\"python/noisy\"]\nmessage = 'help'\n";
    let ignored = format!(
        "extend-select = ['typing']\nignore = ['python']\n{}",
        &settings["select = ['python', 'comments']\n".len()..]
    );
    let source = "x = 1  # guardlint: ignore[python/noisy] needed\ngetattr(a, 'b')\n";
    let skip = "--no-python-plugins";
    for (settings, arguments, runs) in [
        (settings, vec!["check"], true),
        (settings, vec!["check", "--select", "python/noisy"], true),
        (settings, vec!["check", "--select", "all"], true),
        (settings, vec!["check", "--select", "attributes"], false),
        (
            settings,
            vec!["check", "--select", "attributes", skip],
            false,
        ),
        (settings, vec!["rules", skip], false),
        (settings, vec!["exceptions", skip], false),
        (settings, vec!["test", skip], false),
        (&ignored, vec!["check"], false),
        (&ignored, vec!["rules"], false),
        (&ignored, vec!["exceptions"], false),
    ] {
        let folder = project(&[
            ("guardlint.toml", settings),
            ("rules.py", &rules),
            ("a.py", source),
        ]);
        let outcome = run(folder.path(), &arguments);
        assert_eq!(
            folder.path().join("ran").exists(),
            runs,
            "{arguments:?}: {}{}",
            outcome.out,
            outcome.err
        );
        assert_ne!(outcome.code, 2, "{arguments:?}: {}", outcome.err);
        assert!(
            !outcome.out.contains("guardlint/"),
            "{arguments:?}: {}",
            outcome.out
        );
        assert_eq!(
            outcome.err.contains("did not run"),
            arguments.contains(&skip),
            "{arguments:?}: {}",
            outcome.err
        );
        if arguments == ["rules"] {
            assert!(
                outcome.out.contains("not loaded: the rules in Python"),
                "{}",
                outcome.out
            );
        }
        if arguments == ["exceptions"] {
            assert!(
                outcome.out.trim_end().ends_with(" python"),
                "{}",
                outcome.out
            );
        }
    }
}

#[test]
fn a_message_that_is_not_text_names_the_file() {
    let outcome = run_plugin_on("x = 1\n", "yield 1, None");
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    assert!(
        outcome.err.contains("while checking a.py"),
        "{}",
        outcome.err
    );
    assert!(outcome.err.contains("has to give text"), "{}", outcome.err);
    let outcome = run_plugin_on("x = 1\n", "yield 1, 'half \\ud800'");
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    assert!(outcome.out.contains("half \\ud800"), "{}", outcome.out);
}

#[test]
fn what_python_warns_about_in_the_code_is_not_shown() {
    let outcome = run_plugin_on("x = '\\d'\n", "yield file.tree.body[0], 'found'");
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    assert!(!outcome.err.contains("Warning"), "{}", outcome.err);
}
