//! Which files are checked, and how they are read.

use super::{BAN, findings, project, run};

#[test]
fn a_file_that_cannot_be_parsed_is_reported() {
    assert_eq!(
        findings(&[("guardlint.toml", BAN), ("a.py", "x = 1\ndef (\n")]),
        ["2 guardlint/syntax-error"]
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
