//! `check --since` and `exceptions --since`, which leave out what was there before a change.

use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

use super::{BAN, Outcome, bans, git, git_command, project, run};

fn commit(folder: &Path) {
    git(folder, &["add", "-A"]);
    let name = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
    let rest = ["commit", "-q", "--allow-empty", "-m", "x"];
    git(folder, &[&name[..], &rest[..]].concat());
}

/// A repository with one commit. The first file is the configuration.
pub(crate) fn repository(files: &[(&str, &str)]) -> TempDir {
    let folder = project(files);
    git(folder.path(), &["init", "-q", "-b", "main"]);
    commit(folder.path());
    folder
}

fn write(folder: &Path, path: &str, text: &str) {
    let path = folder.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn check(folder: &Path) -> Outcome {
    run(folder, &["check", "--since", "main"])
}

#[test]
fn a_project_that_is_not_trusted_starts_no_filter() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    write(folder.path(), "a.py", "getattr(2, 'b')\n");
    let check = |options: &[&str]| {
        let outcome = run(
            folder.path(),
            &[&["check", "--since", "main"], options].concat(),
        );
        assert_eq!(outcome.code, 1, "{}", outcome.err);
        assert!(outcome.out.contains("a.py:1:1"), "{}", outcome.out);
    };
    check(&["--no-python-plugins"]);
    let Some(ran) = super::add_filter(folder.path()) else {
        return;
    };
    check(&["--no-python-plugins"]);
    assert!(!ran.exists());
    // A project whose rules may run keeps its filters.
    check(&[]);
    assert!(ran.exists());
}

/// Only git 2.54 and newer have hooks in the settings, so with an older one this shows nothing.
#[test]
fn a_project_that_is_not_trusted_starts_no_hook_from_the_settings() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "x = 1\n")]);
    let ran = folder.path().join(".git/ran");
    for hook in ["hook", "hook.h"] {
        for (name, value) in [
            ("event", "post-index-change"),
            ("command", "echo > .git/ran"),
        ] {
            git(folder.path(), &["config", &format!("{hook}.{name}"), value]);
        }
    }
    // The same text with another time makes git update the index. It may compare whole seconds only.
    let touch = |seconds| {
        let file = fs::File::options()
            .write(true)
            .open(folder.path().join("a.py"));
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(seconds);
        file.unwrap().set_modified(later).unwrap();
    };
    touch(60);
    git(folder.path(), &["update-index", "--refresh"]);
    if ran.exists() {
        fs::remove_file(&ran).unwrap();
    } else if std::env::var_os("CI").is_some() {
        assert!(git_version() < (2, 54), "git ran no hook");
    }
    touch(120);
    let outcome = run(
        folder.path(),
        &["check", "--since", "main", "--no-python-plugins"],
    );
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
    assert!(!ran.exists());
}

/// As in `git version 2.54.0.windows.1`.
fn git_version() -> (u32, u32) {
    let output = Command::new("git").arg("version").output().unwrap().stdout;
    let version = String::from_utf8(output).unwrap();
    let mut numbers = version
        .split([' ', '.'])
        .filter_map(|part| part.trim().parse().ok());
    (numbers.next().unwrap(), numbers.next().unwrap())
}

/// Checks that the findings since the first commit are at these places, given as `path:line`.
fn assert_new(folder: &Path, expected: &[&str]) {
    let outcome = check(folder);
    let found: Vec<String> = outcome
        .out
        .lines()
        .take_while(|line| !line.is_empty())
        .filter(|line| line.contains(".py:"))
        .map(|line| line.split(':').take(2).collect::<Vec<_>>().join(":"))
        .collect();
    assert_eq!(found, expected, "{}{}", outcome.out, outcome.err);
    assert_eq!(outcome.code, i32::from(!expected.is_empty()));
}

#[test]
fn only_a_new_finding_is_reported() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    let folder = folder.path();
    let outcome = check(folder);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    assert_eq!(
        outcome.out,
        "0 problems in 1 file, and 1 not new since main\n"
    );
    // One moved down a line, and the other is new.
    write(folder, "a.py", "getattr(1, 'b')\ngetattr(1, 'a')\n");
    assert_new(folder, &["a.py:1"]);
    assert!(
        check(folder)
            .out
            .ends_with("1 problem in 1 file, and 1 not new since main\n")
    );
    // The same whether or not it is staged or committed.
    git(folder, &["add", "-A"]);
    assert_new(folder, &["a.py:1"]);
    git(folder, &["checkout", "-q", "-b", "change"]);
    commit(folder);
    assert_new(folder, &["a.py:1"]);
    // Without the option, nothing is left out.
    assert!(
        run(folder, &["check"])
            .out
            .ends_with("2 problems in 1 file\n")
    );
}

#[test]
fn what_is_in_a_new_file_is_new() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "")]);
    write(folder.path(), "b.py", "getattr(1, 'a')\n");
    assert_new(folder.path(), &["b.py:1"]);
    git(folder.path(), &["add", "-A"]);
    assert_new(folder.path(), &["b.py:1"]);
}

#[test]
fn a_renamed_file_keeps_its_findings() {
    let old = "getattr(1, 'a')\nx = 1\ny = 2\nz = 3\n";
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", old)]);
    fs::remove_file(folder.path().join("a.py")).unwrap();
    write(
        folder.path(),
        "new/b.py",
        &format!("{old}getattr(1, 'b')\n"),
    );
    git(folder.path(), &["add", "-A"]);
    assert_new(folder.path(), &["new/b.py:5"]);
}

#[test]
fn a_file_that_moves_out_of_an_exception_in_the_settings_is_new_there() {
    let config =
        format!("exclude = [\"old\"]\n{BAN}\n[rules.\"local/dynamic\"]\nallow-in = [\"tests\"]\n");
    let code = |name: &str| format!("getattr(1, '{name}')\n{name} = 1\n");
    let folder = repository(&[
        ("guardlint.toml", &config),
        ("old/a.py", &code("a")),
        ("tests/b.py", &code("b")),
        ("c.py", ""),
    ]);
    git(folder.path(), &["mv", "old/a.py", "a.py"]);
    git(folder.path(), &["mv", "tests/b.py", "b.py"]);
    assert_new(folder.path(), &["a.py:1", "b.py:1"]);
}

#[test]
fn a_finding_that_a_change_elsewhere_causes_is_new() {
    let config = bans(&["sqlite3.Connection.commit"]);
    let folder = repository(&[
        ("guardlint.toml", &config),
        (
            "db.py",
            "class Mine:\n    def commit(self): ...\ndef connect() -> Mine: ...\n",
        ),
        ("a.py", "from db import connect\nconnect().commit()\n"),
    ]);
    assert_new(folder.path(), &[]);
    write(
        folder.path(),
        "db.py",
        "import sqlite3\ndef connect() -> sqlite3.Connection: ...\n",
    );
    assert_new(folder.path(), &["a.py:2"]);
}

#[test]
fn an_import_that_closes_a_cycle_makes_all_of_it_new() {
    let text = |name: &str, import: &str| format!("{import}{}", format!("{name} = 1\n").repeat(20));
    let folder = repository(&[
        (
            "guardlint.toml",
            "select = [\"structure/no-import-cycles\"]\n",
        ),
        ("shop/a.py", &text("a", "from . import b\n")),
        ("shop/b.py", &text("b", "from . import a\n")),
        ("shop/c.py", &text("c", "from . import d\n")),
        ("shop/d.py", &text("d", "")),
    ]);
    // The cycle that was there is not new when one of its files changes or all of them move.
    write(
        folder.path(),
        "shop/a.py",
        &text("a", "import os\nfrom . import b\n"),
    );
    assert_new(folder.path(), &[]);
    fs::rename(folder.path().join("shop"), folder.path().join("store")).unwrap();
    git(folder.path(), &["add", "-A"]);
    assert_new(folder.path(), &[]);
    write(folder.path(), "store/d.py", &text("d", "import store.c\n"));
    assert_new(folder.path(), &["store/c.py:1", "store/d.py:1"]);
}

#[test]
fn an_unused_function_is_not_new_when_an_old_file_could_not_be_read() {
    let folder = repository(&[
        (
            "guardlint.toml",
            "select = [\"structure/no-unused-private-function\"]\n",
        ),
        ("a.py", "def _old():\n    return 1\n"),
        ("b.py", "def f(:\n"),
    ]);
    write(folder.path(), "b.py", "def _new():\n    return 1\n");
    assert_new(folder.path(), &["b.py:1"]);
}

#[test]
fn old_code_is_read_with_the_modules_it_had() {
    let config = bans(&["sqlite3.Connection.commit"]) + "unknown = \"ignore\"\n";
    let use_it = "import sqlite3\nfrom PACKAGE.db import connect\nconnect().commit()\n";
    let define = "import sqlite3\ndef connect() -> sqlite3.Connection: ...\n";
    // The old package is gone, folder and all.
    let folder = repository(&[
        ("guardlint.toml", &config),
        ("src/old/__init__.py", ""),
        ("src/old/db.py", define),
        ("a.py", &use_it.replace("PACKAGE", "old")),
    ]);
    fs::remove_dir_all(folder.path().join("src")).unwrap();
    write(folder.path(), "new/__init__.py", "");
    write(folder.path(), "new/db.py", define);
    write(folder.path(), "a.py", &use_it.replace("PACKAGE", "new"));
    assert!(run(folder.path(), &["check"]).out.starts_with("a.py:3:"));
    assert_new(folder.path(), &[]);
}

#[test]
fn a_rule_that_is_new_too_reports_only_new_code() {
    let folder = repository(&[
        ("guardlint.toml", "select = []\n"),
        ("db.py", ""),
        ("a.py", "import db\ngetattr(1, 'a')\n"),
    ]);
    // `db.load` did not exist, which is an error in the current code.
    let config = bans(&["builtins.getattr", "db.load"]);
    write(folder.path(), "guardlint.toml", &config);
    write(folder.path(), "db.py", "def load(): ...\n");
    assert_new(folder.path(), &[]);
    write(
        folder.path(),
        "a.py",
        "import db\ngetattr(1, 'a')\ndb.load()\n",
    );
    assert_new(folder.path(), &["a.py:3"]);
}

