//! The rules that ship with guardlint, and their options.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use guardlint_core::{Config, Engine, RuleEntry, before_and_after};
use serde_json::Value;
use tempfile::TempDir;

use super::since::repository;
use super::{built_in, findings, project, run};

#[test]
fn every_built_in_rule_passes_its_own_examples() {
    let folder = project(&[("guardlint.toml", "")]);
    let outcome = run(folder.path(), &["test"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    assert!(!outcome.out.contains("warning"), "{}", outcome.out);
}

/// Compares what each built-in rule says about its own bad snippets with `tests/messages.txt`. After a
/// change to a rule, a message or a snippet, write that file again and read what changed in it:
///
/// ```sh
/// UPDATE_MESSAGES=1 cargo test --test check as_recorded
/// ```
#[test]
fn what_the_built_in_rules_say_about_their_bad_snippets_is_as_recorded() {
    let record = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/messages.txt");
    let said = what_the_built_in_rules_say();
    if std::env::var_os("UPDATE_MESSAGES").is_some() {
        fs::write(&record, said).unwrap();
        return;
    }
    // Git may have changed the line endings.
    let recorded = fs::read_to_string(&record).unwrap().replace("\r\n", "\n");
    let same = said.lines().zip(recorded.lines());
    let same = same.take_while(|(now, before)| now == before).count();
    let from_there = |text: &str| {
        text.lines()
            .skip(same)
            .take(5)
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(
        said == recorded,
        "the rules no longer say what is in tests/messages.txt, from line {}. If that is meant, run \
         this test again with UPDATE_MESSAGES=1, and read what changed in the file.\n\
         recorded:\n{}\nnow:\n{}",
        same + 1,
        from_there(&recorded),
        from_there(&said),
    );
}

/// Each bad snippet of each rule, and below it the findings: where one starts and ends, and the message.
fn what_the_built_in_rules_say() -> String {
    let folder = project(&[("guardlint.toml", "")]);
    let config = Config::discover(folder.path(), &guardlint_plugins::sections()).unwrap();
    let all = ["all".to_string()];
    let engine = Engine::new(config, &guardlint_plugins::all(), &all).unwrap();

    // Each snippet is seen by its own rule only, as in `guardlint test`. One for a rule that compares files is a
    // project of its own, and one for a rule that compares versions a repository.
    let is_alone = |rule: &RuleEntry| {
        rule.compares_versions() || rule.info().bad.iter().all(|it| it.starts_with(FILE))
    };
    let alone = engine.rules().iter().filter(|rule| is_alone(rule));
    let alone: Vec<&str> = alone.map(|rule| rule.id.as_str()).collect();
    let mut settings = format!("select = [\"all\"]\nignore = {alone:?}\n");
    let path = |rule: usize, snippet: usize| format!("example_{rule}_{snippet}.py");
    for (index, rule) in engine.rules().iter().enumerate() {
        if is_alone(rule) {
            continue;
        }
        settings += &format!(
            "[rules.\"{}\"]\nonly-in = [\"example_{index}_*.py\"]\n",
            rule.id
        );
        for (number, snippet) in rule.info().bad.iter().enumerate() {
            if snippet.starts_with(FILE) {
                continue;
            }
            fs::write(folder.path().join(path(index, number)), snippet).unwrap();
        }
    }
    fs::write(folder.path().join("guardlint.toml"), settings).unwrap();
    let outcome = run(folder.path(), &["check", "--format", "json"]);
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    let findings: Vec<Value> = serde_json::from_str(&outcome.out).unwrap();

    let mut said =
        "What each built-in rule says about its own bad snippets. A test writes this file: see \
                    CONTRIBUTING.md.\n\n"
            .to_string();
    for (index, rule) in engine.rules().iter().enumerate() {
        said += &format!("{}\n{}\n\n", rule.id, "=".repeat(rule.id.len()));
        for (number, snippet) in rule.info().bad.iter().enumerate() {
            let lines: Vec<&str> = snippet.lines().collect();
            for same in lines.chunk_by(|line, next| line == next) {
                said += format!("    {}", same[0]).trim_end();
                if same.len() > 1 {
                    said += &format!("  ({} times)", same.len());
                }
                said.push('\n');
            }
            let path = path(index, number);
            let is_project = snippet.starts_with(FILE);
            let alone = if is_project {
                findings_in_project(&rule.id, snippet)
            } else if rule.compares_versions() {
                findings_of_change(&rule.id, snippet)
            } else {
                Vec::new()
            };
            let mine = findings.iter().filter(|it| it["path"] == path.as_str());
            for found in mine.chain(&alone) {
                assert_eq!(found["rule"], rule.id.as_str(), "{found}");
                if is_project {
                    said += &format!("{}:", found["path"].as_str().unwrap());
                }
                let possible = if found["certain"] == true {
                    ""
                } else {
                    " possible:"
                };
                said += &format!(
                    "{}:{} to {}:{}{possible} {}\n",
                    found["line"],
                    found["column"],
                    found["end_line"],
                    found["end_column"],
                    found["message"].as_str().unwrap()
                );
            }
            said.push('\n');
        }
    }
    said
}

/// What a rule that compares says about a snippet with both versions of a file.
fn findings_of_change(rule: &str, snippet: &str) -> Vec<Value> {
    let (before, after) = before_and_after(snippet).unwrap();
    let folder = repository(&[("guardlint.toml", ""), ("a.py", before)]);
    fs::write(folder.path().join("a.py"), after).unwrap();
    let options = ["--select", rule, "--since", "HEAD", "--format", "json"];
    let outcome = run(folder.path(), &[&["check"], &options[..]].concat());
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    serde_json::from_str(&outcome.out).unwrap()
}

/// Starts each file in a snippet that has several.
const FILE: &str = "# file: ";

/// What a rule finds in a snippet that has several files.
fn findings_in_project(rule: &str, snippet: &str) -> Vec<Value> {
    let settings = format!("select = [\"{rule}\"]\n");
    let mut files = vec![("guardlint.toml", settings.as_str())];
    files.extend(files_of(snippet));
    let outcome = run(project(&files).path(), &["check", "--format", "json"]);
    assert_eq!(outcome.code, 1, "{}\n{snippet}", outcome.err);
    serde_json::from_str(&outcome.out).unwrap()
}

/// The name and text of each file in such a snippet.
fn files_of(snippet: &str) -> Vec<(&str, &str)> {
    let files = snippet.strip_prefix(FILE).unwrap();
    let files = files.split("\n# file: ");
    files
        .map(|file| file.split_once('\n').unwrap_or((file, "")))
        .collect()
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
fn a_phrase_that_the_rule_used_to_need_can_stay_in_the_settings() {
    let rule = "comments/no-unfinished";
    let source = "x = 1  # TODO: ask\ny = 2  # a HACK\nz = 3  # in a temporary directory\nt = 4  # Temporary fix\n";
    for (allow, left) in [
        (
            "\"temporary directory\", \"placeholder\", \"not implemented\"",
            3,
        ),
        ("\"todo\"", 2),
        ("\"hack\", \"todo\", \"temporary\"", 0),
    ] {
        let found = messages(rule, &format!("allow = [{allow}]"), source);
        assert_eq!(found.len(), left, "{allow}: {found:?}");
    }
    let error = refused(rule, "allow = [\"temporry directory\"]");
    assert!(
        error.contains("has no wording that this rule reports"),
        "{error}"
    );
}

#[test]
fn a_note_on_a_change_can_be_allowed_by_its_words() {
    let rule = "comments/no-change-notes";
    let source = "# This now returns a list\n# Now returns 2\n# Fixed: x\n# NEW: y\n# Originally, z\n# Formerly, a\n";
    for (allow, left) in [
        // It was enough before the rule reported "This now returns".
        ("now returns", vec![3, 4, 5, 6]),
        ("now returns a list", vec![2, 3, 4, 5, 6]),
        ("this now returns", vec![2, 3, 4, 5, 6]),
        ("Fixed", vec![1, 2, 4, 5, 6]),
        ("fixed:", vec![1, 2, 4, 5, 6]),
        ("new: y", vec![1, 2, 3, 5, 6]),
        ("originally", vec![1, 2, 3, 4, 6]),
        ("formerly", vec![1, 2, 3, 4, 5]),
        ("now accepts", vec![1, 2, 3, 4, 5, 6]),
    ] {
        let lines: Vec<u32> = messages(rule, &format!("allow = [\"{allow}\"]"), source)
            .iter()
            .map(|found| found.split(' ').next().unwrap().parse().unwrap())
            .collect();
        assert_eq!(lines, left, "{allow}");
    }
    for allow in [
        "Fixed",
        "new:",
        "formerly",
        "originally",
        "this now returns",
        "now returns",
        "now uses",
        "changed",
        "previously",
        "no longer",
    ] {
        let config = format!("[rules.\"{rule}\"]\nallow = [\"{allow}\"]\n");
        let folder = project(&[("guardlint.toml", &config)]);
        let outcome = run(folder.path(), &["test"]);
        assert_eq!(outcome.code, 0, "{allow}: {}{}", outcome.out, outcome.err);
    }
    for (comment, allow, all, left) in [
        ("# New: no longer sorts", "new:", 2, 1),
        ("# NEW:previously 2", "new", 2, 1),
        ("# Fixed: no longer sorts", "fixed", 2, 1),
        ("# Originally this now returns x", "originally", 2, 1),
        ("# Originally, previously 2", "originally", 2, 1),
        ("# Formerly this now uses x", "formerly", 2, 1),
        ("# New: no longer sorts", "no longer", 2, 1),
        ("# New: /items is no longer slow", "new:", 1, 1),
    ] {
        assert_eq!(messages(rule, "", comment).len(), all, "{comment}");
        let found = messages(rule, &format!("allow = [\"{allow}\"]"), comment);
        assert_eq!(found.len(), left, "{allow}: {comment}: {found:?}");
    }
    let wrapped = "\"\"\"Of all shops, this now\n    returns a list.\"\"\"\n";
    assert_eq!(messages(rule, "", wrapped).len(), 1);
    assert!(messages(rule, "allow = [\"now returns\"]", wrapped).is_empty());
    for wrong in [
        "new rows",
        "a fixed width",
        "originally by",
        "originally: x",
        "what now",
    ] {
        let error = refused(rule, &format!("allow = [\"{wrong}\"]"));
        assert!(
            error.contains("has no wording that this rule reports"),
            "{error}"
        );
    }
}

#[test]
fn an_allowed_word_does_not_hide_the_phrase_around_it() {
    let notes = "comments/no-change-notes";
    let source = "y = 2  # the old path was removed\n";
    let found = messages(notes, "allow = [\"changed\", \"removed\"]", source);
    assert_eq!(found.len(), 1, "{found:?}");

    let unfinished = "comments/no-unfinished";
    for (allow, comment, left) in [
        ("\"not implemented\"", "# Not implemented yet", 1),
        ("\"temporary\"", "# fine for the time being", 1),
        ("\"temporary\"", "# temporary fix", 0),
        ("\"temporary\"", "# temporary workaround", 1),
        ("\"temporary\", \"workaround\"", "# temporary workaround", 0),
    ] {
        let found = messages(unfinished, &format!("allow = [{allow}]"), comment);
        assert_eq!(found.len(), left, "{allow}: {comment}");
    }
}

#[test]
fn an_allowed_phrase_can_start_or_end_with_punctuation() {
    let rule = "comments/no-unfinished";
    for (allow, comment) in [
        ("TODO(", "# TODO(bob): x"),
        ("TODO:", "# TODO:x"),
        ("TODO #", "# TODO #12"),
        ("-HACK", "# non-HACK"),
        ("sys.XXX", "# the sys.XXX streams"),
    ] {
        let settings = format!("allow = [\"{allow}\"]");
        assert_eq!(messages(rule, "", comment).len(), 1, "{comment}");
        assert!(messages(rule, &settings, comment).is_empty(), "{allow}");
        assert_eq!(messages(rule, &settings, "# a HACK, XXX, TODO").len(), 3);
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
allow = ["TODO", "for now"]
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
    let old_mac = source.replace('\n', "\r");
    assert_eq!(
        messages(rule, "max = 9", &old_mac),
        ["1 this file has 20 lines, and the limit is 9"]
    );
    let error = refused(rule, "count = \"lines\"");
    assert!(error.contains("bad value for `count`"), "{error}");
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

/// The exit code of a check, or `None` when it had to be stopped, after far longer than a slow machine needs.
fn check_quickly(folder: &TempDir) -> Option<i32> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_guardlint"))
        .arg("check")
        .current_dir(folder.path())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    loop {
        if let Some(status) = command.try_wait().unwrap() {
            return status.code();
        }
        if start.elapsed() > Duration::from_secs(20) {
            command.kill().unwrap();
            command.wait().unwrap();
            return None;
        }
        sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_flag_that_fails_right_after_the_try_is_no_silent_fallback() {
    let lines = |source: &str| messages("exceptions/no-silent-fallback", "", source).len();
    let raise = "if failed:\n    raise RuntimeError\n";
    let set = "failed = True";
    // How the only handler ends, and what comes after the `try`.
    let handler = |then: &str, after: &str| {
        format!("try:\n    x = a()\nexcept KeyError:\n    {then}\n{after}")
    };
    let fails = |then: &str| {
        format!(
            "import sys\n{}",
            handler(set, &format!("if failed:\n    {then}\n"))
        )
    };
    for source in [
        handler(set, raise),
        handler("failed: bool = True", raise),
        handler("failed = other = True", raise),
        handler("failed = True; x = []; y = {}; z = DEFAULT", raise),
        handler("ok = False", "if not ok:\n    raise RuntimeError\n"),
        handler("ok = False", "if ok is False:\n    raise RuntimeError\n"),
        handler("x = None", "if x is None:\n    raise RuntimeError\nelse:\n    b()\n"),
        handler(set, "if failed or strict:\n    raise RuntimeError\n"),
        // An `else` doesn't run after a handler.
        handler(set, &format!("else:\n    failed = False\n{raise}")),
        // It always raises, so nothing is hidden.
        format!("failed = True\n{}", handler(set, raise)),
        format!("import failed\n{}", handler(set, raise)),
        "def f():\n    global x\n    try:\n        a()\n    except KeyError:\n        x = None\n    \
         if x is None:\n        raise RuntimeError\n"
            .to_string(),
        "for y in b:\n    try:\n        if y: continue\n        a()\n    except KeyError:\n        x = None\n    \
         if x is None:\n        raise RuntimeError\n"
            .to_string(),
        "with b:\n    def f():\n        try:\n            a()\n        except KeyError:\n            x = None\n        \
         if x is None:\n            raise RuntimeError\n"
            .to_string(),
        fails("clean()\n    text = 'no'\n    raise RuntimeError(text)"),
        fails("assert False, 'no'"),
        fails("sys.exit(1)"),
        fails("print(1); sys.exit(f'no {x}')"),
        fails("raise SystemExit('no')"),
        fails("raise sys.exit(1)"),
        fails("raise typer.Exit(1)"),
        fails("raise typer.Exit(code=1)"),
        format!("from sys import exit as leave\n{}", fails("leave(1)")),
        handler("assert False", ""),
        handler("x = 1; assert 0, 'never'", ""),
        handler("if b: assert False", ""),
    ] {
        assert_eq!(lines(&source), 0, "{source}");
    }
    for source in [
        handler(set, ""),
        handler("assert x", ""),
        handler("assert True", ""),
        // Something else decides, too.
        handler(set, "if failed and strict:\n    raise RuntimeError\n"),
        handler(set, "if clear() or failed:\n    raise RuntimeError\n"),
        handler(set, "if strict:\n    raise RuntimeError\n"),
        handler(set, "if strict:\n    pass\nelif failed:\n    raise RuntimeError\n"),
        handler("if b: failed = True", raise),
        // Not the flag, but its opposite.
        handler("failed = False", raise),
        handler("failed = True; failed = False", raise),
        handler("failed = True; ﬀ = failed = None", raise),
        handler(set, "if not failed:\n    raise RuntimeError\n"),
        handler("x = None", "if x is not None:\n    raise RuntimeError\n"),
        // The value is a fallback, whatever is raised with it.
        handler("x = 80", "if x > 65535:\n    raise OverflowError\n"),
        handler("x = 1", "if x:\n    raise Redirect(x)\n"),
        handler("x = 1", "if True:\n    raise Redirect(x)\n"),
        handler("x = 1", "raise Redirect(x)\n"),
        handler("x = 1", "assert False, 'never returns'\n"),
        handler("x = 1", "if x == 'quit':\n    done()\nelse:\n    raise Redirect(x)\n"),
        // Something in the handler may change it.
        handler("failed = True; x = clear()", raise),
        handler("failed = True; x = (failed := False)", raise),
        handler("failed = True; failed, x = b", raise),
        handler("failed = True; del failed", raise),
        // Something in between may change it, or leave.
        handler(set, &format!("finally:\n    failed = False\n{raise}")),
        handler(set, &format!("print(1)\n{raise}")),
        handler(set, &format!("failed = False\n{raise}")),
        handler(set, &format!("for failed in b: pass\n{raise}")),
        handler(set, &format!("try:\n    c()\nexcept OSError as failed:\n    log(failed)\n{raise}")),
        handler(set, "def f():\n    if failed:\n        raise RuntimeError\n"),
        "try:\n    a()\nexcept KeyError as x:\n    x = None\nif x is None:\n    raise RuntimeError\n".to_string(),
        "try:\n    a()\nexcept* KeyError:\n    x = None\nexcept* OSError as error:\n    log(error)\n    x = 1\n\
         if x is None:\n    raise RuntimeError\n"
            .to_string(),
        // Only one of two handlers sets it.
        "try:\n    a()\nexcept KeyError:\n    x = None\nexcept OSError:\n    x = 1\n\
         if x is None:\n    raise RuntimeError\n"
            .to_string(),
        "for y in b:\n    try:\n        a()\n    except KeyError:\n        failed = True\n        continue\n    \
         if failed:\n        raise RuntimeError\n"
            .to_string(),
        // It may not fail.
        fails("print(1)"),
        fails("if strict:\n        raise RuntimeError"),
        fails("if strict: return\n    raise RuntimeError"),
        fails("yield x\n    raise RuntimeError"),
        fails("x = yield\n    raise RuntimeError"),
        fails("def f():\n        raise RuntimeError"),
        fails("sys.exit()"),
        fails("sys.exit(0)"),
        fails("sys.exit(256)"),
        fails("sys.exit(None)"),
        fails("sys.exit(run(x))"),
        fails("sys.exit(0)\n    raise RuntimeError"),
        fails("raise SystemExit"),
        // These don't say that anything went wrong.
        fails("raise StopIteration"),
        fails("raise StopIteration(x)"),
        fails("raise StopAsyncIteration"),
        format!("from builtins import StopIteration as Stop\n{}", fails("raise Stop")),
        fails("raise typer.Exit()"),
        fails("raise typer.Exit(code=0)"),
        fails("raise click.exceptions.Exit"),
        format!("from sys import exit as leave\n{}", fails("leave(0); raise RuntimeError")),
        fails("raise SystemExit(0)"),
        fails("raise SystemExit(run(x))"),
        // The call ends the program before anything is raised.
        fails("raise sys.exit(0)"),
        fails("raise exit()"),
        fails("raise quit(0)"),
        fails("raise os._exit(0)"),
        format!("from sys import exit as leave\n{}", fails("raise leave(0)")),
        fails("exit = print; exit(1)"),
    ] {
        assert_eq!(lines(&source), 1, "{source}");
    }
}

#[test]
fn a_flag_counts_only_where_its_raise_gets_out() {
    let lines = |source: &str| messages("exceptions/no-silent-fallback", "", source).len();
    let hides = "try:\n    a()\nexcept KeyError:\n    x = None\n";
    let check = "if x is None:\n    raise RuntimeError\n";
    // What is around the `try`, and how many findings there are with the check inside of that. With the
    // check after it, there is always one.
    for (before, after, expected) in [
        ("if b:\n", "", 0),
        ("if b:\n    pass\nelif c:\n", "else:\n    pass\n", 0),
        ("for y in b:\n", "", 0),
        ("for y in b:\n    pass\nelse:\n", "", 0),
        ("while b:\n", "", 0),
        ("class A:\n", "", 0),
        ("match b:\n  case 1:\n", "", 0),
        ("with lock:\n", "", 1),
        ("with suppress(RuntimeError):\n", "", 1),
        ("with suppress(RuntimeError):\n  if b:\n", "", 1),
        ("try:\n", "finally:\n    c()\n", 1),
        ("while b:\n  try:\n", "  finally:\n    break\n", 1),
        ("try:\n    c()\nexcept OSError:\n", "", 1),
        ("try:\n    c()\nexcept OSError:\n    raise\nelse:\n", "", 1),
        ("try:\n    c()\nfinally:\n", "", 1),
    ] {
        let inside = |text: &str| {
            let lines = text.lines().map(|line| format!("        {line}\n"));
            lines.collect::<String>()
        };
        let near = format!("{before}{}{}{after}", inside(hides), inside(check));
        assert_eq!(lines(&near), expected, "{near}");
        let far = format!("{before}{}{after}{check}", inside(hides));
        assert_eq!(lines(&far), 1, "{far}");
    }
}

#[test]
fn many_handlers_that_keep_the_error_are_read_quickly() {
    let each = "    try:\n        a()\n    except OSError as error:\n        last = error\n";
    let folder = project(&[
        (
            "guardlint.toml",
            "select = [\"exceptions/no-silent-fallback\"]\n",
        ),
        ("a.py", &format!("def f():\n{}", each.repeat(12_000))),
    ]);
    assert_eq!(check_quickly(&folder), Some(1));
}

#[test]
fn deeply_nested_branches_in_a_handler_are_read_quickly() {
    let nested = |levels: &[&str], innermost: &str| {
        let mut source = "try:\n    a()\nexcept KeyError:\n".to_string();
        let mut indent = 4;
        for line in levels.iter().cycle().take(60 * levels.len()) {
            // What has its body on the same line, such as `if x: raise`, holds nothing deeper.
            source += &format!("{:indent$}{line}\n", "");
            if line.ends_with(':') {
                indent += 4;
            }
        }
        source + &format!("{:indent$}{innermost}\n", "")
    };
    for levels in [
        &["if x:"][..],
        &["if x: raise", "elif y:"],
        &["if x: raise", "else:"],
        &["match x:", "case 1:"],
    ] {
        for (innermost, expected) in [("raise", 0), ("b = 1", 1)] {
            let folder = project(&[
                (
                    "guardlint.toml",
                    "select = [\"exceptions/no-silent-fallback\"]\n",
                ),
                ("a.py", &nested(levels, innermost)),
            ]);
            assert_eq!(
                check_quickly(&folder),
                Some(expected),
                "{levels:?} with `{innermost}`"
            );
        }
    }
}

#[test]
fn many_flags_that_fail_are_read_quickly() {
    let one =
        "try:\n    a()\nexcept KeyError:\n    x = None\nif x is None:\n    raise RuntimeError\n";
    let folder = project(&[
        (
            "guardlint.toml",
            "select = [\"exceptions/no-silent-fallback\"]\n",
        ),
        ("a.py", &one.repeat(20_000)),
    ]);
    assert_eq!(check_quickly(&folder), Some(0));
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
fn more_settings_of_a_checker_are_not_a_reason() {
    let source = r"# pyright: strict, reportAny = none, reportMissingImports=error
a = 1  # pylint: disable=no-member, disable=no-name-in-module
b = 1  # pylint: disable=no-member; enable=no-name-in-module
c = 1  # pylint: disable=no-member; made at run time
# pyright: basic, or it finds too much
# pyright: strict, reportMissingImports=error
d = 1
# pyright: basic, strictListInference=true
";
    let rule = "typing/no-unexplained-ignore";
    let expected = [1, 2, 3, 8].map(|line| format!("{line} {rule}"));
    assert_eq!(built_in(rule, source), expected);
    let old_mac = "# The code is older than its types.\r# pyright: basic\r";
    assert!(built_in(rule, old_mac).is_empty());
}

#[test]
fn the_help_for_a_bare_ignore_starts_with_deleting_it() {
    let config = "select = [\"typing/no-unexplained-ignore\"]\n";
    let folder = project(&[
        ("guardlint.toml", config),
        ("a.py", "x = 1  # noqa: E501\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    let delete = outcome.out.find("delete it if not");
    let explain = outcome.out.find("add the reason");
    assert!(delete.is_some() && delete < explain, "{}", outcome.out);
    assert!(
        outcome.out.contains("`--extend-select RUF100`"),
        "{}",
        outcome.out
    );
}

#[test]
fn many_unclosed_brackets_in_a_comment_are_read_quickly() {
    let source = format!("x = 1  {}\n", "# type: ignore [".repeat(40_000));
    let start = Instant::now();
    let rule = "typing/no-unexplained-ignore";
    assert_eq!(built_in(rule, &source), [format!("1 {rule}")]);
    assert!(start.elapsed() < Duration::from_secs(20));
}

#[test]
fn every_phrase_in_every_docstring_is_found() {
    let source = r#"def f(): """Empty for now."""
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
    let config =
        "select = [\"structure\"]\n[rules.\"structure/max-instance-attributes\"]\nmax = 1\n";
    let folder = project(&[("guardlint.toml", config), ("a.py", source)]);
    let out = run(folder.path(), &["check"]).out;
    assert!(out.contains("`A` has 2 attributes"), "{out}");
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

/// Files `m0.py` to `m<count>.py`, each of which imports the next, and the last one the first.
fn ring(count: usize) -> TempDir {
    let folder = project(&[(
        "guardlint.toml",
        "select = [\"structure/no-import-cycles\"]\n",
    )]);
    for number in 0..count {
        let text = format!("import m{}\n", (number + 1) % count);
        fs::write(folder.path().join(format!("m{number}.py")), text).unwrap();
    }
    folder
}

#[test]
fn a_long_cycle_is_shortened_and_the_same_for_one_file() {
    let folder = ring(12);
    let whole = run(folder.path(), &["check", "--format", "json"]);
    let whole: Vec<Value> = serde_json::from_str(&whole.out).unwrap();
    assert_eq!(whole.len(), 12);
    let one = run(folder.path(), &["check", "--format", "json", "m3.py"]);
    let one: Vec<Value> = serde_json::from_str(&one.out).unwrap();
    assert_eq!(
        one[0]["message"],
        "this import is part of a cycle: m3.py -> m4.py -> m5.py -> m6.py -> 5 more files -> m0.py -> m1.py -> m2.py -> m3.py"
    );
    assert_eq!(one.len(), 1);
    assert!(whole.contains(&one[0]));
}

#[test]
fn a_huge_cycle_is_read_quickly() {
    assert_eq!(check_quickly(&ring(3000)), Some(1));
}

#[test]
fn a_function_is_not_called_unused_while_a_file_can_not_be_read() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = [\"structure/no-unused-private-function\"]\n",
        ),
        ("cart.py", "def _total():\n    return 1\n"),
        ("main.py", "from cart import _total\nprint(_total()\n"),
    ]);
    let whole = run(folder.path(), &["check"]);
    assert!(
        whole.out.contains("guardlint/syntax-error"),
        "{}",
        whole.out
    );
    assert!(!whole.out.contains("no-unused"), "{}", whole.out);
    let one = run(folder.path(), &["check", "cart.py"]);
    assert_eq!(one.code, 0, "{}", one.out);
    assert!(one.err.contains("could not read `main.py`"), "{}", one.err);
    fs::write(folder.path().join("main.py"), "print(1)\n").unwrap();
    let whole = run(folder.path(), &["check"]);
    assert!(whole.out.contains("uses `_total`"), "{}", whole.out);
}

#[test]
fn rules_that_seldom_lead_to_a_change_are_off_until_asked_for() {
    let source = r"class Row:
    def __init__(self):
        self.a = self.b = self.c = self.d = 1
        self.e = self.f = self.g = self.h = 1
vars(row)
def show(row: object): ...
";
    let rules = [
        "1 structure/max-instance-attributes",
        "5 attributes/no-dict-access",
        "6 typing/no-object",
    ];
    let with = |config: &str| findings(&[("guardlint.toml", config), ("a.py", source)]);
    assert_eq!(with(""), Vec::<String>::new());
    for finding in rules {
        let rule = &finding[2..];
        assert_eq!(with(&format!("extend-select = [\"{rule}\"]")), [finding]);
    }
    let settings = "[rules.\"structure/max-instance-attributes\"]\nmax = 1\n";
    assert_eq!(with(settings), Vec::<String>::new());
}

#[test]
fn unfinished_work_is_found_without_asking_for_it() {
    let source = "x = 1  # TODO: ask the shop\ny = 2  # fine for now\nz = 3  # a placeholder\n";
    assert_eq!(
        findings(&[("guardlint.toml", ""), ("a.py", source)]),
        ["1 comments/no-unfinished", "2 comments/no-unfinished"]
    );
}

#[test]
fn a_bare_to_do_is_found_at_every_kind_of_line_end() {
    let rule = "comments/no-unfinished";
    for source in [
        "x = 1#todo",
        "x = 1  # todo \ny = 2\n",
        "#todo\r\nx = 1\r\n",
        "# ToDo\rx = 1\r",
    ] {
        assert_eq!(messages(rule, "", source).len(), 1, "{source:?}");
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

const OLD_GENERICS: &str = r#"from typing import AnyStr, ParamSpec, TypeVar
from typing_extensions import TypeVar as Newer

T = TypeVar("T")
P = ParamSpec(name="P")
D = Newer("D", default=int)

class Names(list[T]):
    def join(self, by: AnyStr) -> None: ...

def is_variable(x: object) -> bool:
    return isinstance(x, TypeVar)
"#;

#[test]
fn old_generics_are_reported_where_they_are_declared() {
    assert_eq!(
        messages("modern/no-old-generics", "", OLD_GENERICS),
        [
            "4 `T` is declared with `TypeVar`, as before Python 3.12",
            "5 `P` is declared with `ParamSpec`, as before Python 3.12",
            "6 `D` is declared with `TypeVar`, as before Python 3.12",
            "9 `AnyStr` is a type variable from before Python 3.12",
        ]
    );
}

/// The lines with old generics, in a project with these files for its settings.
fn old_generics_with(settings: &[(&str, &str)]) -> Vec<String> {
    let mut files = settings.to_vec();
    files.push(("a.py", OLD_GENERICS));
    let found = findings(&files);
    found
        .iter()
        .map(|line| line.replace(" modern/no-old-generics", ""))
        .collect()
}

#[test]
fn old_generics_follow_the_python_of_the_project() {
    let on = "extend-select = [\"modern\"]\n";
    let requires = |version: &str| format!("[project]\nrequires-python = \"{version}\"\n");
    // Nothing says which Python it is, so being selected is enough.
    let all = ["4", "5", "6", "9"];
    assert_eq!(old_generics_with(&[("guardlint.toml", on)]), all);
    assert_eq!(
        old_generics_with(&[
            ("guardlint.toml", on),
            ("pyproject.toml", &requires(">=3.13"))
        ]),
        all
    );
    // A type parameter can't have a default yet.
    let without_default = ["4", "5", "9"];
    assert_eq!(
        old_generics_with(&[
            ("guardlint.toml", on),
            ("pyproject.toml", &requires(">=3.12,<4"))
        ]),
        without_default
    );
    // The setting wins.
    assert_eq!(
        old_generics_with(&[
            (
                "guardlint.toml",
                &format!("{on}target-version = \"py312\"\n")
            ),
            ("pyproject.toml", &requires(">=3.10"))
        ]),
        without_default
    );
    let in_one_file = format!("{}[tool.guardlint]\n{on}", requires(">=3.10"));
    assert!(old_generics_with(&[("pyproject.toml", &in_one_file)]).is_empty());
}

#[test]
fn rules_for_a_newer_python_say_that_they_do_not_run() {
    let old = "extend-select = [\"modern\"]\ntarget-version = \"py311\"\n";
    let folder = project(&[("guardlint.toml", old), ("a.py", OLD_GENERICS)]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    let note = "supports Python 3.11, so these rules do not run";
    assert!(outcome.err.contains(note), "{}", outcome.err);
    assert!(
        outcome.err.contains("modern/no-old-generics (3.12)"),
        "{}",
        outcome.err
    );
    let listed = run(folder.path(), &["rules"]).out;
    let (_, off) = listed.split_once("Not running:").unwrap();
    assert!(off.contains("modern/no-old-generics"), "{listed}");
    // The examples of a rule are not code of the project.
    let tested = run(folder.path(), &["test"]);
    assert_eq!(tested.code, 0, "{}", tested.out);
    assert!(!tested.err.contains(note), "{}", tested.err);
    // With nothing else selected, nothing would be checked.
    let alone = run(
        folder.path(),
        &["check", "--select", "modern/no-old-generics"],
    );
    assert_eq!(alone.code, 2, "{}", alone.out);
    // Nobody who did not ask for these rules has to hear about them.
    let folder = project(&[
        ("guardlint.toml", "target-version = \"py311\"\n"),
        ("a.py", OLD_GENERICS),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!((outcome.code, outcome.err.as_str()), (0, ""));
}

#[test]
fn a_required_python_that_is_unclear_is_mentioned_when_it_matters() {
    let pyproject = "[project]\nrequires-python = \"^3.11\"\n";
    let with = |settings: &str| {
        let folder = project(&[
            ("guardlint.toml", settings),
            ("pyproject.toml", pyproject),
            ("a.py", OLD_GENERICS),
        ]);
        (
            run(folder.path(), &["check"]),
            run(folder.path(), &["test"]).err,
        )
    };
    let (checked, tested) = with("extend-select = [\"modern\"]\n");
    assert_eq!(checked.code, 1);
    assert!(
        checked.err.contains("`requires-python` is \"^3.11\""),
        "{}",
        checked.err
    );
    assert_eq!(tested, "");
    assert_eq!(with("").0.err, "");
}

#[test]
fn a_rule_that_a_newer_python_makes_needless_says_that_it_does_not_run() {
    let with = |select: &str, python: &str| {
        let folder = project(&[
            ("guardlint.toml", select),
            (
                "pyproject.toml",
                &format!("[project]\nrequires-python = \"{python}\"\n"),
            ),
            ("a.py", "open('a.txt')\n"),
        ]);
        run(folder.path(), &["check"])
    };
    let on = "extend-select = [\"guesses/no-default-encoding\"]\n";
    for python in [">=3.10", ">=3.14,<3.16"] {
        let outcome = with(on, python);
        assert_eq!((outcome.code, outcome.err.as_str()), (1, ""));
    }
    let outcome = with(on, ">=3.15");
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    assert!(
        outcome.err.contains("no Python before 3.15")
            && outcome.err.contains("guesses/no-default-encoding (3.15)"),
        "{}",
        outcome.err
    );
    // Nobody who did not ask for the rule has to hear about it.
    assert_eq!(with("", ">=3.15").err, "");
}

#[test]
fn a_target_version_is_written_as_in_ruff() {
    for wrong in ["3.12", "py3", "py27", "py3.12", "py3+12"] {
        let config = format!("target-version = \"{wrong}\"\n");
        let folder = project(&[("guardlint.toml", &config), ("a.py", "x = 1\n")]);
        let outcome = run(folder.path(), &["check"]);
        assert_eq!(outcome.code, 2, "{}", outcome.out);
        assert!(outcome.err.contains("\"py312\""), "{}", outcome.err);
    }
}

/// The findings of one rule of `modern`, in a project for this Python.
fn modern(rule: &str, python: &str, source: &str) -> Vec<String> {
    let id = format!("modern/{rule}");
    let config = format!("select = [\"{id}\"]\ntarget-version = \"{python}\"\n");
    let folder = project(&[("guardlint.toml", &config), ("a.py", source)]);
    let outcome = run(folder.path(), &["check"]);
    assert_ne!(outcome.code, 2, "{}", outcome.err);
    outcome
        .out
        .lines()
        .filter_map(|line| {
            let (line, rest) = line.strip_prefix("a.py:")?.split_once(':')?;
            Some(format!("{line} {}", rest.split_once(&format!("{id}: "))?.1))
        })
        .collect()
}

#[test]
fn a_backport_is_reported_once_every_supported_python_has_the_original() {
    let source = "\
import pytz, tomli
from backports import zoneinfo, zstd
from importlib_metadata import version
";
    let zones = "1 `pytz` is not needed since Python 3.9: use zoneinfo, and add the package tzdata for systems without time zones, such as Windows";
    let zones_too = "2 `backports.zoneinfo` is not needed since Python 3.9: use zoneinfo, and add the package tzdata for systems without time zones, such as Windows";
    let metadata = "3 `importlib_metadata` is not needed since Python 3.10: use importlib.metadata";
    let toml = "1 `tomli` is not needed since Python 3.11: use tomllib";
    let zstd = "2 `backports.zstd` is not needed since Python 3.14: use compression.zstd, tarfile or zipfile";
    let on = |python| modern("no-backports", python, source);
    assert_eq!(on("py39"), [zones, zones_too]);
    assert_eq!(on("py310"), [zones, zones_too, metadata]);
    assert_eq!(on("py311"), [zones, toml, zones_too, metadata]);
    assert_eq!(on("py314"), [zones, toml, zones_too, zstd, metadata]);
}

#[test]
fn an_import_fallback_is_reported_once_every_supported_python_has_the_import() {
    let source = "\
try:
    from typing import Self, override
except ImportError:
    from typing_extensions import Self, override

try:
    import tomllib
except ImportError:
    tomllib = None

try:
    import distutils
except ImportError:
    distutils = None
";
    let on = |python| modern("no-import-fallback", python, source);
    assert!(on("py310").is_empty());
    let toml = |python| {
        format!(
            "7 `tomllib` is in the standard library since Python {python} at the latest, so it can \
             be imported without a fallback"
        )
    };
    assert_eq!(on("py311"), [toml("3.11")]);
    // `distutils` left in 3.12, so its fallback is needed whatever the oldest version is.
    assert_eq!(
        on("py312"),
        [
            "2 `typing.Self`, `typing.override` are in the standard library since Python 3.12 at \
             the latest, so they can be imported without a fallback",
            &toml("3.12"),
        ]
    );
}

#[test]
fn an_event_loop_is_reported_once_where_it_is_made_and_run() {
    let source = "\
import asyncio

asyncio.new_event_loop().run_until_complete(work())
loop = asyncio.get_event_loop()
loop.run_until_complete(work())

def run(loop):
    loop.run_until_complete(work())
";
    let by_hand = "handles the event loop by hand";
    assert_eq!(
        modern("no-manual-event-loop", "py311", source),
        [
            format!("3 `new_event_loop` {by_hand}"),
            format!("4 `get_event_loop` {by_hand}"),
            format!("5 `run_until_complete` {by_hand}"),
            format!(
                "8 `run_until_complete` {by_hand}, if this is asyncio's: the object has no known type"
            ),
        ]
    );
}

#[test]
fn changing_the_folder_back_by_hand_is_not_said_to_be_missing() {
    let source = "\
import os

old = os.getcwd()
os.chdir('build')
try:
    run()
finally:
    os.chdir(old)
";
    let message =
        "`chdir` changes the folder for the whole program, and does not change it back by itself";
    assert_eq!(
        modern("no-os-chdir", "py311", source),
        [format!("4 {message}"), format!("8 {message}")]
    );
}

#[test]
fn the_help_for_a_hash_with_settings_keeps_them() {
    let source = "\
import hashlib

def short(file) -> str:
    digest = hashlib.blake2b(digest_size=8)
    while chunk := file.read(8192):
        digest.update(chunk)
    return digest.hexdigest()
";
    let config = "select = [\"modern/no-manual-file-digest\"]\ntarget-version = \"py311\"\n";
    let folder = project(&[("guardlint.toml", config), ("a.py", source)]);
    let outcome = run(folder.path(), &["check"]);
    assert!(outcome.out.contains("a.py:5:"), "{}", outcome.out);
    // The name alone would give the hash of 64 bytes, without an error.
    assert!(
        outcome.out.contains(
            "For a hash that has settings, such as `digest_size=8` or `usedforsecurity=False`, or \
             other data in it, pass `lambda: digest` instead of the name"
        ),
        "{}",
        outcome.out
    );
}

#[test]
fn removing_the_future_import_warns_of_names_that_only_the_type_checker_has() {
    let plain = "1 Python 3.14 no longer needs this import";
    let warns = format!(
        "{plain}, but without it, reading an annotation fails if it has a name that is only \
         imported under `if TYPE_CHECKING:`"
    );
    let message = |rest: &str| {
        let source = format!("from __future__ import annotations\n{rest}\n");
        modern("no-future-annotations", "py314", &source)
    };
    for missing in [
        "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from shapes import Circle",
        "import typing as t\nif t.TYPE_CHECKING:\n    import shapes",
        "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from shapes import *",
    ] {
        assert_eq!(message(missing), [warns.as_str()], "{missing}");
    }
    for there in [
        "from shapes import Circle",
        "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from shapes import Circle\nelse:\n    Circle = object",
        "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    print()",
    ] {
        assert_eq!(message(there), [plain], "{there}");
    }
}

#[test]
fn a_marker_that_is_called_sentinel_needs_another_name() {
    let source = "\
def merge(items):
    sentinel = object()
    other = object()

sentinel: object = object()
";
    let bare = "is a bare `object()`, which no type can name and whose copy is another object";
    // `sentinel = sentinel("sentinel")` in a function raises UnboundLocalError.
    let rename = "Give it another name too: `sentinel` is now the builtin that makes one";
    assert_eq!(
        modern("no-object-sentinel", "py315", source),
        [
            format!("2 `sentinel` {bare}. {rename}"),
            format!("3 `other` {bare}"),
            format!("5 `sentinel` {bare}. {rename}"),
        ]
    );
}

#[test]
fn a_function_that_has_deprecated_and_warns_by_hand_is_told_what_to_remove() {
    let source = "\
import warnings
import typing_extensions as te
from warnings import deprecated as old

@old('use new', category=None)
def silent() -> None:
    warnings.warn('use new', DeprecationWarning, stacklevel=2)

class Some:
    @property
    @te.deprecated('use new')
    def twice(self) -> int:
        warnings.warn('use new', DeprecationWarning, stacklevel=2)
        return 1

@warnings.deprecated('use New', category=None)
class Old:
    if True:
        def __init__(self) -> None:
            warnings.warn('use New', DeprecationWarning, stacklevel=2)

    class Inner:
        def __init__(self) -> None:
            warnings.warn('use New', DeprecationWarning, stacklevel=2)

    def make(self) -> None:
        def __init__() -> None:
            warnings.warn('use New', DeprecationWarning, stacklevel=2)

class Made:
    @warnings.deprecated('use make()')
    def __init__(self) -> None:
        warnings.warn('use make()', DeprecationWarning, stacklevel=2)

@other.deprecated('use new')
def unknown() -> None:
    warnings.warn('use new', DeprecationWarning, stacklevel=2)
";
    let silent = "has `@deprecated` and warns by hand too: remove `category=None` and this call";
    let running = "only running the code shows that";
    assert_eq!(
        modern("no-manual-deprecation", "py313", source),
        [
            format!("7 `silent` {silent}"),
            "13 `twice` has `@deprecated`, which warns already: remove this call".to_string(),
            format!("20 this class {silent}"),
            format!("24 {running} this class is deprecated"),
            format!("28 {running} this class is deprecated"),
            "33 `__init__` has `@deprecated`, which warns already: remove this call".to_string(),
            format!("37 {running} `unknown` is deprecated"),
        ]
    );
}

#[test]
fn a_whole_group_runs_only_what_the_python_of_the_project_has() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = [\"modern\"]\ntarget-version = \"py312\"\n",
        ),
        (
            "a.py",
            "from __future__ import annotations\nimport os\n_MISSING = object()\nos.walk(\".\")\n",
        ),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert!(outcome.out.contains("a.py:4:1: modern/no-os-walk"));
    assert!(
        outcome.out.contains("1 problem in 1 file"),
        "{}",
        outcome.out
    );
    // One line names all that do not run.
    let notes: Vec<&str> = outcome.err.lines().collect();
    assert_eq!(notes.len(), 1, "{}", outcome.err);
    for rule in [
        "no-future-annotations (3.14)",
        "no-object-sentinel (3.15)",
        "no-typeguard (3.13)",
    ] {
        assert!(notes[0].contains(rule), "{}", outcome.err);
    }
}

#[test]
fn looking_an_attribute_up_by_name_is_one_finding() {
    let source = "vars(user)['name']
user.__dict__.get('name')
user.__dict__[name] = 1
user.__getattribute__('name')
dict(user.__dict__)
vars(user).items()
vars()['name']
from builtins import vars as v
v(user)['name']
print(user.__dict__['a'], user.__dict__)
";
    let rules = |select: &str| built_in(select, source);
    assert_eq!(
        rules("attributes/no-dynamic-access"),
        ["1", "2", "3", "4", "9", "10"].map(|line| format!("{line} attributes/no-dynamic-access"))
    );
    let both = rules("attributes/no-dynamic-access\", \"attributes/no-dict-access");
    let dict: Vec<&str> = both
        .iter()
        .filter_map(|found| found.strip_suffix(" attributes/no-dict-access"))
        .collect();
    // Line 7 is about the variables of the function.
    assert_eq!(dict, ["5", "6", "10"]);
}

#[test]
fn testing_for_an_attribute_and_dunder_methods_are_dynamic_access() {
    let source = r#"'name' in vars(user)
name not in user.__dict__
0 < 1 in user.__dict__
user.__setattr__("name", 1)
user.__delattr__("name")
object.__getattribute__(user, "name")
object.__setattr__(user, "name", 1)
object.__delattr__(user, "name")
"name" in vars()
"name" == vars(user)
"name" in dict(user.__dict__)
vars(user) in seen
class Frozen:
    def __init__(self):
        object.__setattr__(self, "name", 1)
        super().__setattr__("name", 1)
        self.kept = object.__getattribute__(self, "name")
    def __setattr__(self, name, value):
        self.other.__setattr__(name, value)
        object.__setattr__(self.other, name, value)
    def __delattr__(self, name):
        object.__delattr__(self, "name")
        super(Frozen, self).__delattr__("name")
class Meta(type):
    def __call__(cls):
        type.__setattr__(cls, "name", 1)
"#;
    let hidden =
        |name: &str| format!("`{name}` hides which attribute is used from the type checker");
    let variable =
        |name: &str| format!("`{name}` uses an attribute whose name is not a plain string");
    assert_eq!(
        messages("attributes/no-dynamic-access", "", source),
        [
            format!("1 {}", hidden("vars")),
            format!("2 {}", variable("__dict__")),
            format!("3 {}", variable("__dict__")),
            format!("4 {}", hidden("__setattr__")),
            format!("5 {}", hidden("__delattr__")),
            format!("6 {}", hidden("__getattribute__")),
            format!("7 {}", hidden("__setattr__")),
            format!("8 {}", hidden("__delattr__")),
        ]
    );
    // `user.name = 1` fails on a frozen object, so the help says what works.
    let folder = project(&[
        (
            "guardlint.toml",
            "select = ['attributes/no-dynamic-access']\n",
        ),
        ("a.py", "object.__setattr__(user, 'name', 1)\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert!(
        outcome.out.contains("`dataclasses.replace`"),
        "{}",
        outcome.out
    );
    // The other rule has the rest, and nothing twice. `vars()` on line 9 has the variables of a function.
    let both = built_in(
        "attributes/no-dynamic-access\", \"attributes/no-dict-access",
        source,
    );
    let dict: Vec<&str> = both
        .iter()
        .filter_map(|found| found.strip_suffix(" attributes/no-dict-access"))
        .collect();
    assert_eq!(
        dict,
        [
            "10", "11", "12", "15", "16", "17", "19", "20", "22", "23", "26"
        ]
    );
}

#[test]
fn only_a_version_block_in_a_docstring_may_tell_what_changed() {
    let source = "def f():
    \"\"\"Sort.

    .. versionchanged:: 2.0
        It is no longer in place.

        And no longer slow.
    .. deprecated:: 3.0 no longer needed

    /// version-changed | 2.0
    It no longer copies.
    ///
    It is no longer stable.
    \"\"\"
    # .. versionchanged:: 2.0 no longer sorts


def g():
    \"\"\".. versionadded:: 2.0
        Previously in h.

    This no longer sorts.

    /// version-control
    It was changed.
    ///
    /// version-added
    Previously slow.
    \"\"\"
";
    assert_eq!(
        built_in("comments/no-change-notes", source),
        [13, 15, 22, 25, 28].map(|line| format!("{line} comments/no-change-notes"))
    );
}

#[test]
fn a_helper_that_hides_errors_is_named_at_each_call() {
    let source = "def _try(fn):
    try:
        return fn()
    except Exception:
        return None

x = _try(lambda: a.b())
y = [_try(z) for z in x]
";
    assert_eq!(
        messages("exceptions/no-error-hiding-helper", "", source),
        [
            "7 `_try` hides errors in here that nobody expected, even a typing mistake",
            "8 `_try` hides errors in here that nobody expected, even a typing mistake",
        ]
    );
}

#[test]
fn a_call_to_something_else_with_the_name_of_a_hiding_helper_is_left_alone() {
    let helper = "def run(fn):
    try:
        return fn()
    except Exception:
        return None
";
    let hiding = |indent: &str| -> String {
        helper
            .lines()
            .map(|line| format!("{indent}{line}\n"))
            .collect()
    };
    let method = hiding("    ").replace("(fn):", "(self, fn):");
    let inner = hiding("    ");
    let left_alone = [
        format!("from jobs import run\ndef outer():\n{inner}    return run\nrun(task)\n"),
        format!("{helper}def f(run):\n    run(task)\n"),
        format!("{helper}def f():\n    from jobs import run\n    run(task)\n"),
        format!("{helper}def f():\n    run = jobs.run\n    run(task)\n"),
        format!("{helper}f = lambda run: run(task)\n"),
        format!("{helper}x = [run(task) for run in jobs]\n"),
        format!("{helper}match a:\n    case run:\n        run(task)\n"),
        format!("{helper}[(run := each) for each in jobs]\nrun(task)\n"),
        format!("try:\n    from jobs import run\nexcept ImportError:\n{inner}run(task)\n"),
        // A method is no plain function, also not inside its class.
        format!("class A:\n{method}    def f(self):\n        run(task)\n"),
        // The class around the call has nothing to do with the one that has the helper.
        format!(
            "from jobs import Base\nclass A:\n{method}class B(Base):\n    def f(self):\n        self.run(task)\n"
        ),
        format!("class A:\n{method}class B:\n    def f(self):\n        self.run(task)\n"),
        format!("class A:\n{method}def f(self):\n    self.run(task)\n"),
        format!("class A:\n{method}def f(A):\n    A.run(task)\n"),
        format!(
            "class A:\n{method}class B(A):\n    pass\nclass C(A):\n    def run(self, fn):\n        return fn()\nclass D(B, C):\n    def f(self):\n        self.run(task)\n"
        ),
        // `y` may be anything that has a `run`.
        format!("class A:\n{method}def f(y=None):\n    y = y or A()\n    y.run(task)\n"),
        // This inherits from the class that it replaces.
        "class A(A):\n    def f(self):\n        self.run(task)\n".to_string() + helper,
    ];
    for source in left_alone {
        let found = messages("exceptions/no-error-hiding-helper", "", &source);
        assert!(found.is_empty(), "{source}\n{found:?}");
    }

    let found_at_the_end = [
        // At the top of a file, `global` says nothing new.
        format!("global run\n{helper}run(task)\n"),
        format!("run: Callable\n{helper}run(task)\n"),
        format!("{helper}run(task)\n"),
        format!("from jobs import other\n{helper}def f():\n    run = 1\nrun(task)\n"),
        format!("{helper}class A:\n    run = 1\n    def f(self):\n        run(task)\n"),
        format!(
            "{helper}def f(run=1):\n    global other\n    return run\ndef g(x=1):\n    return lambda: [run(y) for y in x]\n"
        ),
        format!(
            "{helper}def f():\n    def run(fn):\n        return fn()\n    def g():\n        global run\n        run(task)\n"
        ),
        format!("{helper}def f(run=run(task)): ...\n"),
        format!("{helper}x = [run for run in run(task)]\n"),
        format!("def outer():\n{inner}    def g():\n        return run(task)\n"),
        format!(
            "class A:\n{method}class B(A):\n    def f(self):\n        def g():\n            self.run(task)\n"
        ),
        format!(
            "class A:\n{method}class B(A):\n    @classmethod\n    def f(cls):\n        cls.run(cls, task)\n"
        ),
        format!(
            "from abc import ABC\nclass A:\n{method}class B(ABC, A):\n    def f(self):\n        self.run(task)\n"
        ),
        format!(
            "from jobs import Base\nclass A[T]:\n{method}class B(A[int], Base):\n    def f(self):\n        self.run(task)\n"
        ),
        format!(
            "class A:\n{method}class B:\n    def run(self, fn):\n        return fn()\nA().f()\nA.run(None, task)\n"
        ),
    ];
    for source in found_at_the_end {
        let line = source.lines().count();
        assert_eq!(
            messages("exceptions/no-error-hiding-helper", "", &source),
            [format!(
                "{line} `run` hides errors in here that nobody expected, even a typing mistake"
            )],
            "{source}"
        );
    }
}

#[test]
fn each_test_of_an_error_text_is_a_finding() {
    let source = "try:
    f()
except OSError as error:
    text = str(error)
    text = text.lower()
    if 'busy' in text or text.startswith('x'):
        g()
";
    let message = "6 this decides by the words of an error, or of what a program wrote to stderr";
    assert_eq!(
        messages("guesses/no-cause-from-error-text", "", source),
        [message, message]
    );
}

#[test]
fn a_number_for_none_is_reported_once() {
    let source = "x = g()\nif x is None:\n    y = 0 if x is None else 1\n";
    assert_eq!(
        messages("guesses/no-number-for-unknown", "", source),
        ["3 a missing value becomes a number that looks real"]
    );
}

#[test]
fn a_number_for_what_is_tested_by_truth_is_reported_once() {
    let source = "def f(size, area, name):
    a = size if size else 0
    if not size:
        size = 0 if not area else area
    if not area:
        area = 1
        name = 2
    b = size or (area if area else 3)
    if size and area.real:
        c, d = 1, 2
        e = area.real
    else:
        c = 4
        e = 5
    if not name:
        return -1
    return name
";
    let message = "a missing value becomes a number that looks real";
    assert_eq!(
        messages("guesses/no-number-for-unknown", "", source),
        [2, 4, 6, 8, 14, 16].map(|line| format!("{line} {message}"))
    );
}

#[test]
fn a_test_that_accepts_anything_is_told_which_name_it_is_about() {
    let source = "def test_f():
    code, out = f()
    assert code in (0, 1)
    assert 'busy' in out or 'locked' in out
    if out:
        assert out[0] == 'x'
    try:
        assert len(out) >= 0
    except Exception:
        pass
";
    assert_eq!(
        messages("tests/no-either-or-assert", "", source),
        [
            "3 this passes for more than one answer in `code`",
            "4 this passes for more than one answer in `out`",
        ]
    );
    assert_eq!(
        messages("tests/no-guarded-assert", "", source),
        [] as [&str; 0],
        "an assertion before the `if` is about the same name"
    );
    assert_eq!(
        messages("tests/no-unfailing-assert", "", source),
        [
            "8 this holds whatever the code does",
            "9 this also catches the assertion above it, so the test passes when that fails",
        ]
    );
}

/// Each of these took over a minute when the rules looked at the rest of the test again for every level or statement.
#[test]
fn a_huge_generated_test_is_read_quickly() {
    let nested = format!("    y = {}A{}\n", "(".repeat(60), " == 1)".repeat(60));
    let fails = "    if y:\n        pytest.fail('no')\n".repeat(3000);
    let ifs = "    if x:\n        assert x.a == 1\n".repeat(3000);
    let opposite =
        "    if x.b:\n        assert x.a == 1\n    if not x.b:\n        assert x.a == 2\n";
    // Setting it each time leaves every `if` without its opposite.
    let set_again =
        format!("{opposite}    x.b = 1\n").replace("    if not", "    x.b = 1\n    if not");
    let returns = "    if not x:\n        return\n".repeat(10_000);
    let asserts = "    assert x.a == 1\n".repeat(10_000);
    let attempts =
        "    try:\n        z = 1\n        assert f() == 1\n    except Exception:\n        pass\n";
    let attempts = attempts.repeat(10_000);
    for (what, body, expected) in [
        ("a nested comparison", nested, 0),
        ("many `if`s", fails + &ifs, 1),
        ("many opposite `if`s", opposite.repeat(10_000), 0),
        (
            "many `if`s without an opposite",
            set_again.repeat(10_000),
            1,
        ),
        ("many `return`s", returns + &asserts, 1),
        ("many `try`s", attempts + &asserts, 1),
        ("many statements", "    x.a = 1\n".repeat(50_000), 0),
    ] {
        let folder = project(&[
            ("guardlint.toml", "select = [\"tests\"]\n"),
            ("test_a.py", &format!("def test_f():\n    x = f()\n{body}")),
        ]);
        assert_eq!(check_quickly(&folder), Some(expected), "{what}");
    }
}

#[test]
fn only_code_outside_of_tests_must_not_ask_for_pytest() {
    let source = "import os\nx = os.environ.get('PYTEST_CURRENT_TEST')\n";
    let folder = project(&[
        ("guardlint.toml", "select = [\"tests/no-test-detection\"]\n"),
        ("app/latest.py", source),
        ("app/conftest.py", source),
        ("app/test_a.py", source),
        ("app/a_test.py", source),
        ("tests/helpers.py", source),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    let found: Vec<&str> = outcome
        .out
        .lines()
        .filter(|line| line.contains(".py:"))
        .collect();
    assert_eq!(
        found,
        [
            "app/latest.py:2:5: tests/no-test-detection: this makes the code do something else in a test"
        ]
    );
}

#[test]
fn each_way_to_return_an_error_is_one_finding() {
    let source = "def f():
    try:
        return a()
    except KeyError as error:
        return {'ok': False, 'error': str(error), 'text': f'{error}'}
    except OSError as error:
        try:
            return b()
        except ValueError:
            return f'{error}'
";
    assert_eq!(
        messages("exceptions/no-error-as-result", "", source),
        [
            "5 `error` is returned as if it were a result",
            "10 `error` is returned as if it were a result",
        ]
    );
}

#[test]
fn a_long_chain_of_gets_is_one_finding() {
    let source =
        "x = d.get('a', {}).get('b', {}).get('c', {}).get('e')\ny = (d.get('a') or {}).get('b')\n";
    let message = "a missing dictionary, a missing key and a misspelt one all look the same here";
    assert_eq!(
        messages("guesses/no-get-chain", "", source),
        [format!("1 {message}"), format!("2 {message}")]
    );
}

#[test]
fn only_the_unused_ones_of_several_arguments_are_thrown_away() {
    let source = "def f(a, b, c):\n    del a, b\n    _ = c\n    return g(b)\n";
    assert_eq!(
        messages("structure/no-discarded-argument", "", source),
        [
            "2 `a` is thrown away, so passing it has no effect",
            "3 `c` is thrown away, so passing it has no effect",
        ]
    );
}
