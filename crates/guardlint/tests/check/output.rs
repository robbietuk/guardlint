//! What the command prints.

use std::process::Command;

use super::{BAN, bans, project, run};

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
            "certain": true,
            "help": "Use the attribute."
        }])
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
fn exceptions_have_the_formats_of_findings() {
    let settings = "exclude = ['gen']\nselect = ['attributes', 'comments']\n";
    let source = "getattr(a, 'b')  # guardlint: ignore[attributes/no-dynamic-access, comments/no-compat] 100% sure\u{1b}\n";
    let folder = project(&[
        ("back/guardlint.toml", settings),
        ("back/a,b.py", source),
        ("back/c.py", "def (\n"),
        ("back/gen/d.py", ""),
    ]);
    std::fs::create_dir(folder.path().join(".git")).unwrap();
    let list = |format: &str| {
        let config = ["exceptions", "--config", "back/guardlint.toml"];
        let outcome = run(
            folder.path(),
            &[&config[..], &["--format", format]].concat(),
        );
        assert_eq!(outcome.code, 0, "{}", outcome.err);
        assert!(outcome.err.contains("c.py could not"), "{}", outcome.err);
        outcome
    };
    let github = list("github");
    assert!(
        github.out.starts_with(
            "::notice file=back/a%2Cb.py,line=1,title=Exception for attributes/no-dynamic-access%2C \
             comments/no-compat::100%25 sure\\u{1b}\n1 exception in 2 files, and 1 file could not be checked\n"
        ),
        "{}",
        github.out
    );
    assert!(github.err.starts_with("::warning "), "{}", github.err);
    let found: serde_json::Value = serde_json::from_str(&list("json").out).unwrap();
    assert_eq!(
        found,
        serde_json::json!([{
            "path": "a,b.py",
            "line": 1,
            "rules": ["attributes/no-dynamic-access", "comments/no-compat"],
            "reason": "100% sure\u{1b}",
        }])
    );
}

#[test]
fn a_warning_is_an_annotation_on_github() {
    let config = "[[ban]]\nid = 'web'\nnames = ['nosuchpkg.get']\nmessage = 'No.'\n";
    let folder = project(&[("guardlint.toml", config), ("a.py", "x = 1\n")]);
    let outcome = run(folder.path(), &["check", "--format", "github"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    assert!(
        outcome
            .err
            .starts_with("::warning title=guardlint::the package `nosuchpkg` is not installed"),
        "{}",
        outcome.err
    );
}

#[test]
fn a_path_can_not_control_the_terminal_in_an_error() {
    let folder = project(&[("a.py", "x = 1\n")]);
    for format in ["text", "github"] {
        let outcome = run(
            folder.path(),
            &["check", "--format", format, "no\u{1b}[2K.py"],
        );
        assert_eq!(outcome.code, 2, "{}", outcome.err);
        assert!(outcome.err.contains(r"no\u{1b}[2K.py"), "{:?}", outcome.err);
        assert!(!outcome.err.contains('\u{1b}'), "{:?}", outcome.err);
    }
}

#[test]
fn a_long_list_of_possible_findings_is_cut_as_text_but_not_as_json() {
    let source = format!(
        "import sqlite3\ndef f(db):\n{}sqlite3.connect('a').commit()\n",
        "    db.commit()\n".repeat(30)
    );
    let folder = project(&[
        ("guardlint.toml", &bans(&["sqlite3.Connection.commit"])),
        ("a.py", &source),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1);
    assert_eq!(outcome.out.matches("this may be").count(), 20);
    assert!(
        outcome
            .out
            .contains("a.py:33:1: local/ban0: `sqlite3.Connection.commit` is banned")
    );
    assert!(
        outcome.out.contains("local/ban0: 10 more"),
        "{}",
        outcome.out
    );
    assert!(outcome.out.ends_with("31 problems in 1 file\n"));

    let outcome = run(folder.path(), &["check", "--format", "json"]);
    let found: serde_json::Value = serde_json::from_str(&outcome.out).unwrap();
    let certain = |wanted: bool| {
        let all = found.as_array().unwrap().iter();
        all.filter(|finding| finding["certain"] == wanted).count()
    };
    assert_eq!((certain(true), certain(false)), (1, 30));
}

#[test]
fn an_agent_is_told_to_fix_the_cause_and_not_to_work_around_the_rule() {
    let folder = project(&[
        ("guardlint.toml", ""),
        ("a.py", "getattr(1, 'a')\n"),
        ("broken.py", "def (:\n"),
    ]);
    let out = run(folder.path(), &["check", "a.py"]).out;
    for expected in [
        "Stay within the type system: ",
        "fix the cause. Code that does the same in a way that guardlint misses is not a fix.\n\
         If the rule does not apply there, say why on that line:\n",
    ] {
        assert!(out.contains(expected), "{out}");
    }
    // This one is not about a rule.
    let out = run(folder.path(), &["check", "broken.py"]).out;
    assert!(out.contains("Correct the syntax."), "{out}");
    assert!(!out.contains("fix the cause"), "{out}");
}

#[test]
fn every_problem_with_an_exception_says_how_to_fix_it() {
    let source = "x = 1  # guardlint: ignore[typing/nope] old\ny = 1  # guardlint: ignore\n";
    let folder = project(&[("guardlint.toml", ""), ("a.py", source)]);
    let out = run(folder.path(), &["check"]).out;
    assert!(out.contains("Correct the name"), "{out}");
    assert!(out.contains("at least four letters"), "{out}");
    assert!(
        out.contains("run guardlint again to see what the rule finds"),
        "{out}"
    );
}

#[test]
fn nobody_is_asked_for_a_reason_that_would_not_be_accepted() {
    let config = "[rules.\"attributes/no-dynamic-access\"]\ninline-exceptions = false\n";
    let source = "getattr(1, 'a')  # guardlint: ignore[attributes/no-dynamic-access]\n";
    let folder = project(&[("guardlint.toml", config), ("a.py", source)]);
    let out = run(folder.path(), &["check"]).out;
    assert!(out.contains("takes no exceptions in comments"), "{out}");
    assert!(!out.contains("gives no reason"), "{out}");

    // The other rule does take exceptions.
    let both = source.replace("[attributes", "[typing/no-unexplained-ignore, attributes");
    std::fs::write(folder.path().join("a.py"), both).unwrap();
    let out = run(folder.path(), &["check"]).out;
    assert!(out.contains("gives no reason"), "{out}");
}

#[test]
fn a_rule_without_advice_still_warns_against_workarounds() {
    let rule = "from guardlint import file_rule\n@file_rule(help='')\ndef first(file):\n    \
                'Finds line 1.'\n    yield 1, 'no'\n";
    let folder = project(&[
        (
            "guardlint.toml",
            "[python-plugins]\npaths = ['rules/r.py']\n",
        ),
        ("rules/r.py", rule),
        ("a.py", "x = 1\n"),
    ]);
    let out = run(folder.path(), &["check", "a.py"]).out;
    assert!(out.contains("fix the cause"), "{out}");
    assert!(!out.contains("How to fix"), "{out}");
}