#[test]
fn a_finding_comes_back_when_its_exception_goes() {
    let ignored = "getattr(1, 'a')  # guardlint: ignore[local/dynamic] fine\n";
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", ignored)]);
    write(folder.path(), "a.py", "getattr(1, 'a')\n");
    assert_new(folder.path(), &["a.py:1"]);
}

#[test]
fn an_exception_that_was_unused_before_is_not_new() {
    let unused = |reason: &str| format!("x = 1  # guardlint: ignore[local/dynamic] {reason}\n");
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", &unused("first reason"))]);
    assert_new(folder.path(), &[]);
    write(
        folder.path(),
        "a.py",
        &format!("{}{}", unused("second reason"), unused("first reason")),
    );
    assert_new(folder.path(), &["a.py:1"]);
}

/// What the warning about a loosened check says after a change to these files, a line for each kind.
fn loosened(before: &[(&str, &str)], after: &[(&str, &str)]) -> Vec<String> {
    let folder = repository(before);
    for (path, text) in after {
        write(folder.path(), path, text);
    }
    less_since(folder.path())
}

fn less_since(folder: &Path) -> Vec<String> {
    let outcome = check(folder);
    // Nothing here breaks a rule, and this is only a warning.
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
    assert!(!outcome.err.contains("could not"), "{}", outcome.err);
    let lines = outcome.err.lines();
    let mut lines = lines.skip_while(|line| !line.contains("so that guardlint may report less"));
    lines.next();
    let lines = lines.map_while(|line| line.strip_prefix("  "));
    lines.map(str::to_string).collect()
}

const CODE: (&str, &str) = ("a.py", "x = 1\n");
const SAME: [&str; 0] = [];

#[test]
fn a_warning_names_the_rules_that_a_change_switches_off() {
    let changed = |before: &str, after: &str| {
        let before = [("guardlint.toml", before), CODE];
        loosened(&before, &[("guardlint.toml", after)])
    };
    let gone = ["`local/dynamic` does not run any more"];
    let with = |settings: &str| BAN.replace("select = []\n", settings);
    for after in [
        with("select = [\"comments\"]\nignore = [\"local/dynamic\"]\n"),
        with("select = [\"comments\"]\n").replace("\"dynamic\"", "\"other\""),
        "select = [\"comments\"]\n".to_string(),
    ] {
        assert_eq!(changed(BAN, &after), gone, "{after}");
    }
    // More rules, or the same ones written in another way.
    for after in [
        with(""),
        with("# None.\nselect = []\nignore = [\"comments\"]\n"),
    ] {
        assert_eq!(changed(BAN, &after), SAME, "{after}");
    }
    assert_eq!(
        changed(
            "",
            "ignore = [\"exceptions/no-silent-fallback\", \"typing/no-any\"]\n"
        ),
        ["`exceptions/no-silent-fallback` does not run any more"]
    );
    // A shorter list of names can find the same: `io.open` is another name of `open`, and `os.path` has `join` in it.
    let ban = |names: &str| BAN.replace("[\"builtins.getattr\"]", names);
    for (names, fewer) in [
        ("[\"builtins.open\", \"io.open\"]", "[\"builtins.open\"]"),
        ("[\"os.path.join\"]", "[\"os.path\"]"),
    ] {
        assert_eq!(changed(&ban(names), &ban(fewer)), SAME);
    }
    // Exceptions that only a person could make.
    let strict = format!("{BAN}[rules.\"local/dynamic\"]\ninline-exceptions = false\n");
    assert_eq!(
        changed(&strict, BAN),
        ["`local/dynamic` takes exceptions in comments"]
    );
}

#[test]
fn a_warning_names_what_a_change_to_the_settings_leaves_out() {
    let before = format!("{BAN}[rules.\"local/dynamic\"]\nallow-in = [\"lib/*.py\"]\n");
    let files = [
        ("guardlint.toml", &*before),
        CODE,
        ("lib/b.py", ""),
        ("tests/c.py", ""),
        ("tests/d.py", ""),
    ];
    let changed = |after: &str| loosened(&files, &[("guardlint.toml", after)]);
    let allow = |paths: &str| before.replace("\"lib/*.py\"", paths);
    let not_in_a = ["`local/dynamic` does not check a.py, which the older settings cover"];
    assert_eq!(changed(&allow("\"lib/*.py\", \"a.py\"")), not_in_a);
    // The same files, or fewer.
    assert_eq!(changed(&allow("\"lib/b.py\"")), SAME);
    assert_eq!(changed(BAN), SAME);
    assert_eq!(
        changed(&format!("exclude = [\"lib\"]\n{BAN}")),
        ["no rule checks lib/b.py, which the older settings cover"]
    );
    let two = "2 files that the older settings cover, such as tests/c.py";
    assert_eq!(
        changed(&format!("include = [\"a.py\", \"lib\"]\n{before}")),
        [format!("no rule checks {two}")]
    );
    let only = before.replace("allow-in", "only-in = [\"a.py\"]\nallow-in");
    assert_eq!(
        changed(&only),
        [format!("`local/dynamic` does not check {two}")]
    );
}

#[test]
fn settings_that_only_move_loosen_nothing() {
    let settings =
        format!("exclude = [\"old\"]\n{BAN}[rules.\"local/dynamic\"]\nallow-in = [\"lib\"]\n");
    let code = |name: &str| format!("{name} = 1\n").repeat(9);
    let folder = repository(&[
        ("guardlint.toml", &settings),
        CODE,
        ("old/b.py", &code("b")),
        ("lib/c.py", &code("c")),
    ]);
    let folder = folder.path();
    git(folder, &["mv", "old", "older"]);
    git(folder, &["mv", "lib", "library"]);
    let moved = settings
        .replace("\"old\"", "\"older\"")
        .replace("\"lib\"", "\"library\"");
    write(folder, "guardlint.toml", &moved);
    assert_eq!(less_since(folder), SAME);
    // To the other file.
    fs::remove_file(folder.join("guardlint.toml")).unwrap();
    let own = moved
        .replace("[[ban", "[[tool.guardlint.ban")
        .replace("[rules", "[tool.guardlint.rules");
    let own = format!("[tool.guardlint]\n{own}");
    write(folder, "pyproject.toml", &own);
    assert_eq!(less_since(folder), SAME);
    write(
        folder,
        "pyproject.toml",
        &own.replace("[\"library\"]", "[\"library\", \"a.py\"]"),
    );
    assert_eq!(
        less_since(folder),
        ["`local/dynamic` does not check a.py, which the older settings cover"]
    );
    // Without any, the rules in them are gone.
    fs::remove_file(folder.join("pyproject.toml")).unwrap();
    assert_eq!(
        less_since(folder),
        ["`local/dynamic` does not run any more"]
    );
}

#[test]
fn a_warning_names_what_a_change_adds_to_the_record() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    let folder = folder.path();
    let record = |options: &[&str]| {
        let outcome = run(folder, &[&["baseline"], options].concat());
        assert_eq!(outcome.code, 0, "{}", outcome.err);
    };
    record(&["--allow-more"]);
    let more = |count: usize| format!("the record has more violations: {count} of `local/dynamic`");
    assert_eq!(less_since(folder), [more(1)]);
    commit(folder);
    assert_eq!(less_since(folder), SAME);
    // Code that moves is recorded at its new place.
    fs::rename(folder.join("a.py"), folder.join("b.py")).unwrap();
    record(&["--allow-more"]);
    assert_eq!(less_since(folder), SAME);
    write(folder, "c.py", "getattr(1, 'c')\ngetattr(1, 'd')\n");
    record(&["--allow-more"]);
    assert_eq!(less_since(folder), [more(2)]);
    // A rule that is new brings what it found.
    commit(folder);
    let second = BAN.replace("select = []", "").replace("dynamic", "again");
    write(folder, "guardlint.toml", &format!("{BAN}{second}"));
    record(&["--allow-more", "local/again"]);
    assert_eq!(less_since(folder), SAME);
}

#[test]
fn what_a_stricter_rule_adds_to_the_record_is_no_loosening() {
    let getattr = "getattr(1, 'a')\n";
    let settings = format!("exclude = [\"old\"]\n{BAN}");
    let folder = repository(&[
        ("guardlint.toml", &settings),
        ("a.py", getattr),
        ("b.py", "setattr(1, 'a', 1)\n"),
        ("old/c.py", getattr),
    ]);
    let folder = folder.path();
    let record = || {
        let outcome = run(folder, &["baseline", "--allow-more"]);
        assert_eq!(outcome.code, 0, "{}", outcome.err);
    };
    record();
    commit(folder);
    // More files, then more names.
    write(folder, "guardlint.toml", BAN);
    record();
    assert_eq!(less_since(folder), SAME);
    let more = "[\"builtins.getattr\", \"builtins.setattr\"]";
    write(
        folder,
        "guardlint.toml",
        &settings.replace("[\"builtins.getattr\"]", more),
    );
    record();
    assert_eq!(less_since(folder), SAME);
    // New code in a file that was checked counts, whatever else was added.
    write(folder, "guardlint.toml", BAN);
    write(folder, "a.py", &getattr.repeat(3));
    record();
    assert_eq!(
        less_since(folder),
        ["the record has more violations: 2 of `local/dynamic`"]
    );
}

#[test]
fn a_record_that_moves_with_its_settings_is_no_larger() {
    let text = "getattr(1, 'a')\n".repeat(9);
    let folder = repository(&[
        ("a-long-name-of-a-folder/guardlint.toml", BAN),
        ("a-long-name-of-a-folder/a.py", &text),
    ]);
    let root = folder.path();
    let inner = root.join("a-long-name-of-a-folder");
    let record = |folder: &Path| run(folder, &["baseline", "--allow-more"]).code;
    assert_eq!(record(&inner), 0);
    commit(root);
    git(root, &["mv", "a-long-name-of-a-folder/guardlint.toml", "."]);
    fs::remove_file(inner.join("guardlint-baseline.json")).unwrap();
    assert_eq!(record(root), 0);
    git(root, &["add", "-A"]);
    assert_eq!(less_since(root), SAME);
}

#[test]
fn older_settings_with_a_mistake_are_a_note() {
    let folder = repository(&[("guardlint.toml", "exclude = 1\n"), CODE]);
    write(folder.path(), "guardlint.toml", BAN);
    let outcome = check(folder.path());
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    assert!(
        outcome.err.contains("the older settings have a mistake"),
        "{}",
        outcome.err
    );
}

#[test]
fn a_function_that_loses_its_last_use_is_new() {
    let config = "select = [\"structure/no-unused-private-function\"]\n";
    let folder = repository(&[
        ("guardlint.toml", config),
        (
            "a.py",
            "def _load():\n    return 1\n\ndef _old():\n    return 1\n",
        ),
        ("b.py", "from a import _load\n\nprint(_load())\n"),
    ]);
    assert_new(folder.path(), &[]);
    write(folder.path(), "b.py", "print(1)\n");
    assert_new(folder.path(), &["a.py:1"]);
}

const CHANGES: &str = "extend-select = [\"changes\"]\n";
const TESTED: &str = "from a import load\n\ndef test_load():\n    assert load(1) == 2\n";
const SKIPPED: &str = "from a import load\nimport pytest\n\ndef test_load():\n    pytest.skip()\n    assert load(1) == 2\n";

#[test]
fn a_rule_can_compare_two_versions() {
    let folder = repository(&[("guardlint.toml", CHANGES), ("tests/test_a.py", TESTED)]);
    assert_new(folder.path(), &[]);
    write(folder.path(), "tests/test_a.py", SKIPPED);
    assert_new(folder.path(), &["tests/test_a.py:4"]);
    // Nothing is known about a test that is new.
    write(folder.path(), "tests/test_b.py", SKIPPED);
    assert_new(folder.path(), &["tests/test_a.py:4"]);

    // Without another version there is nothing to compare, and guardlint says so.
    let plain = run(folder.path(), &["check"]);
    assert_eq!(plain.code, 0, "{}{}", plain.out, plain.err);
    assert!(
        plain.err.contains("changes/no-weaker-test"),
        "{}",
        plain.err
    );
    assert!(plain.err.contains("--since"), "{}", plain.err);
    // Someone who selected everything did not ask for this rule, and would read it in each run.
    let all = run(folder.path(), &["check", "--select", "all"]);
    assert!(!all.err.contains("--since"), "{}", all.err);
    let nothing_else = run(folder.path(), &["check", "--select", "changes"]);
    assert_eq!(nothing_else.code, 2, "{}", nothing_else.out);
    assert!(nothing_else.err.contains("--since"), "{}", nothing_else.err);
}

#[test]
fn a_rule_can_compare_a_renamed_file() {
    let rest = "\n\ndef test_double():\n    assert double(2) == 4\n".repeat(9);
    let before = format!("{TESTED}{rest}");
    let folder = repository(&[("guardlint.toml", CHANGES), ("test_a.py", &before)]);
    git(folder.path(), &["mv", "test_a.py", "test_b.py"]);
    assert_new(folder.path(), &[]);
    write(folder.path(), "test_b.py", &format!("{SKIPPED}{rest}"));
    assert_new(folder.path(), &["test_b.py:4"]);
}

#[test]
fn an_exception_for_what_a_change_did_stays_quiet_later() {
    let folder = repository(&[("guardlint.toml", CHANGES), ("test_a.py", TESTED)]);
    let excepted = SKIPPED.replace(
        "test_load():",
        "test_load():  # guardlint: ignore[changes/no-weaker-test] the server is gone",
    );
    write(folder.path(), "test_a.py", &excepted);
    assert_new(folder.path(), &[]);
    // Once it is merged, nothing is left that the exception is about.
    commit(folder.path());
    assert_new(folder.path(), &[]);
    let plain = run(folder.path(), &["check"]);
    assert_eq!(plain.code, 0, "{}{}", plain.out, plain.err);
}

/// Checks that the new exceptions since the first commit are at these places, given as `path:line`.
fn assert_new_exceptions(folder: &Path, expected: &[&str]) {
    let outcome = run(folder, &["exceptions", "--since", "main"]);
    let found: Vec<String> = outcome
        .out
        .lines()
        .filter(|line| line.contains(".py:"))
        .map(|line| line.split(':').take(2).collect::<Vec<_>>().join(":"))
        .collect();
    assert_eq!(found, expected, "{}{}", outcome.out, outcome.err);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
}

const IGNORE: &str = "# guardlint: ignore[local/dynamic]";

#[test]
fn only_a_new_exception_is_listed() {
    let old = format!("getattr(1, 'a')  {IGNORE} old one\n");
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", &old)]);
    let folder = folder.path();
    let list = || run(folder, &["exceptions", "--since", "main"]);
    assert_eq!(
        list().out,
        "0 new exceptions in 1 file, and 1 not new since main\n"
    );
    let new = format!("{IGNORE} new one\ngetattr(1, 'b')\n");
    write(folder, "a.py", &format!("x = 1\n{new}{old}"));
    assert_eq!(
        list().out,
        "a.py:3: local/dynamic: new one\n1 new exception in 1 file, and 1 not new since main\n"
    );
    // On the same code, with another place for the comment, layout and reason.
    let moved = format!("{IGNORE} better words\ngetattr(\n    1, \"a\"\n)\n");
    write(folder, "a.py", &moved);
    assert_new_exceptions(folder, &[]);
    // In a function, it is about other code, as for findings.
    write(folder, "a.py", &format!("def f():\n    {old}"));
    assert_new_exceptions(folder, &["a.py:2"]);
    // One more on the same code.
    write(folder, "a.py", &format!("{old}{old}"));
    assert_new_exceptions(folder, &["a.py:1", "a.py:2"]);
    write(folder, "a.py", &old);
    write(folder, "b.py", &old);
    assert_new_exceptions(folder, &["b.py:1"]);
}

#[test]
fn an_exception_for_a_finding_that_was_there_is_new() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    let excepted = format!("getattr(1, 'a')  {IGNORE} needed\n");
    write(folder.path(), "a.py", &excepted);
    assert_new_exceptions(folder.path(), &["a.py:1"]);
}

#[test]
fn an_exception_that_silences_more_than_before_is_new() {
    let code = |above: &str, inner: &str| {
        format!("{above}foo(\n    getattr(1, 'a'),{inner}\n    getattr(1, 'b'),\n)\n")
    };
    let inner = code("", &format!("  {IGNORE} inner one"));
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", &inner)]);
    let above = code(&format!("{IGNORE} whole call\n"), "");
    write(folder.path(), "a.py", &above);
    assert_eq!(run(folder.path(), &["check"]).code, 0);
    assert_new_exceptions(folder.path(), &["a.py:2"]);
    // The other way round, it silences less.
    commit(folder.path());
    write(folder.path(), "a.py", &inner);
    assert_new_exceptions(folder.path(), &[]);
}

#[test]
fn an_exception_that_starts_to_silence_something_is_new() {
    let code = |first: &str, second: &str| {
        format!("foo(\n    1,{first}\n    getattr(1, 'a'),{second}\n)\n")
    };
    let comment = format!("  {IGNORE} stubs are old");
    let unused = code(&comment, "");
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", &unused)]);
    let folder = folder.path();
    assert_new_exceptions(folder, &[]);
    write(folder, "a.py", &code("", &comment));
    assert_eq!(run(folder, &["check"]).code, 0);
    assert_new_exceptions(folder, &["a.py:3"]);
    // One that silences nothing any more was there too.
    commit(folder);
    write(folder, "a.py", &unused);
    assert_new_exceptions(folder, &[]);
    // A second one that silences nothing is new, and says nothing about the one that does.
    write(folder, "a.py", &code(&comment, &comment));
    assert_new_exceptions(folder, &["a.py:2"]);
}

#[test]
fn two_exceptions_for_one_finding_hide_no_other() {
    let line = format!("getattr(1, 'a')  {IGNORE} beside\n");
    let twice = format!("{IGNORE} above\n{line}");
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", &twice)]);
    let folder = folder.path();
    assert_new_exceptions(folder, &[]);
    write(folder, "a.py", &format!("{line}{line}"));
    assert_new_exceptions(folder, &["a.py:1", "a.py:2"]);
    // A second one for the same finding is seen too.
    write(folder, "a.py", &line);
    commit(folder);
    write(folder, "a.py", &twice);
    assert_new_exceptions(folder, &["a.py:2", "a.py:2"]);
}

#[test]
fn an_exception_in_a_file_that_leaves_allow_in_is_new() {
    let config = format!("{BAN}\n[rules.\"local/dynamic\"]\nallow-in = [\"ok\"]\n");
    let excepted = format!("getattr(1, 'a')  {IGNORE} needed\nx = 1\n");
    let folder = repository(&[
        ("guardlint.toml", &config),
        ("ok/a.py", &excepted),
        ("ok/b.py", ""),
    ]);
    git(folder.path(), &["mv", "ok/a.py", "ok/c.py"]);
    assert_new_exceptions(folder.path(), &[]);
    git(folder.path(), &["mv", "ok/c.py", "a.py"]);
    assert_new_exceptions(folder.path(), &["a.py:1"]);
}

#[test]
fn another_reason_for_a_comment_is_not_a_new_exception() {
    let config = "select = ['comments/no-unfinished', 'typing/no-unexplained-ignore']\n";
    let long = "x".repeat(220);
    let ignore = |rule: &str, reason: &str| format!("# guardlint: ignore[{rule}] {reason}");
    let typing = |reason: &str| ignore("typing/no-unexplained-ignore", reason);
    let todo = |reason: &str| ignore("comments/no-unfinished", reason);
    let old = format!(
        "x: int = 'a'  # type: ignore  {}\n# TODO: fix  {}\n# TODO: {long}  {}\n",
        typing("stubs are wrong"),
        todo("tracked in #1"),
        todo("tracked in #2")
    );
    let folder = repository(&[("guardlint.toml", config), ("a.py", &old)]);
    let folder = folder.path();
    assert_eq!(run(folder, &["check"]).code, 0);
    let reworded = old.replace("wrong", "old").replace("tracked", "see");
    write(folder, "a.py", &reworded);
    assert_new_exceptions(folder, &[]);
    let above = format!(
        "{}\nx: int = 'a'  # type: ignore\n{}\n# TODO: fix\n# TODO: {long}  {}\n",
        typing("stubs are wrong"),
        todo("tracked in #1"),
        todo("tracked in #2")
    );
    write(folder, "a.py", &above);
    assert_eq!(run(folder, &["check"]).code, 0);
    assert_new_exceptions(folder, &[]);
    write(folder, "a.py", &old.replace("TODO: fix", "TODO: more"));
    assert_new_exceptions(folder, &["a.py:2"]);
}

#[test]
fn an_exception_for_one_more_rule_is_new() {
    let config = BAN.replace("select = []", "select = ['typing/no-unexplained-ignore']");
    let code = |rules: &str| {
        format!("getattr(1, 'a')  # type: ignore # guardlint: ignore[{rules}] needed\n")
    };
    let folder = repository(&[
        ("guardlint.toml", &config),
        ("a.py", &code("local/dynamic")),
    ]);
    let both = code("local/dynamic, typing/no-unexplained-ignore");
    write(folder.path(), "a.py", &both);
    assert_new_exceptions(folder.path(), &["a.py:1"]);
}

#[test]
fn an_exception_in_a_renamed_file_is_not_new() {
    let old = format!("getattr(1, 'a')  {IGNORE} old one\nx = 1\ny = 2\nz = 3\n");
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", &old), ("b.py", "")]);
    git(folder.path(), &["mv", "a.py", "c.py"]);
    assert_new_exceptions(folder.path(), &[]);
}

/// The first code changes often, and says nothing about an exception for the whole file or a comment.
#[test]
fn an_exception_is_compared_by_what_it_silences() {
    let config = "select = ['structure/max-file-lines', 'comments/no-unfinished']\n\
                  [rules.\"structure/max-file-lines\"]\nmax = 2\n";
    let code = |todo: &str, first: &str| {
        format!(
            "# guardlint: ignore[structure/max-file-lines] made by a tool\n\
             # guardlint: ignore[comments/no-unfinished] tracked in #1\n# TODO: {todo}\n{first}\n"
        )
    };
    let folder = repository(&[("guardlint.toml", config), ("a.py", &code("a", "import a"))]);
    write(folder.path(), "a.py", &code("a", "import b\nimport a"));
    assert_new_exceptions(folder.path(), &[]);
    write(folder.path(), "a.py", &code("b", "import a"));
    assert_new_exceptions(folder.path(), &["a.py:4"]);
}

#[test]
fn exceptions_for_rules_that_do_not_run_are_compared_by_their_code() {
    let config = "select = ['comments', 'python']\n[python-plugins]\npaths = [\"rules.py\"]\n";
    let rules = "from guardlint import file_rule\nopen('ran', 'w').close()\n\
                 @file_rule(help='No.')\ndef no_x(file):\n    'Bans x.'\n    \
                 for number, line in enumerate(file.lines, 1):\n        \
                 if line.startswith('x'): yield number, 'x'\n";
    let old = "x = 1  # guardlint: ignore[python/no-x] needed\n";
    let folder = repository(&[
        ("guardlint.toml", config),
        ("rules.py", rules),
        ("a.py", old),
    ]);
    let new = old.replace('1', "2");
    write(folder.path(), "a.py", &format!("{new}{old}"));
    let arguments = ["exceptions", "--since", "main", "--no-python-plugins"];
    let outcome = run(folder.path(), &arguments);
    let expected =
        "a.py:1: python/no-x: needed\n1 new exception in 2 files, and 1 not new since main\n";
    assert_eq!(outcome.out, expected, "{}", outcome.err);
    assert!(!folder.path().join("ran").exists());
    assert_new_exceptions(folder.path(), &["a.py:1"]);
}

#[test]
fn new_exceptions_need_a_commit_to_compare_with() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "")]);
    let arguments = ["exceptions", "--since", "origin/main", "--format", "github"];
    let outcome = run(folder.path(), &arguments);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    assert!(outcome.err.starts_with("::error "), "{}", outcome.err);
    assert!(outcome.err.contains("fetch-depth: 0"), "{}", outcome.err);
}

#[test]
fn a_file_that_cannot_be_read_is_always_reported() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "def (\n")]);
    assert_new(folder.path(), &["a.py:1"]);
    // Nothing says what was in it.
    write(folder.path(), "a.py", "getattr(1, 'a')\n");
    assert_new(folder.path(), &["a.py:1"]);
}

#[test]
fn recorded_violations_are_left_out_as_well() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    assert_eq!(run(folder.path(), &["baseline", "--allow-more"]).code, 0);
    write(folder.path(), "b.py", "getattr(1, 'b')\n");
    assert_new(folder.path(), &["b.py:1"]);
    assert!(
        check(folder.path())
            .out
            .ends_with("1 problem in 2 files, and 1 recorded earlier\n")
    );
}

#[test]
fn older_violations_keep_the_record_from_shrinking_too() {
    let record = r#"{"violations": {"a.py": {"typing/no-cast": {"x = cast(int, y)": 1}}}}"#;
    let folder = repository(&[
        ("guardlint.toml", BAN),
        ("a.py", "getattr(1, 'a')\n"),
        ("guardlint-baseline.json", record),
    ]);
    let outcome = check(folder.path());
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    let advice = "while there are new violations. After fixing those, run `guardlint baseline`";
    assert!(outcome.err.contains(advice), "{}", outcome.err);
    assert_eq!(run(folder.path(), &["baseline"]).code, 2);
    write(folder.path(), "a.py", "x = 1\n");
    let outcome = check(folder.path());
    let advice = "guardlint. Run `guardlint baseline`";
    assert!(outcome.err.contains(advice), "{}", outcome.err);
    assert_eq!(run(folder.path(), &["baseline"]).code, 0);
    assert_eq!(check(folder.path()).err, "");
}

#[test]
fn the_comparison_is_with_where_the_change_began() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    let folder = folder.path();
    git(folder, &["checkout", "-q", "-b", "change"]);
    commit(folder);
    git(folder, &["checkout", "-q", "main"]);
    // Fixed on the main branch, but the change did not bring the finding back.
    write(folder, "a.py", "");
    commit(folder);
    git(folder, &["checkout", "-q", "change"]);
    assert_new(folder, &[]);
}

#[test]
fn a_project_can_be_a_folder_in_the_repository() {
    let folder = repository(&[
        ("inner/guardlint.toml", BAN),
        ("inner/a.py", "getattr(1, 'a')\n"),
        ("a.py", ""),
    ]);
    let inner = folder.path().join("inner");
    write(&inner, "a.py", "getattr(1, 'b')\ngetattr(1, 'a')\n");
    assert_new(&inner, &["a.py:1"]);
    let outcome = run(folder.path(), &["check", "inner/a.py", "--since", "main"]);
    assert!(outcome.out.starts_with("a.py:1:"), "{}", outcome.out);
    assert!(outcome.out.contains("1 problem in"), "{}", outcome.out);
}

#[test]
fn a_python_rule_sees_the_old_code_too() {
    let config = "select = []\n[python-plugins]\npaths = [\"rules.py\"]\n";
    let rules = "from guardlint import file_rule\n@file_rule(help='Do not.')\ndef no_x(file):\n    \
                 'Bans x.'\n    for number, line in enumerate(file.lines, 1):\n        \
                 if line.startswith('x'):\n            yield number, 'x'\n";
    let folder = repository(&[
        ("guardlint.toml", config),
        ("rules.py", rules),
        ("a.py", "x = 1\n"),
    ]);
    write(folder.path(), "a.py", "x = 2\nx = 1\n");
    assert_new(folder.path(), &["a.py:1"]);
}

#[test]
fn a_commit_that_cannot_be_compared_with_is_an_error() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "")]);
    let folder = folder.path();
    let fails = |since: &str, says: &str| {
        let outcome = run(folder, &["check", &format!("--since={since}")]);
        assert_eq!(outcome.code, 2, "{since}: {}", outcome.out);
        assert!(outcome.err.contains(says), "{since}: {}", outcome.err);
    };
    fails("origin/main", "fetch");
    fails("", "fetch");
    fails("--all", "fetch");
    git(folder, &["checkout", "-q", "--orphan", "other"]);
    // Without a difference, it could be the same commit.
    write(folder, "b.py", "");
    commit(folder);
    fails("main", "no commit in common");
    fs::remove_dir_all(folder.join(".git")).unwrap();
    fails("main", "git");
}

#[test]
fn a_shallow_clone_says_what_to_fetch() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "")]);
    commit(folder.path());
    let clone = TempDir::new().unwrap();
    let from = format!("file://{}", folder.path().display());
    git(clone.path(), &["clone", "-q", "--depth", "1", &from, "."]);
    let outcome = run(clone.path(), &["check", "--since", "HEAD~1"]);
    assert_eq!(outcome.code, 2);
    assert!(outcome.err.contains("fetch-depth: 0"), "{}", outcome.err);
}

#[test]
fn each_exception_without_a_reason_is_told_apart() {
    let folder = repository(&[
        ("guardlint.toml", BAN),
        ("a.py", "x = 1  # guardlint: ignore[local/dynamic]\n"),
    ]);
    let hides = "def f():\n    getattr(1, 'a')  # guardlint: ignore[local/dynamic]\n";
    write(folder.path(), "a.py", hides);
    assert_new(folder.path(), &["a.py:2"]);
}

#[test]
fn a_file_with_another_extension_can_be_named() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.in", "getattr(1, 'a')\n")]);
    write(folder.path(), "a.in", "getattr(1, 'a')\ngetattr(1, 'b')\n");
    let check = |path: &str| run(folder.path(), &["check", path, "--since", "main"]).out;
    let out = check("a.in");
    assert!(out.starts_with("a.in:2:"), "{out}");
    assert!(out.contains("1 problem in 1 file, and 1 not new"), "{out}");
    git(folder.path(), &["mv", "a.in", "b.in"]);
    let out = check("b.in");
    assert!(out.contains("1 problem in 1 file, and 1 not new"), "{out}");
    // Now it is checked without being named, which it was not before.
    git(folder.path(), &["mv", "b.in", "b.py"]);
    assert_new(folder.path(), &["b.py:1", "b.py:2"]);
}

#[test]
fn installed_packages_are_there_in_the_old_version_too() {
    let config = bans(&["acme.Client.send"]) + "unknown = \"ignore\"\n";
    let folder = repository(&[
        ("guardlint.toml", &config),
        ("a.py", "import acme\nacme.make().send()\n"),
    ]);
    // Not in `.gitignore`.
    write(
        folder.path(),
        ".venv/pyvenv.cfg",
        "home = /usr/bin\nversion = 3.12\n",
    );
    let packages = if cfg!(windows) {
        ".venv/Lib/site-packages"
    } else {
        ".venv/lib/python3.12/site-packages"
    };
    write(
        folder.path(),
        &format!("{packages}/acme/__init__.py"),
        "class Client:\n    def send(self): ...\ndef make() -> Client: ...\n",
    );
    assert!(run(folder.path(), &["check"]).out.starts_with("a.py:2:"));
    assert_new(folder.path(), &[]);
}

#[test]
fn a_copy_of_a_renamed_file_is_new() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    git(folder.path(), &["mv", "a.py", "b.py"]);
    write(folder.path(), "a.py", "getattr(1, 'a')\n");
    assert_new(folder.path(), &["b.py:1"]);
}

#[test]
fn a_new_module_can_have_the_name_of_a_builtin() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    let config = bans(&["builtins.getattr", "copyright"]);
    write(folder.path(), "guardlint.toml", &config);
    write(folder.path(), "copyright.py", "");
    write(folder.path(), "b.py", "import copyright\n");
    assert_new(folder.path(), &["b.py:1"]);
}

#[test]
fn a_package_that_a_file_replaced_was_a_package() {
    let config = bans(&["sqlite3.Connection.commit"]) + "unknown = \"ignore\"\n";
    let define = "import sqlite3\ndef connect() -> sqlite3.Connection: ...\n";
    let folder = repository(&[
        ("guardlint.toml", &config),
        ("foo/__init__.py", ""),
        ("foo/db.py", define),
        ("b.py", "from foo.db import connect\nconnect().commit()\n"),
    ]);
    git(folder.path(), &["mv", "foo", "bar"]);
    write(folder.path(), "foo", "a script\n");
    git(folder.path(), &["add", "-A"]);
    write(
        folder.path(),
        "b.py",
        "from bar.db import connect\nconnect().commit()\n",
    );
    assert_new(folder.path(), &[]);
}

#[test]
fn a_python_rule_that_fails_on_old_code_is_a_warning() {
    let config = "select = []\n[python-plugins]\npaths = [\"rules.py\"]\n";
    let rules = "from guardlint import file_rule\n@file_rule(help='Do not.')\ndef no_x(file):\n    \
                 'Bans x.'\n    if 'boom' in file.source:\n        raise ValueError\n    \
                 yield 1, 'x'\n";
    let folder = repository(&[
        ("guardlint.toml", config),
        ("rules.py", "from guardlint import file_rule\n"),
        ("a.py", "boom = 1\n"),
    ]);
    write(folder.path(), "rules.py", rules);
    write(folder.path(), "a.py", "x = 1\n");
    let outcome = run(folder.path(), &["check", "a.py", "--since", "main"]);
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    assert!(outcome.out.starts_with("a.py:1:"), "{}", outcome.out);
    assert!(outcome.err.contains("`python/no-x`"), "{}", outcome.err);
}

const RULES: &str = "[python-plugins]\npaths = [\"rules.py\"]\n";

#[test]
fn a_python_rule_that_fails_on_old_code_leaves_the_others_alone() {
    let rule = |name: &str, body: &str| {
        format!("@file_rule(help='No.')\ndef {name}(file):\n    'Bans x.'\n    {body}\n")
    };
    let found = "yield 1, 'x'";
    let fails = "if 'boom' in file.source: raise ValueError";
    let rules = format!(
        "from guardlint import file_rule\n{}{}{}",
        rule("first", found),
        rule("second", fails),
        rule("third", found)
    );
    let folder = repository(&[
        ("guardlint.toml", &format!("select = []\n{RULES}")),
        ("rules.py", &rules),
        ("a.py", "x = 1\nboom = 1\n"),
    ]);
    write(folder.path(), "a.py", "x = 1\n");
    let outcome = run(folder.path(), &["check", "a.py", "--since", "main"]);
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
    assert!(outcome.err.contains("`python/second`"), "{}", outcome.err);
    assert!(!outcome.err.contains("`python/third`"), "{}", outcome.err);
}

#[test]
fn a_folder_in_src_can_be_new() {
    let folder = repository(&[
        ("guardlint.toml", BAN),
        ("a.py", "getattr(1, 'a')\n"),
        ("code", "a script\n"),
    ]);
    fs::remove_file(folder.path().join("code")).unwrap();
    write(folder.path(), "code/b.py", "getattr(1, 'b')\n");
    let config = format!("src = [\"code\"]\n{BAN}");
    write(folder.path(), "guardlint.toml", &config);
    assert_new(folder.path(), &["code/b.py:1"]);
}

#[test]
fn a_file_that_moves_into_the_project_is_new() {
    let folder = repository(&[
        ("inner/guardlint.toml", BAN),
        ("vendor/a.py", "getattr(1, 'a')\n"),
    ]);
    git(folder.path(), &["mv", "vendor/a.py", "inner/a.py"]);
    assert_new(&folder.path().join("inner"), &["a.py:1"]);
}

#[test]
fn a_folder_can_take_the_name_of_a_renamed_file() {
    let script = "#!/usr/bin/env python3\ngetattr(1, 'a')\n";
    let folder = repository(&[("guardlint.toml", BAN), ("tool", script)]);
    fs::remove_file(folder.path().join("tool")).unwrap();
    write(folder.path(), "tool/main.py", script);
    git(folder.path(), &["add", "-A"]);
    assert_new(folder.path(), &[]);
}

#[test]
fn an_exception_on_a_long_line_is_told_apart() {
    let line = format!(
        "x = '{}'  # guardlint: ignore[local/dynamic]\n",
        "x".repeat(220)
    );
    let code = |first: &str, second: &str| format!("def f():\n    {first}def g():\n    {second}");
    let folder = repository(&[
        ("guardlint.toml", BAN),
        ("a.py", &code(&line, "return 1\n")),
    ]);
    write(folder.path(), "a.py", &code("return 1\n", &line));
    assert_new(folder.path(), &["a.py:4", "a.py:4"]);
}

#[test]
fn a_move_that_the_settings_follow_brings_nothing_new() {
    let config = |folder: &str| format!("include = [\"{folder}\"]\n{BAN}");
    let folder = repository(&[
        ("guardlint.toml", &config("pkg")),
        ("pkg/a.py", "getattr(1, 'a')\n"),
        ("other/b.py", "getattr(1, 'b')\nx = 2\n"),
    ]);
    fs::create_dir(folder.path().join("src")).unwrap();
    git(folder.path(), &["mv", "pkg", "src/pkg"]);
    git(folder.path(), &["mv", "other/b.py", "src/b.py"]);
    write(folder.path(), "guardlint.toml", &config("src"));
    // The second one was not checked before.
    assert_new(folder.path(), &["src/b.py:1"]);
}

#[test]
fn files_that_replace_a_submodule_were_there() {
    let define = "import sqlite3\ndef connect() -> sqlite3.Connection: ...\n";
    let config = bans(&["sqlite3.Connection.commit"]) + "unknown = \"ignore\"\n";
    let folder = project(&[
        ("guardlint.toml", &config),
        ("a.py", "from lib.db import connect\nconnect().commit()\n"),
        ("lib/db.py", define),
    ]);
    let lib = folder.path().join("lib");
    git(&lib, &["init", "-q", "-b", "main"]);
    commit(&lib);
    git(folder.path(), &["init", "-q", "-b", "main"]);
    commit(folder.path());
    assert_new(folder.path(), &[]);
    git(folder.path(), &["rm", "-q", "--cached", "lib"]);
    fs::remove_dir_all(lib.join(".git")).unwrap();
    git(folder.path(), &["add", "-A"]);
    assert_new(folder.path(), &[]);
}

#[test]
fn settings_that_were_renamed_say_what_was_checked() {
    let config =
        format!("exclude = [\"old\"]\n{BAN}\n[rules.\"local/dynamic\"]\nallow-in = [\"tests\"]\n");
    let folder = repository(&[
        ("my.toml", &config),
        ("old/a.py", "getattr(1, 'a')\na = 1\n"),
        ("tests/b.py", "getattr(1, 'b')\nb = 1\n"),
    ]);
    let folder = folder.path();
    git(folder, &["mv", "my.toml", "my2.toml"]);
    git(folder, &["mv", "old/a.py", "a.py"]);
    git(folder, &["mv", "tests/b.py", "b.py"]);
    let arguments = ["check", "--config", "my2.toml", "--since", "main"];
    let outcome = run(folder, &arguments);
    assert!(
        outcome.out.contains("a.py:1"),
        "{}{}",
        outcome.out,
        outcome.err
    );
    assert!(
        outcome.out.contains("b.py:1"),
        "{}{}",
        outcome.out,
        outcome.err
    );
}

#[test]
fn settings_that_move_into_a_folder_were_about_the_one_above() {
    let old = format!(
        "exclude = [\"inner/old\"]\n{BAN}\n[rules.\"local/dynamic\"]\nallow-in = [\"inner/tests\"]\n"
    );
    let folder = repository(&[
        ("guardlint.toml", &old),
        ("inner/old/a.py", "getattr(1, 'a')\na = 1\n"),
        ("inner/tests/b.py", "getattr(1, 'b')\nb = 1\n"),
        ("inner/more/c.py", "getattr(1, 'c')\nc = 1\n"),
    ]);
    let folder = folder.path();
    fs::remove_file(folder.join("guardlint.toml")).unwrap();
    write(folder, "inner/guardlint.toml", BAN);
    git(folder, &["mv", "inner/old/a.py", "inner/a.py"]);
    git(folder, &["mv", "inner/tests/b.py", "inner/b.py"]);
    git(folder, &["mv", "inner/more/c.py", "inner/c.py"]);
    assert_new(&folder.join("inner"), &["a.py:1", "b.py:1"]);
}

#[test]
fn a_moved_file_that_only_in_left_out_is_new() {
    let config = format!("{BAN}\n[rules.\"local/dynamic\"]\nonly-in = [\"src\"]\n");
    let folder = repository(&[
        ("guardlint.toml", &config),
        ("tools/a.py", "getattr(1, 'a')\na = 1\n"),
        ("src/b.py", "getattr(1, 'b')\nb = 1\n"),
    ]);
    git(folder.path(), &["mv", "tools/a.py", "src/a.py"]);
    git(folder.path(), &["mv", "src/b.py", "src/c.py"]);
    assert_new(folder.path(), &["src/a.py:1"]);
    // Also when the settings are not the same any more.
    write(folder.path(), "guardlint.toml", BAN);
    assert_new(folder.path(), &["src/a.py:1"]);
}

#[test]
fn settings_that_git_does_not_track_are_unchanged() {
    let config = format!("include = [\"src\"]\n{BAN}");
    let folder = repository(&[
        ("guardlint.toml", &config),
        (".gitignore", "guardlint.toml\n"),
        ("old/a.py", "getattr(1, 'a')\na = 1\n"),
        ("src/b.py", ""),
    ]);
    git(folder.path(), &["mv", "old/a.py", "src/a.py"]);
    assert_new(folder.path(), &["src/a.py:1"]);
}

#[test]
fn a_limit_on_renames_in_the_settings_of_git_does_not_count() {
    let code = |name: &str| {
        format!(
            "getattr(1, '{name}')\n{}",
            format!("{name} = 1\n").repeat(9)
        )
    };
    let folder = repository(&[
        ("guardlint.toml", BAN),
        ("old/a.py", &code("a")),
        ("old/b.py", &code("b")),
    ]);
    let folder = folder.path();
    git(folder, &["config", "diff.renameLimit", "1"]);
    git(folder, &["mv", "old", "new"]);
    // Other names too, since git tries the same name first.
    for (old, new) in [("a", "c"), ("b", "d")] {
        git(
            folder,
            &["mv", &format!("new/{old}.py"), &format!("new/{new}.py")],
        );
        write(
            folder,
            &format!("new/{new}.py"),
            &(code(old) + "more = 1\n"),
        );
    }
    git(folder, &["add", "-A"]);
    assert_new(folder, &[]);
}

#[test]
fn too_many_renames_for_git_are_a_note() {
    let files = [("a.py", ""), ("0.txt", "0\n"), ("1.txt", "1\n")];
    let folder = repository(&[&[("guardlint.toml", BAN)][..], &files].concat());
    let folder = folder.path();
    // One more than the limit. They are only in the index, since that many files on disk are slow.
    let give_git = |arguments: &[&str], line: &dyn Fn(u32) -> String| {
        let list = folder.join(".git/list");
        fs::write(&list, (0..3001).map(line).collect::<String>()).unwrap();
        let input = fs::File::open(list).unwrap();
        let mut git = git_command(folder);
        let output = git.args(arguments).stdin(input).output().unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    let add_files = |text: &str| {
        let blob = ["rev-parse", &format!(":{text}.txt")];
        let id = git_command(folder).args(blob).output().unwrap().stdout;
        let id = String::from_utf8(id).unwrap();
        let line = |number| format!("100644 {}\t{text}/{text}{number}\n", id.trim());
        give_git(&["update-index", "--index-info"], &line);
    };
    add_files("0");
    let name = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
    git(folder, &[&name[..], &["commit", "-qm", "x"]].concat());
    // The old ones are not on disk, so they count as removed. Of the new ones, git must not look there.
    add_files("1");
    let skip = ["update-index", "--skip-worktree", "--stdin"];
    give_git(&skip, &|number| format!("1/1{number}\n"));
    // Without a finding, there is nothing to compare.
    write(folder, "a.py", "getattr(1, 'a')\n");
    let outcome = check(folder);
    assert_eq!(outcome.code, 1, "{}{}", outcome.out, outcome.err);
    let note = "git did not look for all renames";
    assert!(outcome.err.contains(note), "{}", outcome.err);
}

#[test]
fn a_changed_submodule_is_a_warning() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("a.py", ""),
        ("lib/db.py", "x = 1\n"),
    ]);
    let lib = folder.path().join("lib");
    git(&lib, &["init", "-q", "-b", "main"]);
    commit(&lib);
    git(folder.path(), &["init", "-q", "-b", "main"]);
    commit(folder.path());
    assert!(!check(folder.path()).err.contains("lib"));
    write(&lib, "db.py", "x = 3\n");
    write(folder.path(), "a.py", "getattr(1, 'a')\n");
    let outcome = check(folder.path());
    assert!(outcome.err.contains("submodule lib"), "{}", outcome.err);
    // A damaged one does not stop the check.
    let index = fs::read(lib.join(".git/index")).unwrap();
    fs::write(lib.join(".git/index"), "x").unwrap();
    let outcome = check(folder.path());
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    assert!(outcome.err.contains("in submodules"), "{}", outcome.err);
    fs::write(lib.join(".git/index"), index).unwrap();
    write(&lib, "db.py", "x = 2\n");
    commit(&lib);
    write(folder.path(), "a.py", "getattr(1, 'a')\n");
    let outcome = check(folder.path());
    assert!(outcome.err.contains("submodule lib"), "{}", outcome.err);
    // Once, however many files take its place.
    git(folder.path(), &["rm", "-q", "--cached", "lib"]);
    fs::remove_dir_all(lib.join(".git")).unwrap();
    write(&lib, "more.py", "y = 1\n");
    git(folder.path(), &["add", "-A"]);
    let outcome = check(folder.path());
    assert_eq!(
        outcome.err.matches("submodule").count(),
        1,
        "{}",
        outcome.err
    );
    assert!(
        outcome.err.contains("submodule lib changed"),
        "{}",
        outcome.err
    );
}

#[test]
fn an_exception_for_a_rule_that_failed_on_old_code_can_be_new() {
    let rules = "from guardlint import file_rule\n@file_rule(help='No.')\ndef no_x(file):\n    \
                 'Bans x.'\n    if 'boom' in file.source: raise ValueError\n    \
                 if 'x' in file.lines[0]: yield 1, 'x'\n";
    let ignore = "  # guardlint: ignore[python/no-x] fine\n";
    let folder = repository(&[
        ("guardlint.toml", &format!("select = []\n{RULES}")),
        ("rules.py", rules),
        ("a.py", &format!("y = 1{ignore}boom = 1\n")),
    ]);
    write(folder.path(), "a.py", &format!("y = 1{ignore}"));
    let outcome = run(folder.path(), &["check", "a.py", "--since", "main"]);
    // The rule reads the comment too, and finds the x in its own name.
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    write(
        folder.path(),
        "rules.py",
        &rules.replace("'x' in file.lines[0]", "False"),
    );
    let outcome = run(folder.path(), &["check", "a.py", "--since", "main"]);
    assert!(outcome.out.contains("unused-ignore"), "{}", outcome.out);
}

#[test]
fn a_renamed_source_folder_was_a_source_folder() {
    let config = |folder: &str| {
        let ban = bans(&["sqlite3.Connection.commit"]) + "unknown = \"ignore\"\n";
        format!("src = [\"{folder}\"]\n{ban}")
    };
    let folder = repository(&[
        ("guardlint.toml", &config("lib")),
        (
            "lib/pkg/db.py",
            "import sqlite3\ndef connect() -> sqlite3.Connection: ...\n",
        ),
        (
            "lib/pkg/a.py",
            "from pkg.db import connect\nconnect().commit()\n",
        ),
    ]);
    git(folder.path(), &["mv", "lib", "code"]);
    write(folder.path(), "guardlint.toml", &config("code"));
    assert!(run(folder.path(), &["check"]).out.contains("1 problem"));
    assert_new(folder.path(), &[]);
}

#[test]
fn old_settings_are_found_from_another_folder_or_file() {
    let include = |folder: &str| format!("include = [\"{folder}\"]\n");
    let old = format!("[tool.guardlint]\n{}", include("pkg"));
    let folder = repository(&[
        ("pyproject.toml", &old),
        ("pkg/a.py", "getattr(1, 'a')\n"),
        ("docs/x.txt", ""),
    ]);
    git(folder.path(), &["mv", "pkg", "code"]);
    write(folder.path(), "pyproject.toml", &old.replace("pkg", "code"));
    let config = ["check", "--since", "main", "--config", "../pyproject.toml"];
    let outcome = run(&folder.path().join("docs"), &config);
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
    fs::remove_file(folder.path().join("pyproject.toml")).unwrap();
    write(folder.path(), "guardlint.toml", &include("code"));
    assert_new(folder.path(), &[]);
}

#[test]
fn a_finding_that_is_now_certain_is_new() {
    let connect = |returns: &str| format!("import sqlite3\ndef connect(){returns}: ...\n");
    let folder = repository(&[
        ("guardlint.toml", &bans(&["sqlite3.Connection.commit"])),
        ("db.py", &connect("")),
        ("a.py", "from db import connect\nconnect().commit()\n"),
    ]);
    assert!(check(folder.path()).out.contains("1 not new"));
    write(folder.path(), "db.py", &connect(" -> sqlite3.Connection"));
    assert_new(folder.path(), &["a.py:2"]);
    // The other way round, it is only less clear.
    commit(folder.path());
    write(folder.path(), "db.py", &connect(""));
    assert_new(folder.path(), &[]);
}

#[test]
fn an_exception_for_a_finding_that_is_now_certain_is_new() {
    let connect = |returns: &str| format!("import sqlite3\ndef connect(){returns}: ...\n");
    let source = "from db import connect\n\
                  connect().commit()  # guardlint: ignore[local/ban0] why so\n";
    let folder = repository(&[
        ("guardlint.toml", &bans(&["sqlite3.Connection.commit"])),
        ("db.py", &connect("")),
        ("a.py", source),
    ]);
    assert_eq!(run(folder.path(), &["check"]).code, 0);
    assert_new_exceptions(folder.path(), &[]);
    write(folder.path(), "db.py", &connect(" -> sqlite3.Connection"));
    assert_new_exceptions(folder.path(), &["a.py:2"]);
    // The other way round, it is only less clear.
    commit(folder.path());
    write(folder.path(), "db.py", &connect(""));
    assert_new_exceptions(folder.path(), &[]);
}

#[test]
fn without_settings_everything_was_checked() {
    let folder = repository(&[("pkg/a.py", "getattr(1, 'a')\n")]);
    git(folder.path(), &["mv", "pkg", "code"]);
    write(folder.path(), "guardlint.toml", "include = [\"code\"]\n");
    assert_new(folder.path(), &[]);
}

#[test]
fn a_merge_that_is_not_committed_yet_brings_nothing_new() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "")]);
    let folder = folder.path();
    git(folder, &["checkout", "-q", "-b", "change"]);
    write(folder, "b.py", "getattr(1, 'b')\n");
    commit(folder);
    git(folder, &["checkout", "-q", "main"]);
    write(folder, "a.py", "getattr(1, 'a')\n");
    commit(folder);
    git(folder, &["checkout", "-q", "change"]);
    let merge = ["merge", "-q", "--no-commit", "main"];
    let name = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
    git(folder, &[&name[..], &merge[..]].concat());
    assert_new(folder, &["b.py:1"]);
}

#[test]
fn a_merge_of_several_branches_brings_nothing_new_either() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "")]);
    let folder = folder.path();
    for name in ["change", "other", "main"] {
        if name == "main" {
            git(folder, &["checkout", "-q", "main"]);
        } else {
            git(folder, &["checkout", "-q", "-b", name, "main"]);
        }
        write(
            folder,
            &format!("{name}.py"),
            &format!("getattr(1, '{name}')\n"),
        );
        commit(folder);
    }
    git(folder, &["checkout", "-q", "change"]);
    let merge = ["merge", "-q", "--no-commit", "other", "main"];
    let name = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
    git(folder, &[&name[..], &merge[..]].concat());
    assert_new(folder, &["change.py:1", "other.py:1"]);
}

#[test]
fn a_file_that_git_was_told_not_to_look_at_is_compared() {
    for flag in ["--assume-unchanged", "--skip-worktree"] {
        let folder = repository(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
        git(folder.path(), &["update-index", flag, "a.py"]);
        assert_new(folder.path(), &[]);
        write(folder.path(), "a.py", "getattr(1, 'a')\ngetattr(1, 'b')\n");
        assert_new(folder.path(), &["a.py:2"]);
    }
}

/// As when a git hook runs guardlint, perhaps one of another repository.
#[test]
fn what_git_sets_for_its_hooks_does_not_count() {
    let bad = "getattr(1, 'a')\n";
    // Only git's index says that the hidden one is part of the project.
    let folder = repository(&[("guardlint.toml", BAN), ("old.py", bad), (".new.py", "")]);
    let other = repository(&[("b.py", "")]);
    write(folder.path(), ".new.py", bad);
    let other_git = other.path().join(".git");
    for (name, value) in [
        ("GIT_DIR", other_git.clone()),
        ("GIT_WORK_TREE", other.path().to_path_buf()),
        ("GIT_INDEX_FILE", other_git.join("index")),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_guardlint"))
            .args(["check", "--since", "main"])
            .current_dir(folder.path())
            .env(name, value)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&output.stdout);
        assert!(
            out.contains(".new.py:1:1: local/dynamic"),
            "{name}: {output:?}"
        );
        assert!(!out.contains("old.py"), "{name}: {out}");
    }
}

#[test]
fn a_file_from_outside_the_old_settings_folder_is_new() {
    let folder = repository(&[
        ("inner/guardlint.toml", BAN),
        ("inner/b.py", "getattr(1, 'b')\nb = 1\n"),
        ("other/a.py", "getattr(1, 'a')\na = 1\n"),
    ]);
    git(
        folder.path(),
        &["mv", "inner/guardlint.toml", "guardlint.toml"],
    );
    git(folder.path(), &["mv", "inner/b.py", "inner/c.py"]);
    git(folder.path(), &["mv", "other/a.py", "other/b.py"]);
    assert_new(folder.path(), &["other/b.py:1"]);
}

#[test]
fn a_file_that_leaves_an_exception_which_goes_too_is_new() {
    let allow = "[rules.\"local/dynamic\"]\nallow-in = [\"tests\"]\n";
    let folder = repository(&[
        ("guardlint.toml", &format!("{BAN}{allow}")),
        ("tests/b.py", "getattr(1, 'a')\n"),
    ]);
    git(folder.path(), &["mv", "tests", "lib"]);
    write(folder.path(), "guardlint.toml", BAN);
    assert_new(folder.path(), &["lib/b.py:1"]);
}

#[test]
fn an_exception_for_the_folder_that_a_file_left_changes_nothing() {
    let allow = "[rules.\"local/dynamic\"]\nallow-in = [\"tests\"]\n";
    let folder = repository(&[("guardlint.toml", BAN), ("tests/b.py", "getattr(1, 'a')\n")]);
    git(folder.path(), &["mv", "tests", "lib"]);
    write(folder.path(), "guardlint.toml", &format!("{BAN}{allow}"));
    assert_new(folder.path(), &[]);
}

#[test]
fn a_mistake_in_the_old_settings_can_be_corrected() {
    let config = |path: &str| {
        format!("exclude = [\"{path}\"]\n{BAN}[rules.\"local/dynamic\"]\nallow-in = [\"{path}\"]\n")
    };
    let folder = repository(&[
        ("guardlint.toml", &config("[tests")),
        ("a.py", "getattr(1, 'a')\n"),
    ]);
    write(folder.path(), "guardlint.toml", &config("[t]ests"));
    git(folder.path(), &["mv", "a.py", "b.py"]);
    assert_new(folder.path(), &[]);
}

#[test]
fn code_that_is_only_in_the_environment_was_there_too() {
    let config = bans(&["acme.Client.send"]) + "unknown = \"ignore\"\n";
    let config = format!("src = [\".\", \".venv/src\"]\n{config}");
    let folder = repository(&[
        ("guardlint.toml", &config),
        ("a.py", "import acme\nacme.make().send()\n"),
    ]);
    write(folder.path(), ".venv/pyvenv.cfg", "home = /usr/bin\n");
    write(
        folder.path(),
        ".venv/src/acme/__init__.py",
        "class Client:\n    def send(self): ...\ndef make() -> Client: ...\n",
    );
    assert!(run(folder.path(), &["check"]).out.starts_with("a.py:2:"));
    assert_new(folder.path(), &[]);
}

#[cfg(unix)]
mod links {
    use std::os::unix::fs::symlink;

    use super::*;

    const DEFINE: &str = "import sqlite3\ndef connect() -> sqlite3.Connection: ...\n";
    const USE: &str = "from pkg.db import connect\nconnect().commit()\n";

    /// `pkg` is a link to the folder `lib/pkg`.
    fn linked(define: &str) -> TempDir {
        let config = bans(&["sqlite3.Connection.commit"]) + "unknown = \"ignore\"\n";
        let folder = project(&[
            ("guardlint.toml", &config),
            ("lib/pkg/__init__.py", ""),
            ("lib/pkg/db.py", define),
            ("a.py", USE),
        ]);
        symlink("lib/pkg", folder.path().join("pkg")).unwrap();
        git(folder.path(), &["init", "-q", "-b", "main"]);
        commit(folder.path());
        folder
    }

    #[test]
    fn what_changed_behind_a_link_is_seen() {
        let folder = linked("def connect(): ...\n");
        write(folder.path(), "lib/pkg/db.py", DEFINE);
        assert_new(folder.path(), &["a.py:2"]);
    }

    #[test]
    fn a_link_that_is_gone_was_there() {
        let folder = linked(DEFINE);
        assert_new(folder.path(), &[]);
        fs::remove_file(folder.path().join("pkg")).unwrap();
        write(folder.path(), "a.py", &USE.replace("pkg", "lib.pkg"));
        assert_new(folder.path(), &[]);
        // A folder can take its place.
        write(folder.path(), "pkg/__init__.py", "");
        write(folder.path(), "pkg/db.py", DEFINE);
        write(folder.path(), "a.py", USE);
        assert_new(folder.path(), &[]);
    }

    #[test]
    fn a_file_can_be_named_through_a_link() {
        let folder = repository(&[("guardlint.toml", BAN), ("lib/a.py", "getattr(1, 'a')\n")]);
        symlink("lib", folder.path().join("sub")).unwrap();
        symlink("lib/a.py", folder.path().join("link.py")).unwrap();
        commit(folder.path());
        write(
            folder.path(),
            "lib/a.py",
            "getattr(1, 'a')\ngetattr(1, 'b')\n",
        );
        for path in ["link.py", "sub/a.py"] {
            let outcome = run(folder.path(), &["check", path, "--since", "main"]);
            assert!(
                outcome.out.starts_with(&format!("{path}:2:")),
                "{}",
                outcome.out
            );
            assert!(outcome.out.contains("1 not new"), "{}", outcome.out);
        }
    }

    #[test]
    fn a_renamed_file_can_be_named_through_a_link() {
        let folder = repository(&[("guardlint.toml", BAN), ("lib/a.py", "getattr(1, 'a')\n")]);
        symlink("lib", folder.path().join("sub")).unwrap();
        commit(folder.path());
        git(folder.path(), &["mv", "lib/a.py", "lib/b.py"]);
        for config in ["", "include = [\"sub\"]\n"] {
            write(folder.path(), "guardlint.toml", &format!("{config}{BAN}"));
            let outcome = run(folder.path(), &["check", "sub/b.py", "--since", "main"]);
            assert!(outcome.out.contains("1 not new"), "{}", outcome.out);
        }
    }

    #[test]
    fn a_copy_that_replaces_a_link_is_new() {
        let folder = repository(&[("guardlint.toml", BAN), ("lib/a.py", "getattr(1, 'a')\n")]);
        symlink("lib", folder.path().join("sub")).unwrap();
        commit(folder.path());
        fs::remove_file(folder.path().join("sub")).unwrap();
        write(folder.path(), "sub/a.py", "getattr(1, 'a')\n");
        git(folder.path(), &["add", "-A"]);
        assert_new(folder.path(), &["sub/a.py:1"]);
        // It is the same file if the other one is gone.
        git(folder.path(), &["rm", "-q", "lib/a.py"]);
        assert_new(folder.path(), &[]);
    }

    #[test]
    fn a_file_can_be_named_through_a_renamed_link() {
        let folder = repository(&[("guardlint.toml", BAN), ("lib/a.py", "getattr(1, 'a')\n")]);
        symlink("lib", folder.path().join("sub")).unwrap();
        commit(folder.path());
        git(folder.path(), &["mv", "sub", "new"]);
        let outcome = run(folder.path(), &["check", "new/a.py", "--since", "main"]);
        assert!(outcome.out.contains("1 not new"), "{}", outcome.out);
    }

    #[test]
    fn a_folder_and_a_link_to_it_can_swap_places() {
        let folder = repository(&[("guardlint.toml", BAN), ("lib/a.py", "getattr(1, 'a')\n")]);
        let folder = folder.path();
        symlink("lib", folder.join("sub")).unwrap();
        commit(folder);
        fs::remove_file(folder.join("sub")).unwrap();
        fs::rename(folder.join("lib"), folder.join("sub")).unwrap();
        symlink("sub", folder.join("lib")).unwrap();
        git(folder, &["add", "-A"]);
        assert_new(folder, &[]);
    }

    #[test]
    fn a_link_that_leads_elsewhere_after_a_move_says_nothing_about_the_old_file() {
        let code = "getattr(1, 'a')\n";
        let folder = repository(&[("guardlint.toml", BAN), ("a/v1/x.py", code)]);
        let folder = folder.path();
        symlink("v1", folder.join("a/cur")).unwrap();
        symlink("v1/x.py", folder.join("a/one.py")).unwrap();
        commit(folder);
        write(folder, "b/v1/x.py", code);
        git(folder, &["mv", "a/cur", "b/cur"]);
        git(folder, &["mv", "a/one.py", "b/one.py"]);
        for path in ["b/cur/x.py", "b/one.py"] {
            let outcome = run(folder, &["check", path, "--since", "main"]);
            assert_eq!(outcome.code, 1, "{path}: {}{}", outcome.out, outcome.err);
        }
    }

    #[test]
    fn a_script_can_be_named_through_a_renamed_link() {
        let script = "#!/usr/bin/env python3\ngetattr(1, 'a')\n";
        let folder = repository(&[("guardlint.toml", BAN), ("lib/tool", script)]);
        symlink("lib", folder.path().join("sub")).unwrap();
        commit(folder.path());
        git(folder.path(), &["mv", "sub", "new"]);
        let outcome = run(folder.path(), &["check", "new/tool", "--since", "main"]);
        assert!(outcome.out.contains("1 not new"), "{}", outcome.out);
    }

    #[test]
    fn a_link_that_moves_with_its_folder_leads_to_the_same_file() {
        let code = "getattr(1, 'a')\n";
        let folder = repository(&[("guardlint.toml", BAN), ("a/v1/x.py", code)]);
        let folder = folder.path();
        symlink("v1", folder.join("a/cur")).unwrap();
        commit(folder);
        git(folder, &["mv", "a", "b"]);
        let paths = ["b/cur/x.py", "b/v1/x.py"];
        for path in paths {
            let outcome = run(folder, &["check", path, "--since", "main"]);
            assert_eq!(outcome.code, 0, "{path}: {}", outcome.out);
        }
        // Another file at the old path stands for the old one, whichever way this one is named.
        write(folder, "a/v1/x.py", code);
        for path in paths {
            let outcome = run(folder, &["check", path, "--since", "main"]);
            assert_eq!(outcome.code, 1, "{path}: {}", outcome.out);
        }
    }

    #[test]
    fn a_link_can_be_renamed_while_the_settings_leave_its_folder() {
        let folder = repository(&[
            ("lib/guardlint.toml", BAN),
            ("lib/a.py", "getattr(1, 'a')\n"),
        ]);
        let folder = folder.path();
        symlink("lib", folder.join("sub")).unwrap();
        commit(folder);
        git(folder, &["mv", "lib/guardlint.toml", "guardlint.toml"]);
        git(folder, &["mv", "sub", "new"]);
        let outcome = run(folder, &["check", "new/a.py", "--since", "main"]);
        assert!(outcome.out.contains("1 not new"), "{}", outcome.out);
    }

    #[test]
    fn a_renamed_link_does_not_hide_which_rules_ran_where_it_led() {
        for (setting, is_new) in [("allow-in", true), ("only-in", false)] {
            let config = format!("{BAN}\n[rules.\"local/dynamic\"]\n{setting} = [\"a.py\"]\n");
            let folder = repository(&[
                ("lib/guardlint.toml", &config),
                ("lib/a.py", "getattr(1, 'a')\n"),
            ]);
            let folder = folder.path();
            symlink("lib", folder.join("sub")).unwrap();
            commit(folder);
            fs::remove_file(folder.join("lib/guardlint.toml")).unwrap();
            write(folder, "guardlint.toml", BAN);
            git(folder, &["mv", "sub", "new"]);
            git(folder, &["add", "-A"]);
            let outcome = run(folder, &["check", "new/a.py", "--since", "main"]);
            assert_eq!(
                outcome.code,
                i32::from(is_new),
                "{setting}: {}",
                outcome.out
            );
        }
    }

    #[test]
    fn a_renamed_link_can_lead_out_of_the_project() {
        let folder = repository(&[
            ("inner/guardlint.toml", BAN),
            ("shared/x.py", "getattr(1, 'a')\n"),
        ]);
        let inner = folder.path().join("inner");
        symlink("../shared/x.py", inner.join("link.py")).unwrap();
        commit(folder.path());
        git(&inner, &["mv", "link.py", "link2.py"]);
        // The settings are read again only when they changed.
        write(&inner, "guardlint.toml", &format!("{BAN}# more\n"));
        let outcome = run(&inner, &["check", "link2.py", "--since", "main"]);
        assert!(outcome.out.contains("1 not new"), "{}", outcome.out);
    }

    #[test]
    fn a_name_can_have_a_backslash() {
        let folder = repository(&[("guardlint.toml", BAN), ("a\\b.py", "getattr(1, 'a')\n")]);
        assert_new(folder.path(), &[]);
    }

    #[test]
    fn a_renamed_file_can_be_named_twice() {
        let rules = "from guardlint import file_rule\n@file_rule(help='No.')\ndef no_x(file):\n    \
                     'Bans x.'\n    yield 1, 'x'\n";
        let folder = repository(&[
            ("guardlint.toml", &format!("select = []\n{RULES}")),
            ("rules.py", rules),
            ("lib/a.py", "x = 1\n"),
        ]);
        symlink("lib", folder.path().join("sub")).unwrap();
        commit(folder.path());
        git(folder.path(), &["mv", "lib/a.py", "lib/b.py"]);
        let arguments = ["check", "sub/b.py", "lib/b.py", "--since", "main"];
        let outcome = run(folder.path(), &arguments);
        assert!(outcome.out.contains("2 not new"), "{}", outcome.out);
    }

    #[test]
    fn a_project_can_be_reached_through_a_link() {
        let folder = repository(&[
            ("inner/guardlint.toml", BAN),
            ("inner/a.py", "getattr(1, 'a')\n"),
        ]);
        write(
            folder.path(),
            "inner/a.py",
            "getattr(1, 'a')\ngetattr(1, 'b')\n",
        );
        let other = TempDir::new().unwrap();
        let link = other.path().join("link");
        symlink(folder.path().join("inner"), &link).unwrap();
        let path = link.to_str().unwrap();
        let outcome = run(other.path(), &["check", path, "--since", "main"]);
        assert!(
            outcome.out.contains("1 problem in 1 file, and 1 not new"),
            "{}{}",
            outcome.out,
            outcome.err
        );
    }

    #[test]
    fn a_folder_beside_the_project_is_seen_through_a_link() {
        let config = bans(&["sqlite3.Connection.commit"]);
        let config = config.replacen("select", "src = [\"../shared\", \".\"]\nselect", 1);
        let folder = repository(&[
            ("inner/guardlint.toml", &config),
            ("inner/a.py", "from db import connect\nconnect().commit()\n"),
            (
                "shared/db.py",
                "class Mine:\n    def commit(self): ...\ndef connect() -> Mine: ...\n",
            ),
        ]);
        write(folder.path(), "shared/db.py", DEFINE);
        let other = TempDir::new().unwrap();
        symlink(folder.path(), other.path().join("link")).unwrap();
        let arguments = ["check", "link/inner", "--since", "main"];
        let outcome = run(other.path(), &arguments);
        assert!(outcome.out.starts_with("a.py:2:"), "{}", outcome.out);
    }

    #[test]
    fn a_link_with_the_name_of_the_project_is_only_a_link() {
        let config = bans(&["sqlite3.Connection.commit"]) + "unknown = \"ignore\"\n";
        let folder = repository(&[
            ("inner/guardlint.toml", &config),
            ("inner/a.py", USE),
            ("shared/db.py", DEFINE),
        ]);
        symlink("../shared", folder.path().join("inner/pkg")).unwrap();
        commit(folder.path());
        let other = TempDir::new().unwrap();
        symlink(folder.path().join("inner"), other.path().join("inner")).unwrap();
        let outcome = run(other.path(), &["check", "inner", "--since", "main"]);
        assert!(outcome.out.contains("1 not new"), "{}", outcome.out);
    }
}

#[test]
fn a_file_that_leaves_a_hidden_folder_is_not_new() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        (".tools/a.py", "getattr(1, 'a')\n"),
    ]);
    git(folder.path(), &["init", "-q"]);
    git(folder.path(), &["add", "."]);
    let who = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
    git(folder.path(), &[&who[..], &["commit", "-qm", "x"]].concat());
    git(folder.path(), &["mv", ".tools", "tools"]);
    let outcome = run(folder.path(), &["check", "--since", "HEAD"]);
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
}
